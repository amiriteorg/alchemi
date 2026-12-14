//! Generate from explicitly selected Git blobs. Keep the plan and assertions on the host.
use super::super::{browser, spec};
use super::base;
use crate::{
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::Status,
    journey::{Journey, RenderFixOutcome, RenderFixReport, RenderReport, RenderedJourney},
    strengthen::digest,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full commit to test with an operator-approved followFiles list.
    #[arg(long)]
    head: Option<String>,
    /// Reproduce the plan commit's defect and verify a focused page change.
    #[arg(long, requires = "head")]
    verify_fix: bool,
    /// Absolute operator-owned JSON plan outside the repository.
    #[arg(long)]
    plan: PathBuf,
    /// Require the exact SHA-256 of the approved plan bytes before execution.
    #[arg(long)]
    plan_sha256: Option<String>,
    /// Full local image ID with Python 3 and the generator's dependencies.
    #[arg(long)]
    python_image: String,
    /// Full local image ID with Chromium, Playwright and axe.
    #[arg(long)]
    browser_image: String,
    #[arg(long)]
    docker_socket: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u8,
    commit: String,
    script: String,
    files: Vec<String>,
    #[serde(default, rename = "followFiles")]
    follow_files: Vec<String>,
    journeys: Vec<Journey>,
}

fn validate_commit(root: &Path, id: &str) -> Result<()> {
    ensure!(
        matches!(id.len(), 40 | 64)
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            && base::resolve(root, id)? == id,
        "expected a full commit ID"
    );
    Ok(())
}

fn selected(root: &Path, id: &str, mut names: BTreeSet<&str>) -> Result<BTreeMap<String, String>> {
    let tree = base::listing(root, &["ls-tree", "-rz", id])?;
    let mut blobs = BTreeMap::new();
    for record in tree.split_terminator('\0') {
        let (header, name) = record.split_once('\t').context("invalid render tree")?;
        if !names.remove(name) {
            continue;
        }
        let (mode, oid) = header
            .split_once(" blob ")
            .context("invalid render entry")?;
        ensure!(
            matches!(mode, "100644" | "100755"),
            "expected regular render files"
        );
        blobs.insert(name.to_owned(), oid.to_owned());
    }
    ensure!(names.is_empty(), "missing render input");
    Ok(blobs)
}

fn input(root: &Path, plan: &Plan, head: &str) -> Result<String> {
    ensure!(plan.version == 1, "expected a v1 render plan");
    validate_commit(root, &plan.commit)?;
    ensure!(
        (1..=8).contains(&plan.journeys.len()),
        "expected 1–8 browser journeys"
    );
    for journey in &plan.journeys {
        ensure!(
            journey.page == "index.html",
            "rendered journeys must target index.html"
        );
        spec::validate_journey(journey)?;
    }
    let mut names = BTreeSet::new();
    ensure!(
        (1..=2000).contains(&plan.files.len()),
        "expected 1–2000 render files"
    );
    for name in &plan.files {
        ensure!(
            sources::valid_relative_path(name)
                && !name.split('/').any(|p| p.starts_with('.')
                    || matches!(
                        p,
                        "node_modules" | "target" | "dist" | "coverage" | "__pycache__"
                    ))
                && matches!(
                    name.rsplit_once('.').map(|(_, ext)| ext),
                    Some(
                        "py" | "toml"
                            | "html"
                            | "js"
                            | "mjs"
                            | "ts"
                            | "css"
                            | "svg"
                            | "rs"
                            | "json"
                            | "txt"
                            | "md"
                            | "yaml"
                            | "yml"
                            | "csv"
                    )
                )
                && names.insert(name.as_str()),
            "invalid or duplicate render input"
        );
    }
    ensure!(
        plan.script.ends_with(".py") && names.contains(plan.script.as_str()),
        "select a Python entry point among the inputs"
    );
    let mut follow = BTreeSet::new();
    for name in &plan.follow_files {
        ensure!(
            names.contains(name.as_str())
                && matches!(
                    name.rsplit_once('.').map(|(_, ext)| ext),
                    Some("html" | "css" | "js" | "mjs" | "svg")
                )
                && follow.insert(name.as_str()),
            "invalid or duplicate follow file"
        );
    }
    let blobs = if head == plan.commit {
        selected(root, head, names)?
    } else {
        ensure!(
            !follow.is_empty(),
            "a different commit requires followFiles"
        );
        validate_commit(root, head)?;
        let approved = selected(root, &plan.commit, names.clone())?;
        let current = selected(root, head, names)?;
        ensure!(
            current.iter().all(
                |(path, oid)| follow.contains(path.as_str()) || approved.get(path) == Some(oid)
            ),
            "pinned render input changed"
        );
        current
    };
    let files = base::read_blobs(
        root,
        blobs
            .iter()
            .map(|(name, oid)| (name.as_str(), oid.as_str()))
            .collect(),
        2 * 1024 * 1024,
    )?;
    ensure!(
        files
            .iter()
            .map(|(path, text)| path.len() + text.len())
            .sum::<usize>()
            <= 32 * 1024 * 1024,
        "render inputs exceed 32 MiB"
    );
    Ok(serde_json::to_string(
        &json!({"script":plan.script,"files":files}),
    )?)
}

fn visit(browser: &Runner, page: &str, plan: &Plan) -> Vec<RenderedJourney> {
    let assets = BTreeMap::from([("index.html", page)]);
    plan.journeys
        .iter()
        .enumerate()
        .map(|(i, j)| {
            let mut issues = vec![];
            let result = browser::observe(j, &assets, Some(browser), "RENDER", i + 1, &mut issues);
            RenderedJourney { result, issues }
        })
        .collect()
}

// Compare evidence classes, not wall-clock readings. A changing failure cannot
// establish a reproducible defect. Keep both sets of measurements in the report.
fn signature(visit: &RenderedJourney) -> serde_json::Value {
    let r = &visit.result;
    let rules: Vec<_> = visit
        .issues
        .iter()
        .map(|issue| (&issue.rule, &issue.priority))
        .collect();
    json!([
        r.status,
        r.completed_steps,
        r.mismatches,
        r.selectors,
        r.reload_checks,
        r.transition.as_ref().map(|t| &t.checks),
        r.page_errors,
        r.blocked_requests,
        r.accessibility,
        rules
    ])
}

fn verdict(a: &[RenderedJourney], b: &[RenderedJourney]) -> Status {
    if a.is_empty()
        || a.len() != b.len()
        || a.iter().zip(b).any(|(x, y)| {
            x.result.status == Status::Unverified
                || x.result.blocked_requests != Some(0)
                || signature(x) != signature(y)
        })
    {
        return Status::Unverified;
    }
    Status::combine(a.iter().map(|v| v.result.status))
}

// Compare every path, including directories (even empty ones), modes and
// gitlinks. Do not rely on diff drivers, rename heuristics or submodule config.
fn fix_scope(root: &Path, plan: &Plan, head: &str) -> Result<usize> {
    let before = base::listing(root, &["ls-tree", "-rtz", &plan.commit])?;
    let after = base::listing(root, &["ls-tree", "-rtz", head])?;
    let mut remaining = after.split_terminator('\0');
    let mut changed = 0;
    let allowed: BTreeSet<_> = plan.follow_files.iter().map(String::as_str).collect();
    for entry in before.split_terminator('\0') {
        let next = remaining.next().context("deletion outside fix scope")?;
        if entry == next {
            continue;
        }
        let (old, name) = entry.split_once('\t').context("invalid Git listing")?;
        let (new, path) = next.split_once('\t').context("invalid Git listing")?;
        let old_kind = old.rsplit_once(' ').context("invalid tree entry")?.0;
        let new_kind = new.rsplit_once(' ').context("invalid tree entry")?.0;
        ensure!(
            name == path && old_kind == new_kind,
            "path or mode change outside fix scope"
        );
        if old_kind != "040000 tree" {
            ensure!(
                matches!(old_kind, "100644 blob" | "100755 blob") && allowed.contains(name),
                "file change outside fix scope"
            );
            changed += 1;
        }
    }
    ensure!(
        remaining.next().is_none() && changed > 0,
        "invalid or empty fix scope"
    );
    Ok(changed)
}

fn outcome(before: &RenderReport, after: &RenderReport) -> RenderFixOutcome {
    use RenderFixOutcome::*;
    if [before, after].iter().any(|report| {
        report.status == Status::Unverified
            || report
                .attempts
                .iter()
                .flatten()
                .any(|visit| browser::missing_samples(&visit.result))
    }) {
        Incomplete
    } else if before.page_sha256 == after.page_sha256 {
        UnchangedPage
    } else if before.status != Status::Failed {
        BaselinePassed
    } else if after.status == Status::Failed {
        CandidateFailed
    } else if after
        .attempts
        .iter()
        .flatten()
        .any(|v| !v.issues.is_empty())
    {
        ReviewRequired
    } else {
        JourneysVerified
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(
        args.plan.is_absolute() && !args.plan.canonicalize()?.starts_with(&root),
        "use an absolute render plan outside the repository"
    );
    let text = sources::read(&args.plan)?;
    let plan_sha256 = digest(&text);
    ensure!(
        args.plan_sha256
            .as_ref()
            .is_none_or(|pin| pin == &plan_sha256),
        "unexpected render plan digest"
    );
    alchemi_adapters::openapi::unique_json(&text)
        .map_err(|_| anyhow::anyhow!("invalid render plan"))?;
    let plan: Plan =
        serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("invalid render plan"))?;
    let head = args.head.as_deref().unwrap_or(&plan.commit);
    let data = input(&root, &plan, head)?;
    let changed = args
        .verify_fix
        .then(|| fix_scope(&root, &plan, head))
        .transpose()?;
    let python = Runner::new(
        args.python_image.clone(),
        args.docker_socket.clone(),
        Backend::Docker,
    )?;
    let browser = Runner::generated_browser(args.browser_image.clone(), args.docker_socket)?;
    let check = |commit: &str, data: &str| -> Result<RenderReport> {
        let page = python.render_html(data)?;
        ensure!(
            python.render_html(data)? == page,
            "generated pages differ between attempts"
        );
        let attempts = [visit(&browser, &page, &plan), visit(&browser, &page, &plan)];
        ensure!(
            sources::read(&args.plan)? == text,
            "render plan changed during verification"
        );
        Ok(RenderReport {
            version: 1,
            commit: commit.to_owned(),
            plan_sha256: plan_sha256.clone(),
            python_image: args.python_image.clone(),
            browser_image: args.browser_image.clone(),
            inputs: plan.files.len(),
            page_sha256: digest(&page),
            page_bytes: page.len(),
            status: verdict(&attempts[0], &attempts[1]),
            attempts,
        })
    };
    let code = if let Some(changed_files) = changed {
        let baseline = check(&plan.commit, &input(&root, &plan, &plan.commit)?)?;
        let candidate = check(head, &data)?;
        let outcome = outcome(&baseline, &candidate);
        let proof = RenderFixReport {
            version: 1,
            outcome,
            changed_files,
            baseline,
            candidate,
        };
        serde_json::to_writer_pretty(io::stdout().lock(), &proof)?;
        match outcome {
            RenderFixOutcome::JourneysVerified => 0,
            RenderFixOutcome::CandidateFailed => 1,
            _ => 2,
        }
    } else {
        let report = check(head, &data)?;
        serde_json::to_writer_pretty(io::stdout().lock(), &report)?;
        match report.status {
            Status::Passed => 0,
            Status::Failed => 1,
            Status::Unverified => 2,
        }
    };
    println!();
    Ok(ExitCode::from(code))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_repeated_blocker_does_not_replace_missing_budget_evidence() {
        let j = serde_json::from_value(
            json!({"page":"index.html","viewport":"desktop","expect":[{"id":"total","text":"ok"}]}),
        )
        .unwrap();
        let mut result = browser::observe(&j, &BTreeMap::new(), None, "RENDER", 1, &mut vec![]);
        result.status = Status::Failed;
        result.max_lcp_ms = Some(2500);
        assert!(browser::missing_samples(&result));
        result.lcp_ms = Some(3000);
        assert!(!browser::missing_samples(&result));
    }

    #[test]
    fn inconsistent_results_never_become_a_reproduced_failure() {
        let j = serde_json::from_value(
            json!({"page":"index.html","viewport":"desktop","expect":[{"id":"total","text":"ok"}]}),
        )
        .unwrap();
        let visit = |id: &str| {
            let mut issues = vec![];
            let mut result = browser::observe(&j, &BTreeMap::new(), None, "RENDER", 1, &mut issues);
            result.status = Status::Failed;
            result.blocked_requests = Some(0);
            result.mismatches.push(id.to_owned());
            RenderedJourney { result, issues }
        };
        assert_eq!(verdict(&[], &[]), Status::Unverified);
        assert_eq!(verdict(&[visit("a")], &[visit("b")]), Status::Unverified);
        assert_eq!(verdict(&[visit("a")], &[]), Status::Unverified);
        assert_eq!(verdict(&[visit("a")], &[visit("a")]), Status::Failed);
    }
}
