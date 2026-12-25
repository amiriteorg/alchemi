//! Reproduce one outcome from an operator-pinned committed CI comparison.
use super::super::{execute, graph};
use super::{Files, Project, Selection, base, bisect::Target, replay, spec};
use crate::sandbox::Runner;
use alchemi_core::{
    audit::{Runtime, Status},
    fingerprint,
    strengthen::digest,
    triage::{Evidence, Report, Restoration, Verdict},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// SHA-256 of the trusted review.json, including its exact whitespace.
    #[arg(long, requires = "spec")]
    run: String,
    /// Original committed CI review.json outside the checkout.
    #[arg(long)]
    report: PathBuf,
    /// Exact failed or unverified case, API step, journey or native suite.
    #[arg(long)]
    test: String,
    #[command(flatten)]
    runtime: super::Runtime,
}

fn artifact(root: &Path, path: &Path, run: &str) -> Result<Value> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    ensure!(
        fs::symlink_metadata(path)?.is_file() && !path.canonicalize()?.starts_with(root),
        "provide a regular CI report outside the checkout"
    );
    let mut raw = String::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut raw)?;
    ensure!(
        raw.len() as u64 <= LIMIT && digest(&raw) == run,
        "CI run digest mismatch or report too large"
    );
    let value = alchemi_adapters::openapi::unique_json(&raw)
        .map_err(|_| anyhow::anyhow!("expected a unique-key JSON report"))?;
    ensure!(
        value["version"] == 1
            && value["comparison"].is_object()
            && matches!(value["verdict"].as_str(), Some("blocked" | "incomplete")),
        "expected a failed or incomplete committed CI comparison"
    );
    Ok(value)
}

fn hex(id: &str) -> bool {
    id.bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

// Validate both sides against immutable local inputs before running either one.
struct Side {
    commit: String,
    files: Files,
    snapshot_id: String,
    recorded: Status,
    suite_id: Option<String>,
    skipped_tests: Option<u32>,
}

impl Side {
    fn load(p: &Project, ci: &Value, key: &str, baseline: bool) -> Result<Self> {
        let (revision, id, side) = if baseline {
            ("baseCommit", "baselineId", "baseline")
        } else {
            ("headCommit", "snapshotId", "current")
        };
        let commit = ci[revision].as_str().context("missing commit")?;
        ensure!(
            matches!(commit.len(), 40 | 64)
                && hex(commit)
                && base::resolve(&p.root, commit)? == commit,
            "expected a full local commit ID"
        );
        let files = base::load(
            &p.root,
            commit,
            Selection {
                browser: p.has_journeys(),
                ..Default::default()
            },
        )?;
        let snapshot_id = p.snapshot_id(&files)?;
        let run = &ci["comparison"][side];
        ensure!(
            ci[id] == snapshot_id && run["snapshotId"] == snapshot_id,
            "CI snapshot differs from local inputs"
        );
        let native = !key.contains(' ');
        let result = if native {
            &run["checks"][if key == "node:test" {
                "node:test"
            } else {
                "test"
            }]
        } else {
            &run["outcomes"][key]
        };
        let recorded = match result.as_str() {
            Some("passed") => Status::Passed,
            Some("failed") => Status::Failed,
            Some("unverified") => Status::Unverified,
            _ => anyhow::bail!("selected check missing from CI evidence"),
        };
        let (suite_id, skipped_tests) =
            if native && (run.get("suiteId").is_some() || run.get("skippedTests").is_some()) {
                let suite = run["suiteId"].as_str().context("missing suite identity")?;
                ensure!(suite.len() == 64 && hex(suite), "invalid suite identity");
                let skipped =
                    u32::try_from(run["skippedTests"].as_u64().context("missing skip count")?)?;
                (Some(suite.to_owned()), Some(skipped))
            } else {
                ensure!(
                    !native || recorded == Status::Unverified,
                    "missing native collection evidence"
                );
                (None, None)
            };
        Ok(Self {
            commit: commit.into(),
            files,
            snapshot_id,
            recorded,
            suite_id,
            skipped_tests,
        })
    }

    fn probe(
        &self,
        target: &Target<'_>,
        spec: &spec::Contract,
        serialized: &str,
        runner: &Runner,
    ) -> Result<Evidence> {
        let (input_id, attempts) = target.probe(spec, serialized, &self.files, runner)?;
        Ok(Evidence {
            commit: self.commit.clone(),
            snapshot_id: self.snapshot_id.clone(),
            input_id,
            recorded: self.recorded,
            suite_id: self.suite_id.clone(),
            skipped_tests: self.skipped_tests,
            attempts,
        })
    }
}

// Exercise the pinned runtime without project code or a network dependency.
fn health(runtime: Runtime, runner: &Runner) -> bool {
    let (module, source) = match runtime {
        Runtime::Node => ("probe.mjs", "export function probe(n){return n+1}"),
        Runtime::Python => ("probe.py", "def probe(n): return n+1\n"),
    };
    let request = json!({"files":{(module):source},"module":module,"export":"probe","args":[5],
        "samples":1,"checkInputs":false});
    runner
        .example(runtime, &request.to_string())
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<execute::Reply>(&bytes).ok())
        .is_some_and(|r| r.valid(1, None) && r.values == [json!(6)])
}

// Only restore one directly imported local module. Never replace the entry
// point, install packages, change a test or write the hybrid tree to disk.
fn restore(
    target: &Target<'_>,
    p: &Project,
    before: &Files,
    after: &Files,
    serialized: &str,
    runner: &Runner,
) -> Result<Option<Restoration>> {
    let Target::Case(case, _) = target else {
        return Ok(None);
    };
    let Some(source) = after.get(&case.module) else {
        return Ok(None);
    };
    let imports = if p.spec.runtime == Runtime::Python {
        alchemi_adapters::python::PythonSyntax::default().review(&case.module, source, None)
    } else {
        alchemi_adapters::WebSyntax::default().review(&case.module, source, &p.config, None)
    };
    let Ok(imports) = imports else {
        return Ok(None);
    };
    let prior = before.keys().cloned().collect();
    let current = after.keys().cloned().collect();
    let resolve = if p.spec.runtime == Runtime::Python {
        graph::resolve_python
    } else {
        graph::resolve
    };
    let deleted: std::collections::BTreeSet<_> = imports
        .imports
        .iter()
        .filter(|import| resolve(&case.module, &import.name, &current).is_none())
        .filter_map(|import| resolve(&case.module, &import.name, &prior))
        .filter(|path| !after.contains_key(path) && !replay::test(path) && !path.ends_with(".json"))
        .collect();
    if deleted.len() != 1 {
        return Ok(None);
    }
    let module = deleted.first().unwrap();
    let mut mixed = after.clone();
    mixed.insert(module.clone(), before[module].clone());
    let (input_id, attempts) = target.probe(&p.spec, serialized, &mixed, runner)?;
    let module_id = fingerprint(["triage/module/v1", module, &before[module]]);
    Ok(Some(Restoration {
        module_id,
        input_id,
        attempts,
    }))
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    let ci = artifact(&root, &args.report, &args.run)?;
    let project = super::load_project(&root, args.runtime, true)?
        .context("triage requires an external --spec, image and endpoint")?;
    let runner = project.runner.as_ref().context("missing runner")?;
    ensure!(
        ci["comparison"]["image"] == runner.image,
        "CI image mismatch"
    );
    let target = Target::select(&project.spec, &args.test)?;
    let serialized = serde_json::to_string(&project.spec)?;
    let base = Side::load(&project, &ci, &args.test, true)?;
    let head = Side::load(&project, &ci, &args.test, false)?;
    ensure!(
        head.recorded != Status::Passed,
        "choose a failed or unverified head check"
    );
    let mut report = Report {
        version: 1,
        run_id: args.run,
        image: runner.image.clone(),
        test: args.test,
        baseline: base.probe(&target, &project.spec, &serialized, runner)?,
        current: head.probe(&target, &project.spec, &serialized, runner)?,
        health: None,
        restoration: None,
        verdict: Verdict::Inconclusive,
    };
    // A missing entry point can prevent dispatch entirely. A separate
    // runtime outage would not explain those unexecuted checks.
    let present = |files: &Files| match &target {
        Target::Case(c, _) => files.contains_key(&c.module),
        Target::Step(s, _) => files.contains_key(&s.module),
        Target::Journey(j, ..) => files.contains_key(&j.page),
        Target::Native => true,
    };
    if report.needs_health() && present(&base.files) && present(&head.files) {
        report.health = Some(std::array::from_fn(|_| {
            health(project.spec.runtime, runner)
        }));
    } else if report.can_restore() {
        report.restoration = restore(
            &target,
            &project,
            &base.files,
            &head.files,
            &serialized,
            runner,
        )?;
    }
    let path = project.spec_path.as_deref().context("missing contract")?;
    ensure!(
        !path.canonicalize()?.starts_with(&root)
            && serde_json::to_string(
                &spec::load(&root, Some(path), None, None, &project.documents, false)?.spec
            )? == serialized
            && artifact(&root, &args.report, &report.run_id)? == ci,
        "triage inputs changed"
    );
    report.verdict = report.classify();
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &report)?;
    writeln!(out)?;
    Ok(ExitCode::from(if report.verdict == Verdict::Inconclusive {
        2
    } else {
        0
    }))
}
