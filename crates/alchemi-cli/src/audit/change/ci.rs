//! Forge-neutral, suggest-only CI artifacts. No credentials or network client.
mod growth;
mod hints;
use super::{Format, Priority, Report, Runtime, Status};
use crate::report::PATH;
use alchemi_core::fingerprint;
use anyhow::{Context, Result, ensure};
pub(super) use growth::Growth;
use percent_encoding::utf8_percent_encode;
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Compare against this local Git revision.
    #[arg(long, required_unless_present = "nightly", conflicts_with = "nightly")]
    base: Option<String>,
    #[command(flatten)]
    limits: growth::Limits,
    #[command(flatten)]
    scope: super::base::Scope,
    /// Full inventory of the head commit, including existing findings.
    #[arg(long)]
    nightly: bool,
    /// Write separate static Python subprocess hints for missing test imports.
    #[arg(long, requires = "nightly", conflicts_with_all = ["spec","base"])]
    embedded_python: bool,
    /// Locate indirect Python tests for growth outside ordinary test import paths.
    #[arg(long, requires = "max_unreached_growth_bytes")]
    growth_test_hints: bool,
    /// Trusted JSON file pins for nightly npm checks in a preprovisioned image.
    #[arg(long, requires_all = ["nightly", "spec"])]
    workspace: Option<PathBuf>,
    /// Emit JSON counts on stdout if committed workspace bytes differ from the pins.
    #[arg(long, requires = "workspace")]
    workspace_diagnostics: bool,
    /// Candidate Git revision. Working tree changes are always excluded.
    #[arg(long, default_value = "HEAD")]
    head: String,
    /// Start the review at the unique common ancestor of base and head.
    #[arg(long, requires = "base")]
    merge_base: bool,
    /// New directory outside the reviewed checkout. Parent must exist.
    #[arg(long)]
    output: PathBuf,
    /// Read trusted native-test tracking notes outside the checkout.
    #[arg(long, requires = "spec", conflicts_with = "nightly")]
    quarantine: Option<PathBuf>,
    #[command(flatten)]
    runtime: Runtime,
}

fn sarif(report: &Report, scope: &str) -> Value {
    let mut occurrences = std::collections::BTreeMap::new();
    let mut results = Vec::new();
    for issue in &report.findings {
        let ordinal = occurrences
            .entry((&issue.rule, &issue.file, &issue.evidence))
            .or_insert(0usize);
        *ordinal += 1;
        let id = fingerprint([
            "ci/v1",
            &issue.rule,
            &issue.file,
            &issue.evidence,
            &ordinal.to_string(),
        ]);
        let level = if issue.priority == Priority::Blocker {
            "error"
        } else {
            "warning"
        };
        let mut item = json!({
            "ruleId": issue.rule,
            "level": level,
            "partialFingerprints": {"alchemi/ci/v1": id},
            "message": {"text": format!("{}. {}", issue.title, issue.action)}
        });
        if issue.rule.starts_with("change.removed-") {
            // The old line may now refer to unrelated code or a missing file.
            item["properties"] = json!({
                "baseFile": issue.file, "baseLine": issue.line, "baseCommit": report.base_commit
            });
        } else {
            item["locations"] = json!([{"physicalLocation": {
                "artifactLocation": {"uri": utf8_percent_encode(&issue.file, PATH).to_string()},
                "region": {"startLine": issue.line}
            }}]);
        }
        results.push(item);
    }
    let mut properties = json!({
        "scope":scope,"headCommit":report.head_commit,"baseCommit":report.base_commit,
        "verdict":report.verdict,"behavior":report.behavior
    });
    if !report.excluded.is_empty() {
        properties["excluded"] = json!(report.excluded);
    }
    json!({
        "$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0",
        "runs":[{"tool":{"driver":{"name":"Alchemi","version":env!("CARGO_PKG_VERSION")}},
            "results":results,
            "invocations":[{"executionSuccessful":report.verdict!="incomplete"}],
            "properties":properties
        }]
    })
}

fn digest(report: &Report, scope: &str) -> String {
    let verdict = match report.verdict {
        "no-new-findings" if scope == "Nightly" => "No findings",
        "no-new-findings" => "No new findings",
        "review" => "Review needed",
        "blocked" => "Changes blocked",
        _ => "Incomplete evidence",
    };
    let mut text = format!("## Alchemi · {scope} · {verdict}\n\n");
    let behavior = match report.behavior {
        Status::Unverified => "unverified",
        Status::Passed => "passed",
        Status::Failed => "failed",
    };
    let head = report.head_commit.as_deref().expect("committed CI review");
    if scope == "Nightly" {
        writeln!(text, "Full inventory at `{head}`  ").unwrap();
    } else {
        writeln!(text, "Base `{}` → head `{head}`  ", report.base_commit).unwrap();
    }
    let count = |n: usize, label: &str| format!("{n} {label}{}", if n == 1 { "" } else { "s" });
    writeln!(
        text,
        "{} · {} · {} · Behavior **{behavior}**",
        count(report.impact.changed.len(), "supported input"),
        count(report.findings.len(), "finding"),
        count(report.impact.tests.len(), "affected test")
    )
    .unwrap();
    if let Some(pair) = &report.comparison {
        writeln!(
            text,
            "\nIsolated runs · {} regressions · {} missing checks · {} skipped tests on head",
            pair.regressions.len(),
            pair.removed_checks.len(),
            pair.current.skipped_tests.unwrap_or(0)
        )
        .unwrap();
        if let Some(replay) = &pair.test_replay {
            writeln!(text, "\n{}", replay.summary()).unwrap();
        }
        if pair.suite_changed {
            text.push_str("\nCollected test identities changed.\n");
        }
        if scope == "Nightly" {
            text.push_str("\nBoth runs used the same commit.\n");
            if let Some(sha) = &report.workspace_sha256 {
                writeln!(text, "\nNightly npm workspace · SHA-256 `{sha}`").unwrap();
            }
            for (stage, tool) in &report.missing_tools {
                writeln!(text, "\nFailed npm `{stage}` · `{tool}` was absent from PATH in two clean guests. Check the pinned image and dependencies before retrying.").unwrap();
            }
        }
    } else {
        text.push_str("\nStatic review only. No project tests ran.\n");
    }
    for skipped in report.excluded.iter().take(10) {
        let path = utf8_percent_encode(&skipped.path, PATH);
        writeln!(text, "\nNot reviewed · `{path}` · {}.", skipped.summary()).unwrap();
    }
    if report.excluded.len() > 10 {
        writeln!(
            text,
            "\n{} additional exclusions in review.json.",
            report.excluded.len() - 10
        )
        .unwrap();
    }
    if !report.unparsed.is_empty() {
        writeln!(
            text,
            "\nSyntax analysis was incomplete for {} files.",
            report.unparsed.len()
        )
        .unwrap();
    }
    for f in report.findings.iter().take(10) {
        let side = if f.rule.starts_with("change.removed-") {
            "base"
        } else {
            "head"
        };
        let path = utf8_percent_encode(&f.file, PATH).to_string();
        writeln!(
            text,
            "\n- {side} `{path}:{}` · `{}` · {}. {}",
            f.line, f.rule, f.title, f.action
        )
        .unwrap();
    }
    if report.findings.len() > 10 {
        writeln!(
            text,
            "\n{} additional findings in review.json.",
            report.findings.len() - 10
        )
        .unwrap();
    }
    text
}

fn destination(path: &Path, root: &Path) -> Result<PathBuf> {
    let parent = path.parent().context("missing output parent")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    }
    .canonicalize()?;
    let output = parent.join(path.file_name().context("missing output directory name")?);
    ensure!(
        !output.starts_with(root.canonicalize()?) && !output.try_exists()?,
        "choose a new CI output directory outside the repository"
    );
    Ok(output)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let output = destination(&args.output, &args.path)?;
    let scope = if args.nightly { "Nightly" } else { "Review" };
    let mut gate = args
        .quarantine
        .as_deref()
        .map(|dir| super::quarantine::Gate::open(&args.path, dir, &output))
        .transpose()?;
    let root = args.path.clone();
    let mut growth = Growth::new(args.limits);
    ensure!(
        growth.is_none() || args.scope.is_whole(),
        "growth limits count every committed source, remove --exclude"
    );
    let (report, code, inputs) = super::evaluate(
        super::Args {
            path: args.path,
            base: args.base.unwrap_or_else(|| args.head.clone()),
            head: Some(args.head),
            merge_base: args.merge_base,
            scope: args.scope,
            runtime: args.runtime,
            format: Format::Json,
        },
        args.nightly,
        args.workspace.as_deref(),
        gate.as_mut(),
        growth.as_mut(),
    )
    .inspect_err(|err| {
        if args.workspace_diagnostics
            && let Some(drift) = err.downcast_ref::<super::workspace::Drift>()
        {
            println!(
                "{}",
                json!({"workspaceDrift":{"changed":drift.changed,"total":drift.total}})
            );
        }
    })?;
    let review = if args.nightly {
        let mut inventory = serde_json::to_value(&report)?;
        inventory["scope"] = json!("nightly");
        serde_json::to_vec_pretty(&inventory)?
    } else {
        serde_json::to_vec_pretty(&report)?
    };
    let mut summary = digest(&report, scope);
    if report.comparison.is_some() && code != 0 {
        let run = alchemi_core::strengthen::digest(std::str::from_utf8(&review)?);
        writeln!(summary, "\nCI run ID (SHA-256 of review.json) · `{run}`")?;
    }
    let mut files = vec![];
    if args.embedded_python {
        // This supplemental search must not invalidate independent CI evidence.
        let hints = super::trace::inventory(&inputs.files, &report).unwrap_or_else(|_| {
            br#"{"version":1,"behavior":"unverified","unavailable":true}"#.to_vec()
        });
        files.push(("python-hints.json", hints));
    }
    let mut exit = code;
    if let Some(growth) = growth {
        let decision = growth.decision(&root, &report, code, &mut summary)?;
        exit = decision.exit;
        if args.growth_test_hints {
            let bytes = hints::artifact(&inputs.files, &report, &decision, &mut summary);
            files.push(("growth-tests.json", bytes));
        }
        files.push(("growth.json", decision.bytes));
    }
    if let Some(gate) = gate {
        let (decision, result) = gate.decision(&root, code)?;
        exit = result;
        if decision["excluded"] == true {
            writeln!(
                summary,
                "\n**alchemi-quarantined** · One native test flipped on retry. Raw exit {code}, gate exit {exit}. Tracking note `{}`.",
                decision["noteId"].as_str().context("missing note")?
            )?;
        } else {
            writeln!(summary, "\nQuarantine · No exclusions. Gate exit {exit}.")?;
        }
        files.push(("quarantine.json", serde_json::to_vec_pretty(&decision)?));
    }
    files.extend([
        (
            "review.sarif",
            serde_json::to_vec_pretty(&sarif(&report, scope))?,
        ),
        ("digest.md", summary.into_bytes()),
        ("review.json", review),
    ]);
    ensure!(
        files.iter().all(|(_, v)| v.len() <= 16 * 1024 * 1024),
        "CI artifact exceeds 16 MiB"
    );
    fs::create_dir(&output)?;
    for (name, data) in files {
        fs::File::create_new(output.join(name))?.write_all(&data)?;
    }
    println!(
        "Alchemi · {scope} · {} · {} findings",
        report.verdict,
        report.findings.len()
    );
    if exit != code && args.quarantine.is_some() {
        println!("alchemi-quarantined · raw exit {code} · gate exit {exit}");
    }
    Ok(ExitCode::from(exit))
}
