//! Recheck one committed Python selection under two operator-pinned runtimes.
use super::{
    Args, Backend, Manifest, Status, evaluate_staged, fingerprint, fixtures, memory,
    probe::{Cases, Evaluation},
    review, timing,
};
use alchemi_core::review::Trial;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

pub(super) fn range(text: &str) -> Result<(u32, u32)> {
    let (a, b) = text.split_once('-').context("expected FIRST-LAST")?;
    let (first, last) = (a.parse::<u32>()?, b.parse::<u32>()?);
    ensure!(
        first > 0 && first <= last && text == format!("{first}-{last}"),
        "expected a positive, ordered line range"
    );
    Ok((first, last))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Scope<'a> {
    first_line: u32,
    pub(super) last_line: u32,
    full_suite_id: &'a str,
}

impl Scope<'_> {
    pub(super) fn binding(&self) -> String {
        format!(
            "pytest-range/v1/{}/{}-{}",
            self.full_suite_id, self.first_line, self.last_line
        )
    }
}

impl Args {
    pub(super) fn pytest_scope(&self) -> Option<Scope<'_>> {
        let (first_line, last_line) = self.pytest_range?;
        Some(Scope {
            first_line,
            last_line,
            full_suite_id: self.pytest_suite_id.as_deref()?,
        })
    }
}

fn transitions(a: &Trial, before: &Cases, b: &Trial, after: &Cases, minimum: u32) -> Option<Value> {
    if a.suite_id != b.suite_id
        || a.collected != b.collected
        || a.collected < minimum
        || !before.valid(a)
        || !after.valid(b)
        || (a.failure_id == b.failure_id) != (before.failed == after.failed)
    {
        return None;
    }
    // Visit only sparse failures and skips. All remaining identities passed twice under each setting.
    let overlap = |old: &[u32], new: &[u32]| {
        old.iter().filter(|n| new.binary_search(n).is_ok()).count() as u32
    };
    let remaining = |count, failed, skipped| json!({"passed":count - failed - skipped,"failed":failed,"skipped":skipped});
    let still_failed = overlap(&before.failed, &after.failed);
    let still_skipped = overlap(&before.skipped, &after.skipped);
    let failed_to_skip = overlap(&before.failed, &after.skipped);
    let skipped_to_fail = overlap(&before.skipped, &after.failed);
    let passed = remaining(
        a.collected - a.failed - a.skipped,
        b.failed - still_failed - skipped_to_fail,
        b.skipped - still_skipped - failed_to_skip,
    );
    Some(json!({
        "fromPassed": passed,
        "fromFailed": remaining(a.failed, still_failed, failed_to_skip),
        "fromSkipped": remaining(a.skipped, skipped_to_fail, still_skipped),
    }))
}

fn changes(before: &Evaluation, after: &Evaluation, index: usize) -> Option<Value> {
    let a = &before.report.tests[index];
    let b = &after.report.tests[index];
    // evaluate_staged retains positions only for two identical full observations.
    transitions(
        a.first.as_ref()?,
        before.cases[index].as_ref()?,
        b.first.as_ref()?,
        after.cases[index].as_ref()?,
        before.report.min_tests,
    )
}

pub(super) fn compare(
    args: &Args,
    root: &Path,
    input: &super::super::Files,
    manifest: Option<&Manifest>,
) -> Result<ExitCode> {
    ensure!(
        matches!(args.sandbox_backend, Backend::Docker),
        "runtime comparisons require Docker"
    );
    ensure!(
        args.compare_memory.is_none() || (args.test.len() == 1 && manifest.is_some()),
        "memory comparisons require one test file and a manifest"
    );
    ensure!(
        !args.extended_image_check || (args.test.len() == 1 && manifest.is_some()),
        "extended image checks require one test file and a manifest"
    );
    let head = args.head.as_deref().context("missing comparison commit")?;
    review::commit(root, head)?;
    alchemi_sandbox::validate_image(&args.sandbox_image)?;
    if let Some(other) = &args.compare_image {
        alchemi_sandbox::validate_image(other)?;
        ensure!(
            args.sandbox_image != *other,
            "expected two distinct image IDs"
        );
    }

    // Read the pins and stage the same committed bytes for both groups.
    let data = fixtures(root, Some(head), &args.fixture, manifest)?;
    let run = |image: &str, limit, helpers, profile| {
        let mut selection = args.clone();
        selection.sandbox_image = image.to_owned();
        selection.compare_cases = true;
        selection.memory_limit = limit;
        selection.generated_helpers = helpers;
        selection.profile_unittest = profile;
        // The helper comparison entry point already collects private case
        // positions at the ordinary helper deadline and mount mode.
        if args.profile_unittest && !profile && helpers {
            selection.compare_generated_helpers = true;
        }
        evaluate_staged(
            &selection,
            manifest,
            root,
            Some(head.to_owned()),
            input,
            false,
            &data,
        )
    };
    let (before, after, kind, domain) = if args.profile_unittest {
        (
            run(&args.sandbox_image, None, args.generated_helpers, false)?,
            run(&args.sandbox_image, None, args.generated_helpers, true)?,
            "pythonTimingComparison",
            "python-timing-comparison/v1",
        )
    } else if let Some(other) = &args.compare_image {
        (
            run(&args.sandbox_image, None, false, false)?,
            run(other, None, false, false)?,
            "pythonImageComparison",
            "python-image-comparison/v1",
        )
    } else if args.compare_generated_helpers {
        (
            run(&args.sandbox_image, None, false, false)?,
            run(&args.sandbox_image, None, true, false)?,
            "pythonHelperComparison",
            "python-helper-comparison/v1",
        )
    } else {
        (
            run(&args.sandbox_image, Some(512), false, false)?,
            run(&args.sandbox_image, args.compare_memory, false, false)?,
            "pythonMemoryComparison",
            "python-memory-comparison/v1",
        )
    };
    review::commit(root, head)?;
    let (a, b) = (&before.report, &after.report);
    ensure!(
        a.tests
            .iter()
            .map(|f| &f.test)
            .eq(b.tests.iter().map(|f| &f.test))
            && a.selection_id != b.selection_id,
        "inconsistent comparison scope"
    );
    let mut complete = true;
    let mut files = vec![];
    for (i, test) in a.tests.iter().enumerate() {
        let counts = changes(&before, &after, i);
        complete &= counts.is_some();
        files.push(json!({"test":test.test,"before":test,"after":b.tests[i],"transitions":counts}));
    }
    if args.compare_memory.is_some() {
        complete &= memory::consistent(before.events, a.status)
            && memory::consistent(after.events, b.status);
    }
    let timings = if args.profile_unittest {
        let lines = timing::lines(a, &after);
        complete &= b.status != Status::Passed || lines.is_some();
        Some(timing::report(a, lines))
    } else {
        None
    };
    let status = if !complete || [a.status, b.status].contains(&Status::Unverified) {
        Status::Unverified
    } else {
        Status::combine([a.status, b.status].into_iter())
    };
    // A comparison is not a SelectedRuns approval, even when both groups pass.
    // Bind the range explicitly so readers can detect a stripped scope.
    let scope = args.pytest_scope();
    let binding = scope
        .as_ref()
        .map(Scope::binding)
        .or_else(|| args.profile_unittest.then(|| timing::binding(a)));
    let parts = [domain, head, &a.selection_id, &b.selection_id];
    let mut result = json!({
        "version":1,"kind":kind,"headCommit":head,"snapshotId":a.snapshot_id,
        "comparisonId":fingerprint(parts.into_iter().chain(binding.as_deref())),
        "backend":a.backend,"framework":a.framework,"pythonRoot":a.python_root,"minTests":a.min_tests,
        "pytestAsyncio":a.pytest_asyncio,"diagnoseInputs":a.diagnose_inputs,"failureLines":a.failure_lines,
        "pythonPaths":a.python_paths,"fixtures":a.fixtures,"shellSources":a.shell_sources,
        "imageTools":a.image_tools,"packageFiles":a.package_files,
        "before":{"image":a.image,"selectionId":a.selection_id,"status":a.status},
        "after":{"image":b.image,"selectionId":b.selection_id,"status":b.status},
        "files":files,"status":status,"verifiedPatch":false
    });
    if let Some(profile) = timings {
        result["timing"] = profile;
    } else if let Some(limit) = args.compare_memory {
        result["memory"] = memory::report(&before, &after, status, limit);
    } else if args.compare_generated_helpers {
        result["helpers"] = json!({"deadlineSeconds":60,"before":"noexec","after":"exec"});
    } else {
        result["extendedImageCheck"] = json!(args.extended_image_check);
    }
    if let Some(scope) = scope {
        result["pytestRange"] = json!(scope);
    }
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &result)?;
    writeln!(out)?;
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
    fn equal_totals_can_hide_every_kind_of_transition() {
        let a = Trial {
            suite_id: "suite".into(),
            collected: 9,
            failed: 3,
            skipped: 3,
            failure_id: Some("first".into()),
        };
        let mut b = a.clone();
        let before = Cases {
            failed: vec![3, 4, 5],
            skipped: vec![6, 7, 8],
        };
        let mut after = Cases {
            failed: vec![1, 4, 7],
            skipped: vec![2, 5, 8],
        };
        // A changed set of failing positions requires a changed digest.
        assert!(transitions(&a, &before, &b, &after, 9).is_none());
        b.failure_id = Some("second".into());
        let counts = transitions(&a, &before, &b, &after, 9).unwrap();
        for row in ["fromPassed", "fromFailed", "fromSkipped"] {
            assert_eq!(counts[row], json!({"passed":1,"failed":1,"skipped":1}));
        }
        assert!(transitions(&a, &before, &b, &after, 10).is_none());
        assert!(transitions(&a, &before, &b, &before, 9).is_none());
        b.suite_id = "other".into();
        assert!(transitions(&a, &before, &b, &after, 9).is_none());
        b.suite_id = a.suite_id.clone();
        after.skipped[0] = 1;
        assert!(transitions(&a, &before, &b, &after, 9).is_none());
    }
}
