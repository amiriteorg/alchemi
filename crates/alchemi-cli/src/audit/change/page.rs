//! Generate from explicitly selected Git blobs. Keep the plan and assertions on the host.
use super::super::{browser, spec};
use super::base;
use crate::{
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::Status,
    journey::{Journey, RenderReport, RenderedJourney},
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
    /// Absolute operator-owned JSON plan outside the repository.
    #[arg(long)]
    plan: PathBuf,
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
    journeys: Vec<Journey>,
}

fn input(root: &Path, plan: &Plan) -> Result<String> {
    ensure!(
        plan.version == 1
            && matches!(plan.commit.len(), 40 | 64)
            && plan
                .commit
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            && base::resolve(root, &plan.commit)? == plan.commit,
        "expected a v1 render plan pinned to a full commit ID"
    );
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
    let tree = base::listing(root, &["ls-tree", "-rz", &plan.commit])?;
    let mut blobs = Vec::new();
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
        blobs.push((name, oid));
    }
    ensure!(names.is_empty(), "missing render input");
    let files = base::read_blobs(root, blobs, 2 * 1024 * 1024)?;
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

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(
        args.plan.is_absolute() && !args.plan.canonicalize()?.starts_with(&root),
        "use an absolute render plan outside the repository"
    );
    let text = sources::read(&args.plan)?;
    alchemi_adapters::openapi::unique_json(&text)
        .map_err(|_| anyhow::anyhow!("invalid render plan"))?;
    let plan: Plan =
        serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("invalid render plan"))?;
    let data = input(&root, &plan)?;
    let python = Runner::new(
        args.python_image.clone(),
        args.docker_socket.clone(),
        Backend::Docker,
    )?;
    let browser = Runner::generated_browser(args.browser_image.clone(), args.docker_socket)?;
    let page = python.render_html(&data)?;
    ensure!(
        python.render_html(&data)? == page,
        "generated pages differ between attempts"
    );
    let attempts = [visit(&browser, &page, &plan), visit(&browser, &page, &plan)];
    ensure!(
        sources::read(&args.plan)? == text,
        "render plan changed during verification"
    );
    let status = verdict(&attempts[0], &attempts[1]);
    let report = RenderReport {
        version: 1,
        commit: plan.commit,
        plan_sha256: digest(&text),
        python_image: args.python_image,
        browser_image: args.browser_image,
        inputs: plan.files.len(),
        page_sha256: digest(&page),
        page_bytes: page.len(),
        status,
        attempts,
    };
    serde_json::to_writer_pretty(io::stdout().lock(), &report)?;
    println!();
    Ok(ExitCode::from(match status {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified => 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
