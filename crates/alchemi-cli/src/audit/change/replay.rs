//! Reapply the base test files without replacing the candidate implementation.
use super::super::{Files, Project, execute, graph, suite};
use alchemi_core::{
    audit::Status,
    review::{Comparison, TestReplay},
};
use anyhow::{Context, Result};

pub(super) fn test(path: &str) -> bool {
    if graph::test_path(path) {
        return true;
    }
    let Some((stem, _)) = path.rsplit('/').next().unwrap_or(path).rsplit_once('.') else {
        return false;
    };
    !path.ends_with(".py")
        && (stem.starts_with("test-") || stem.ends_with("-test") || stem.ends_with("_test"))
}

pub(super) fn run(
    p: &Project,
    pair: &Comparison,
    before: &Files,
    after: &Files,
    changed: &[String],
) -> Result<Option<TestReplay>> {
    let name = if p.spec.node_tests.is_some() {
        "node:test"
    } else if p.spec.python_tests.is_some() {
        "test"
    } else {
        return Ok(None);
    };
    if [&pair.baseline, &pair.current]
        .iter()
        .any(|run| run.checks.get(name) != Some(&Status::Passed) || run.suite_id.is_none())
    {
        return Ok(None);
    }
    let original = execute::runtime_files(&p.spec, before)?;
    let candidate = execute::runtime_files(&p.spec, after)?;
    let files: Vec<_> = changed
        .iter()
        .filter(|path| {
            before.get(*path) != after.get(*path)
                && test(path)
                && (original.contains_key(path.as_str()) || candidate.contains_key(path.as_str()))
        })
        .cloned()
        .collect();
    if files.is_empty() {
        return Ok(None);
    }
    let mut replay = TestReplay {
        files,
        control: None,
        first: None,
        second: None,
        status: Status::Unverified,
    };
    // A production entry point can have a test-like name. Restoring it
    // would test the old implementation and could manufacture a pass.
    if p.spec.requirements.iter().any(|r| {
        r.cases.iter().any(|c| replay.files.contains(&c.module))
            || r.api.iter().any(|a| replay.files.contains(&a.module))
    }) {
        return Ok(Some(replay));
    }
    let id = pair
        .baseline
        .suite_id
        .as_deref()
        .context("missing base suite")?;
    let runner = p.runner.as_ref().context("missing review runner")?;
    // The combined snapshot can exceed the runner budget even when both
    // individual snapshots fit. Never silently omit a test or source file.
    let mixed: Files = candidate
        .into_iter()
        .filter(|(k, _)| !test(k))
        .chain(
            original
                .iter()
                .map(|(&k, &v)| (k, v))
                .filter(|(k, _)| test(k)),
        )
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let Ok(mixed) = execute::runtime_files(&p.spec, &mixed) else {
        return Ok(Some(replay));
    };
    replay.control = suite::replay(&p.spec, &original, runner);
    if replay
        .control
        .as_ref()
        .is_some_and(|c| c.suite_id == id && c.collected > 0 && c.failed == 0 && c.skipped == 0)
    {
        replay.first = suite::replay(&p.spec, &mixed, runner);
        replay.second = suite::replay(&p.spec, &mixed, runner);
    }
    replay.status = replay.classify(id);
    Ok(Some(replay))
}
