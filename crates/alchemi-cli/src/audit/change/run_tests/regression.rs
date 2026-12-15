//! Replay added tests against two implementations without checking out a mixed tree.
use super::super::{Files, replay};
use super::{
    Args, Backend, Manifest, Status, base, evaluate_staged, execute, fingerprint, fixtures,
    originals, probe, python, review, select_tests,
};
use alchemi_core::review::{FailureKind, FileRun};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

// An import, collection or runner failure is not a regression witness.
// Require all failures to have repeated assertion locations in this file.
fn located_assertions(test: &FileRun) -> bool {
    let Some((trial, diagnostics)) = test.first.as_ref().zip(test.diagnostics.as_ref()) else {
        return false;
    };
    trial.failed > 0
        && diagnostics.state == "repeated"
        && diagnostics.failures.get(&FailureKind::Assertion) == Some(&trial.failed)
        && diagnostics.lines.as_ref().is_some_and(|lines| {
            lines.iter().all(|l| l.kind == FailureKind::Assertion)
                && lines.iter().map(|l| l.count).sum::<u32>() == trial.failed
        })
}

fn outcome(before: &FileRun, after: &FileRun, comparable: bool) -> (Status, &'static str) {
    if !comparable || before.status == Status::Unverified || after.status == Status::Unverified {
        (Status::Unverified, "inconclusive")
    } else if after.status == Status::Failed {
        (Status::Failed, "candidateFailed")
    } else if before.status == Status::Passed {
        (Status::Failed, "noFailure")
    } else if located_assertions(before) {
        (Status::Passed, "distinguished")
    } else {
        (Status::Unverified, "unconfirmedFailure")
    }
}

fn stage(
    args: &Args,
    manifest: Option<&Manifest>,
    root: &Path,
    input: &Files,
    head: &str,
    baseline: &str,
    snapshot: &str,
) -> Result<(Files, Files)> {
    ensure!(
        matches!(args.sandbox_backend, Backend::Docker)
            && head != baseline
            && manifest.is_none_or(|m| m.package_files.is_empty()),
        "regression checks require Docker, distinct commits and no package files"
    );
    review::commit(root, head)?;
    review::commit(root, baseline)?;
    let (_, mut mixed) = originals::load(root, baseline, snapshot)?;
    let data = fixtures(root, Some(head), &args.fixture, manifest)?;
    ensure!(
        data == fixtures(root, Some(baseline), &args.fixture, manifest)?,
        "regression fixtures differ"
    );

    let new = python(input, manifest)?;
    let names: Vec<_> = args.test.iter().map(String::as_str).collect();
    let selected = select_tests(&new, &names, args.python_root.as_deref())?;
    // Check Git itself. A path missing from the source snapshot may still
    // be tracked, for example as a directory or an excluded file.
    let tree = base::listing(root, &["ls-tree", "-rzt", baseline])?;
    for entry in tree.split_terminator('\0') {
        let (_, path) = entry.split_once('\t').context("invalid baseline tree")?;
        ensure!(!selected.contains(path), "expected newly added test files");
    }
    for path in selected {
        ensure!(
            !matches!(path.rsplit('/').next(), Some("conftest.py" | "__init__.py")),
            "expected a test file, not package or collection setup"
        );
        mixed.insert(path.to_owned(), new[path].to_owned());
    }
    let old = python(&mixed, manifest)?;
    ensure!(
        old.keys()
            .chain(new.keys())
            .all(|p| !replay::test(p) || old.get(p) == new.get(p)),
        "another test or helper changed in the selection"
    );
    ensure!(
        old != new,
        "no implementation difference in the selected Python sources"
    );
    for mut files in [old, new] {
        files.extend(data.iter().map(|(p, body)| (p.as_str(), body.as_str())));
        execute::bounded_inputs(&files)?;
    }

    Ok((mixed, data))
}

pub(super) fn compare(
    args: &Args,
    root: &Path,
    input: &Files,
    manifest: Option<&Manifest>,
    baseline: &str,
) -> Result<ExitCode> {
    let head = args.head.as_deref().context("missing head")?;
    let snapshot = args
        .regression_snapshot_id
        .as_deref()
        .context("missing baseline snapshot")?;
    let (mixed, data) = stage(args, manifest, root, input, head, baseline, snapshot)?;
    // Bind the exact staged Python bytes on both sides. Retain private
    // outcome positions only when both guests agree on the entire result.
    let mut options = args.clone();
    options.compare_cases = true;
    let run = |commit: &str, files: &Files| {
        evaluate_staged(
            &options,
            manifest,
            root,
            Some(commit.to_owned()),
            files,
            true,
            &data,
        )
    };
    let before = run(baseline, &mixed)?;
    let after = run(head, input)?;
    review::commit(root, baseline)?;
    review::commit(root, head)?;
    let (a, b) = (&before.report, &after.report);
    ensure!(
        a.tests
            .iter()
            .map(|f| &f.test)
            .eq(b.tests.iter().map(|f| &f.test))
            && a.selection_id != b.selection_id,
        "inconsistent regression scope"
    );
    let mut files = Vec::new();
    let mut status = Status::Passed;
    for (i, (prior, current)) in a.tests.iter().zip(&b.tests).enumerate() {
        let changes = probe::change(&before, &after, i);
        let (result, reason) = outcome(prior, current, changes.is_some());
        if result == Status::Unverified || (result == Status::Failed && status == Status::Passed) {
            status = result;
        }
        files.push(
            json!({"test":current.test,"outcome":reason,"baseline":prior,"candidate":current,
            "changes":changes.filter(|_| result!=Status::Unverified)}),
        );
    }
    let report = json!({
        "version":1,"kind":"pythonRegression","baseCommit":baseline,"baseSnapshotId":snapshot,
        "headCommit":head,"snapshotId":b.snapshot_id,"baselineWithTestsId":a.snapshot_id,
        "comparisonId":fingerprint(["python-regression/v1",baseline,snapshot,head,&a.selection_id,&b.selection_id]),
        "baselineSelectionId":a.selection_id,"candidateSelectionId":b.selection_id,
        "framework":b.framework,"backend":b.backend,"image":b.image,"minTests":b.min_tests,
        "pythonRoot":b.python_root,"pythonPaths":b.python_paths,"pytestAsyncio":b.pytest_asyncio,
        "fixtures":b.fixtures,"shellSources":b.shell_sources,"imageTools":b.image_tools,
        "files":files,"status":status,"behavior":"unverified","verifiedPatch":false
    });
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &report)?;
    writeln!(out)?;
    Ok(ExitCode::from(match status {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified => 2,
    }))
}

// A successful static review establishes identity only. Outcomes are validated
// separately by the receipt reader. Never pass these settings to a runner.
pub(super) fn review_inputs(
    root: &Path,
    head: &str,
    pin: &str,
    report: &serde_json::Value,
) -> Result<ExitCode> {
    // Do not silently drop a new input role when translating the v1 scope.
    let fields = [
        "backend",
        "baseCommit",
        "baseSnapshotId",
        "baselineSelectionId",
        "baselineWithTestsId",
        "behavior",
        "candidateSelectionId",
        "comparisonId",
        "files",
        "fixtures",
        "framework",
        "headCommit",
        "image",
        "imageTools",
        "kind",
        "minTests",
        "pytestAsyncio",
        "pythonPaths",
        "pythonRoot",
        "shellSources",
        "snapshotId",
        "status",
        "verifiedPatch",
        "version",
    ];
    ensure!(
        report
            .as_object()
            .is_some_and(|r| r.len() == fields.len() && fields.iter().all(|k| r.contains_key(*k))),
        "unexpected regression fields"
    );
    ensure!(
        report["kind"] == "pythonRegression"
            && report["version"] == 1
            && report["backend"] == "docker"
            && report["behavior"] == "unverified"
            && report["verifiedPatch"] == false
            && report["headCommit"] == head,
        "expected regression evidence for this commit"
    );
    let value = |key: &str| report[key].as_str().context("missing regression identity");
    let base = value("baseCommit")?;
    let snapshot = value("baseSnapshotId")?;
    let input = super::trace::snapshot(root, Some(head))?;
    let rows = report["files"]
        .as_array()
        .filter(|rows| (1..=64).contains(&rows.len()))
        .context("expected 1 to 64 regression tests")?;
    // Only copy settings that can occur in the v1 regression mode.
    let mut scope = json!({
        "version":1,"backend":"docker","headCommit":head,"diagnose":true,"failureLines":true,
        "tests":rows.iter().map(|f| json!({"test":f["test"]})).collect::<Vec<_>>(),
    });
    for field in [
        "snapshotId",
        "framework",
        "minTests",
        "pythonRoot",
        "image",
        "fixtures",
        "pytestAsyncio",
    ] {
        scope[field] = report[field].clone();
    }
    if !report["pythonPaths"].is_null() {
        scope["pythonPaths"] = report["pythonPaths"].clone();
    }
    for field in ["shellSources", "imageTools"] {
        if !report[field]
            .as_object()
            .context("invalid input pins")?
            .is_empty()
        {
            scope[field] = report[field].clone();
        }
    }
    let (args, manifest) = review::selection(
        &scope,
        &input,
        root,
        head,
        value("image")?,
        Path::new(""),
        false,
    )?;
    let (mixed, data) = stage(&args, manifest.as_ref(), root, &input, head, base, snapshot)?;
    let selection = |files: &Files| -> Result<String> {
        let staged = super::prepare(&args, manifest.as_ref(), root, None, files, true, &data)?;
        ensure!(
            args.test
                .iter()
                .map(String::as_str)
                .eq(staged.selected.iter().copied()),
            "unexpected test order"
        );
        Ok(staged.selection_id(&args, &args.sandbox_image))
    };
    let before = selection(&mixed)?;
    let after = selection(&input)?;
    let comparison = fingerprint([
        "python-regression/v1",
        base,
        snapshot,
        head,
        &before,
        &after,
    ]);
    ensure!(
        before != after
            && report["baselineSelectionId"] == before
            && report["candidateSelectionId"] == after
            && report["baselineWithTestsId"] == super::inspect::identity(&mixed)
            && report["comparisonId"] == comparison,
        "regression input identity mismatch"
    );
    for row in rows {
        let test = row["test"].as_str().context("missing test")?;
        let limit = super::physical_lines(&input[test]);
        for side in ["baseline", "candidate"] {
            ensure!(row[side]["test"] == test, "inconsistent regression test");
            if let Some(lines) = row[side]["diagnostics"].get("lines") {
                for line in lines.as_array().context("invalid locations")? {
                    ensure!(
                        line["line"]
                            .as_u64()
                            .is_some_and(|n| n > 0 && n <= limit as u64),
                        "invalid test line"
                    );
                }
            }
        }
    }
    review::commit(root, base)?;
    review::commit(root, head)?;
    let result = json!({"version":1,"headCommit":head,"baseCommit":base,"comparisonId":comparison,
        "reportSha256":pin,"inputsMatch":true,"behavior":"unverified","verifiedPatch":false});
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::review::{FailureLine, FileDiagnostics, Trial};

    #[test]
    fn partial_locations_cannot_establish_a_regression() {
        let trial = Trial {
            suite_id: "suite".into(),
            collected: 3,
            failed: 2,
            skipped: 0,
            failure_id: Some("failures".into()),
        };
        let mut run = FileRun {
            test: "test_price.py".into(),
            status: Status::Failed,
            first: Some(trial.clone()),
            second: Some(trial),
            diagnostics: Some(FileDiagnostics {
                state: "repeated",
                failures: [(FailureKind::Assertion, 2)].into(),
                lines: None,
                missing_inputs: None,
                next: vec![],
            }),
        };
        assert!(!located_assertions(&run));
        for count in [1, 2] {
            run.diagnostics.as_mut().unwrap().lines = Some(vec![FailureLine {
                kind: FailureKind::Assertion,
                line: 7,
                count,
            }]);
            assert_eq!(located_assertions(&run), count == 2);
        }
    }
}
