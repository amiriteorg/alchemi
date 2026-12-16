//! Paired runs that differ only by a reviewed set of additional data pins.
use super::{Manifest, manifest};
use alchemi_core::{
    audit::Status,
    fingerprint,
    review::{FixtureChange, FixtureProbe, SelectedRuns, Trial},
};
use anyhow::{Context, Result, ensure};

// Host-only evidence. Never serialize case positions into reports.
#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Cases {
    pub(super) failed: Vec<u32>,
    pub(super) skipped: Vec<u32>,
}

impl Cases {
    pub fn valid(&self, t: &Trial) -> bool {
        let valid = |slots: &[u32], count: u32| {
            slots.len() == count as usize
                && slots.windows(2).all(|p| p[0] < p[1])
                && slots.last().is_none_or(|n| *n < t.collected)
        };
        self.failed.len() + self.skipped.len() <= 4096
            && valid(&self.failed, t.failed)
            && valid(&self.skipped, t.skipped)
            && self
                .failed
                .iter()
                .all(|n| self.skipped.binary_search(n).is_err())
    }
}

pub(super) struct Evaluation {
    pub samples: [Option<super::timing::Sample>; 2],
    pub events: [super::memory::Event; 2],
    pub report: SelectedRuns,
    pub cases: Vec<Option<Cases>>,
}

pub(super) fn expand(base: &Manifest, pins: &[String]) -> Result<Manifest> {
    ensure!(
        (1..=32).contains(&pins.len()) && base.pin_count() + pins.len() <= 512,
        "invalid probe fixture count"
    );
    let mut expanded = base.clone();
    for pin in pins {
        let (path, hash) = pin.rsplit_once('=').context("expected probe PATH=SHA256")?;
        ensure!(
            manifest::data_path(path, true)
                && path.len() <= 512
                && !expanded.fixtures.contains_key(path)
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid or overlapping probe fixture"
        );
        expanded.fixtures.insert(path.to_owned(), hash.to_owned());
    }
    Ok(expanded)
}

pub(super) fn change(a: &Evaluation, b: &Evaluation, i: usize) -> Option<FixtureChange> {
    let first = a.report.tests[i].first.as_ref()?;
    let second = b.report.tests[i].first.as_ref()?;
    let before = a.cases[i].as_ref()?;
    let after = b.cases[i].as_ref()?;
    if first.suite_id != second.suite_id
        || first.collected != second.collected
        || first.collected < a.report.min_tests
        || before.skipped != after.skipped
        || (first.failure_id == second.failure_id) != (before.failed == after.failed)
    {
        return None;
    }
    let still_failing = before
        .failed
        .iter()
        .filter(|n| after.failed.binary_search(n).is_ok())
        .count() as u32;
    Some(FixtureChange {
        now_passing: first.failed - still_failing,
        now_failing: second.failed - still_failing,
        still_failing,
    })
}

pub(super) fn compare(base: Evaluation, expanded: Evaluation) -> SelectedRuns {
    let changes: Vec<_> = (0..base.report.tests.len())
        .map(|i| change(&base, &expanded, i))
        .collect();
    let mut report = base.report;
    let mut extra = expanded.report;
    extra
        .fixtures
        .retain(|p, _| !report.fixtures.contains_key(p));
    report.selection_id = fingerprint([
        "fixture-comparison/v1",
        &report.selection_id,
        &extra.selection_id,
    ]);
    report.status = if changes.iter().any(Option::is_none)
        || report.status == Status::Unverified
        || extra.status == Status::Unverified
    {
        Status::Unverified
    } else {
        Status::combine([report.status, extra.status].into_iter())
    };
    report.fixture_probe = Some(FixtureProbe {
        fixtures: extra.fixtures,
        selection_id: extra.selection_id,
        tests: extra.tests,
        changes,
    });
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_slots_require_unique_disjoint_positions_within_the_same_suite() {
        let trial = Trial {
            suite_id: "a".repeat(64),
            collected: 4,
            failed: 2,
            skipped: 1,
            failure_id: Some("b".repeat(64)),
        };
        let valid = |failed: Vec<u32>, skipped: Vec<u32>| Cases { failed, skipped }.valid(&trial);
        assert!(valid(vec![0, 3], vec![2]));
        for bad in [vec![0], vec![0, 0], vec![1, 0], vec![1, 4], vec![1, 2]] {
            assert!(!valid(bad, vec![2]));
        }
        assert!(!valid(vec![0, 1], vec![]));
    }
}
