//! Hold the selected Python sources fixed and swap exactly one reviewed Git input.
use super::{
    Manifest, evaluate, evaluate_staged, fixtures, inspect, probe, python, review, select_tests,
    trace,
};
use crate::audit::change::trial;
use alchemi_core::{audit::Status, fingerprint, review::FileRun, strengthen::digest};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full commit ID supplying Python sources and the changed input.
    #[arg(long)]
    head: String,
    /// Reviewed candidate snapshot ID from test-plan.
    #[arg(long)]
    snapshot_id: String,
    /// Absolute external path to an ordinary Docker diagnostic report.
    #[arg(long)]
    report: PathBuf,
    #[arg(long)]
    report_sha256: String,
    /// Explicitly reviewed replacement for a single existing data or shell pin.
    #[arg(long, value_name = "PATH=SHA256")]
    input: String,
    /// Run an additional current test file within the existing Python scope on both sides.
    #[arg(long)]
    extra_test: Vec<String>,
    #[arg(long)]
    sandbox_image: String,
    #[arg(long)]
    docker_socket: PathBuf,
}

pub(super) fn replace(manifest: &mut Manifest, input: &str) -> Result<&'static str> {
    let (path, hash) = input.rsplit_once('=').context("expected PATH=SHA256")?;
    let (role, prior) = if let Some(value) = manifest.fixtures.get_mut(path) {
        ("fixture", value)
    } else if let Some(value) = manifest.shell_sources.get_mut(path) {
        ("shell", value)
    } else {
        anyhow::bail!("choose an approved fixture or shell source");
    };
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "expected lowercase SHA-256"
    );
    ensure!(hash != prior, "input is unchanged");
    *prior = hash.to_owned();
    Ok(role)
}

// The CLI can direct a local operator to a test by ordinal. Do not copy
// paths, pins, raw assertions, case identities or guest output into this view.
fn observation(file: &FileRun) -> Option<Value> {
    let repeated = file
        .diagnostics
        .as_ref()
        .filter(|d| d.state == "repeated")?;
    let run = file.first.as_ref()?;
    Some(json!({
        "status":file.status, "collected":run.collected,"executed":run.collected-run.skipped,"failed":run.failed,
        "skipped":run.skipped,"failures":repeated.failures
    }))
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    let check = || -> Result<()> {
        review::commit(&root, &args.head)?;
        ensure!(
            trial::external(&root, &args.report)? == args.report_sha256,
            "report digest mismatch"
        );
        Ok(())
    };
    check()?;
    let text = crate::sources::read(&args.report)?;
    ensure!(
        digest(&text) == args.report_sha256,
        "report changed during load"
    );
    let approved = alchemi_adapters::openapi::unique_json(&text)
        .map_err(|_| anyhow::anyhow!("invalid diagnostic report"))?;
    let base = approved["headCommit"]
        .as_str()
        .context("missing approved commit")?;
    review::commit(&root, base)?;
    let original = trace::snapshot(&root, Some(base))?;
    let (mut selection, manifest) = review::selection(
        &approved,
        &original,
        &root,
        base,
        &args.sandbox_image,
        &args.docker_socket,
        false,
    )?;
    let old = manifest.context("expected an approved input manifest")?;
    let mut new = old.clone();
    let role = replace(&mut new, &args.input)?;
    let current = trace::snapshot(&root, Some(&args.head))?;
    ensure!(
        inspect::identity(&current) == args.snapshot_id,
        "snapshot changed, plan tests again"
    );
    // All non-target pins must validate at both commits. No guest runs
    // until the replacement and the current test scope have been checked.
    let old_data = fixtures(&root, Some(base), &[], Some(&old))?;
    let new_data = fixtures(&root, Some(&args.head), &[], Some(&new))?;
    let order: Vec<_> = selection
        .test
        .iter()
        .chain(&args.extra_test)
        .map(String::as_str)
        .collect();
    select_tests(
        &python(&current, Some(&new))?,
        &order,
        selection.python_root.as_deref(),
    )?;
    ensure!(
        old.image_tools.is_empty() || order.len() <= 4,
        "too many tests with image tools"
    );

    let baseline = evaluate(
        &selection,
        Some(&old),
        &root,
        Some(base.to_owned()),
        &original,
        false,
    )?
    .report;
    ensure!(
        serde_json::to_value(&baseline)? == approved
            && baseline.tests.iter().all(|t| observation(t).is_some()),
        "approved tests did not reproduce"
    );
    let existing = selection.test.len();
    selection.test.extend(args.extra_test);
    selection.compare_cases = true;
    selection.head = Some(args.head.clone());
    selection.snapshot_id = args.snapshot_id.clone();
    let run = |manifest, data| {
        evaluate_staged(
            &selection,
            Some(manifest),
            &root,
            Some(args.head.clone()),
            &current,
            false,
            data,
        )
    };
    let before = run(&old, &old_data)?;
    let after = run(&new, &new_data)?;
    check()?;
    review::commit(&root, base)?;

    let mut comparable = true;
    let mut files = vec![];
    // evaluate sorts by path. Emit the approved order followed by the
    // operator's explicit additions, so consumers never need path names.
    for (index, path) in selection.test.iter().enumerate() {
        let i = before
            .report
            .tests
            .iter()
            .position(|t| t.test == *path)
            .context("missing selected file")?;
        ensure!(after.report.tests[i].test == *path, "selection changed");
        // Identical skip sets support comparisons only for executed cases.
        let change = probe::change(&before, &after, i).filter(|_| {
            before.report.tests[i]
                .first
                .as_ref()
                .is_some_and(|t| t.collected > t.skipped)
        });
        comparable &= change.is_some();
        let (scope, n) = if index < existing {
            ("approved", index + 1)
        } else {
            ("additional", index - existing + 1)
        };
        files.push(json!({
            "scope":scope, "index":n,
            "before":observation(&before.report.tests[i]), "after":observation(&after.report.tests[i]),
            "caseChange":change
        }));
    }
    let statuses = [baseline.status, before.report.status, after.report.status];
    let status = if !comparable || statuses.contains(&Status::Unverified) {
        Status::Unverified
    } else {
        Status::combine(statuses.into_iter())
    };
    let id = fingerprint([
        "input-impact/v1",
        &args.report_sha256,
        &args.head,
        &args.input,
        &before.report.selection_id,
        &after.report.selection_id,
        &selection.test.join("\0"),
    ]);
    let result = json!({
        "version":1,"comparisonId":id,"baseCommit":base,"headCommit":args.head,
        "snapshotId":args.snapshot_id,"reportSha256":args.report_sha256,"image":args.sandbox_image,
        "inputRole":role,"approvalStatus":baseline.status,"attemptsPerFile":2,
        "beforeSelectionId":before.report.selection_id,"afterSelectionId":after.report.selection_id,
        "files":files,"status":status,"behavior":"unverified","verifiedPatch":false
    });
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &result)?;
    writeln!(out)?;
    Ok(ExitCode::from(match status {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified => 2,
    }))
}
