//! Rebuild selected test inputs in memory. Keep the candidate's implementation.
use super::super::{Files, replay};
use super::{Args, Manifest, base, evaluate, inspect, python, trace};
use alchemi_core::{
    audit::Status,
    fingerprint,
    review::{FileRun, SelectedReplay, SelectedRuns, SelectedTrials},
    strengthen::digest,
};
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) fn load(root: &Path, rev: &str, expected: &str) -> Result<(String, Files)> {
    let commit = base::resolve(root, rev)?;
    let input = trace::snapshot(root, Some(&commit))?;
    ensure!(
        inspect::identity(&input) == expected,
        "original snapshot changed, plan tests again"
    );
    Ok((commit, input))
}

pub(super) fn binding(files: &BTreeMap<&str, &str>) -> String {
    let parts: Vec<_> = files
        .iter()
        .filter(|(k, _)| k.ends_with(".py"))
        .flat_map(|(&k, &v)| [k.to_owned(), digest(v)])
        .collect();
    digest(&parts.join("\0"))
}

fn comparable(a: &FileRun, b: &FileRun) -> bool {
    a.status != Status::Unverified
        && b.status != Status::Unverified
        && a.first
            .as_ref()
            .zip(b.first.as_ref())
            .is_some_and(|(x, y)| x.suite_id == y.suite_id && x.collected == y.collected)
}

fn trials(r: SelectedRuns) -> SelectedTrials {
    SelectedTrials {
        selection_id: r.selection_id,
        tests: r.tests,
    }
}

pub(super) fn compare(
    args: &Args,
    manifest: Option<&Manifest>,
    root: &Path,
    before: &Files,
    input: &Files,
    commit: String,
    report: &mut SelectedRuns,
) -> Result<()> {
    let old = python(before, manifest)?;
    let new = python(input, manifest)?;
    let changed: BTreeSet<_> = old
        .keys()
        .chain(new.keys())
        .copied()
        .filter(|p| replay::test(p) && old.get(p) != new.get(p))
        .collect();
    ensure!(
        changed.len() <= 256 && changed.iter().map(|p| p.len()).sum::<usize>() <= 65536,
        "too many changed test inputs"
    );
    let mut evidence = SelectedReplay {
        base_commit: commit.clone(),
        base_snapshot_id: inspect::identity(before),
        files: changed.iter().map(|p| p.to_string()).collect(),
        control: None,
        original: None,
    };
    if !changed.is_empty() {
        let control = evaluate(args, manifest, root, Some(commit.clone()), before, false)?.report;
        let mut mixed = input.clone();
        for path in changed {
            if let Some(&body) = old.get(path) {
                mixed.insert(path.to_owned(), body.to_owned());
            } else {
                mixed.remove(path);
            }
        }
        let original = evaluate(
            args,
            manifest,
            root,
            report.head_commit.clone(),
            &mixed,
            true,
        )?
        .report;
        // A failing control is still useful when checking a proposed bug fix.
        // Never use an altered collection or a skip as a successful comparison.
        let consistent = control
            .tests
            .iter()
            .zip(&original.tests)
            .zip(&report.tests)
            .all(|((a, b), c)| comparable(a, b) && comparable(a, c));
        report.status = if consistent {
            Status::combine([report.status, original.status].into_iter())
        } else {
            Status::Unverified
        };
        evidence.control = Some(trials(control));
        evidence.original = Some(trials(original));
    }
    ensure!(
        args.replay_from
            .as_deref()
            .is_some_and(|rev| base::resolve(root, rev).as_ref().ok() == Some(&commit)),
        "original revision changed during execution"
    );
    report.selection_id = fingerprint([
        "selected-replay/v1",
        &report.selection_id,
        &commit,
        &evidence.base_snapshot_id,
        evidence
            .control
            .as_ref()
            .map_or("", |r| r.selection_id.as_str()),
        evidence
            .original
            .as_ref()
            .map_or("", |r| r.selection_id.as_str()),
    ]);
    report.test_replay = Some(evidence);
    Ok(())
}
