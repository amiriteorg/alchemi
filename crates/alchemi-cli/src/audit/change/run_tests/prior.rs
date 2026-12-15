//! An operator-selected counterfactual, never an approval or a replay report.
use super::{Args, Backend, Manifest, Status, evaluate_staged, fixtures, impact, review};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

pub(super) fn compare(
    args: &Args,
    root: &Path,
    input: &super::super::Files,
    current: &Manifest,
    pin: &str,
) -> Result<ExitCode> {
    ensure!(
        matches!(args.sandbox_backend, Backend::Docker) && args.test.len() == 1,
        "prior inputs require Docker and one test file"
    );
    let head = args.head.as_deref().context("expected current commit")?;
    let source = args
        .input_from
        .as_deref()
        .context("expected prior commit")?;
    review::commit(root, head)?;
    review::commit(root, source)?;
    ensure!(head != source, "expected a different commit");
    let mut previous = current.clone();
    let role = impact::replace(&mut previous, pin)?;
    let (path, _) = pin.rsplit_once('=').context("expected a pin")?;
    // Only the named blob comes from the source commit. Never import its
    // tests, helpers, package layout, or any of its unreviewed siblings.
    let mut single = previous.clone();
    single.fixtures.retain(|p, _| p == path);
    single.shell_sources.retain(|p, _| p == path);
    single.package_files.clear();
    single.image_tools.clear();
    let old = fixtures(root, Some(source), &[], Some(&single))?;
    let data = fixtures(root, Some(head), &[], Some(current))?;
    let mut changed = data.clone();
    changed.extend(old);
    ensure!(
        changed != data && changed.len() == data.len(),
        "input is unchanged"
    );
    let run = |manifest, files| {
        evaluate_staged(
            args,
            Some(manifest),
            root,
            args.head.clone(),
            input,
            false,
            files,
        )
    };
    let reference = run(current, &data)?.report;
    ensure!(
        reference.status == Status::Passed,
        "current test must pass twice"
    );
    let result = run(&previous, &changed)?.report;
    review::commit(root, head)?;
    review::commit(root, source)?;
    let file = &result.tests[0];
    let d = file.diagnostics.as_ref().context("missing diagnostics")?;
    let a = reference.tests[0]
        .first
        .as_ref()
        .context("missing reference")?;
    let b = file.first.as_ref().context("missing prior observation")?;
    ensure!(
        d.state == "repeated" && a.suite_id == b.suite_id && a.collected == b.collected,
        "prior input changed the collection or did not repeat"
    );
    // Omit the input manifest, diagnostic prose and missing file names. A
    // synthetic combination must never be readable as an ordinary selection.
    let record = json!({
        "version":1,"kind":"inputControl","referenceId":reference.selection_id,
        "headCommit":head,"sourceCommit":source,"snapshotId":reference.snapshot_id,
        "inputRole":role,"behavior":"unverified","verifiedPatch":false,
        "result":{"test":file.test,"selectionId":result.selection_id,"status":file.status,
            "first":file.first,"second":file.second,
            "diagnostics":{"state":d.state,"failures":d.failures,"lines":d.lines}}
    });
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &record)?;
    writeln!(out)?;
    Ok(ExitCode::from(match result.status {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified => 2,
    }))
}
