//! Produce operator guidance from repeated, bounded observations only.
use alchemi_core::review::{FailureKind, FailureLine, FileDiagnostics, Trial};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    // Includes the assignment of kinds to failing IDs, so exchanging two
    // classifications cannot look stable just because the totals match.
    id: String,
    counts: BTreeMap<FailureKind, u32>,
    // Sorted host inventory slots. No guest-provided filename crosses the boundary.
    matches: Option<Vec<(usize, u32)>>,
    lines: Option<Vec<FailureLine>>,
    pub cases: Option<super::probe::Cases>,
}

impl Profile {
    pub fn valid(
        &self,
        failed: u32,
        inventory_size: Option<usize>,
        line_count: Option<usize>,
    ) -> bool {
        match (&self.lines, line_count) {
            (None, None) => {}
            (Some(lines), Some(limit)) => {
                let mut remaining = self.counts.clone();
                let mut seen = std::collections::BTreeSet::new();
                if lines.len() > 16 || lines.windows(2).any(|p| p[0].line > p[1].line) {
                    return false;
                }
                for row in lines {
                    let Some(n) = remaining.get_mut(&row.kind) else {
                        return false;
                    };
                    if row.line == 0
                        || row.line as usize > limit
                        || row.count == 0
                        || row.count > *n
                        || !seen.insert((row.line, row.kind))
                    {
                        return false;
                    }
                    *n -= row.count;
                }
            }
            _ => return false,
        }
        match (&self.matches, inventory_size) {
            (None, None) => {}
            (Some(matches), Some(size)) => {
                let mut remaining = self
                    .counts
                    .get(&FailureKind::MissingFile)
                    .copied()
                    .unwrap_or(0);
                if matches.len() > 16 || !matches.windows(2).all(|pair| pair[0].0 < pair[1].0) {
                    return false;
                }
                for &(slot, count) in matches {
                    if slot >= size || count == 0 || count > remaining {
                        return false;
                    }
                    remaining -= count;
                }
            }
            _ => return false,
        }
        self.id.len() == 64
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            && self.counts.values().all(|&n| n > 0)
            && self
                .counts
                .values()
                .try_fold(0u32, |sum, n| sum.checked_add(*n))
                == Some(failed)
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Observation {
    pub trial: Trial,
    pub profile: Option<Profile>,
}

pub(super) fn explain(
    first: Option<&Observation>,
    second: Option<&Observation>,
    min: u32,
    inventory: Option<&super::inventory::Inventory>,
) -> FileDiagnostics {
    let unavailable = |state, action| FileDiagnostics {
        state,
        failures: BTreeMap::new(),
        missing_inputs: None,
        lines: None,
        next: vec![action],
    };
    let (Some(a), Some(b)) = (first, second) else {
        return unavailable(
            "incomplete",
            "Check guest availability, imports and test collection before interpreting failures.",
        );
    };
    if a != b {
        return unavailable(
            "changed",
            "Repeat in fresh guests and check for unstable collection, results or failure categories.",
        );
    }
    let Some(profile) = &a.profile else {
        return unavailable(
            "incomplete",
            "Check that the guest supports failure categories.",
        );
    };
    let mut next = Vec::new();
    if a.trial.collected < min {
        next.push("Check test discovery and the requested minimum count.");
    }
    if a.trial.skipped != 0 {
        next.push("Review skip conditions and provide the required test environment.");
    }
    for kind in profile.counts.keys() {
        next.push(match kind {
            FailureKind::Assertion => "Check the expected behavior against the contract and reproduce with a minimal input.",
            FailureKind::MissingFile if profile.matches.as_ref().is_some_and(|m|!m.is_empty()) =>
                "Review matching Git paths in missingInputs. Verify prerequisites independently before changing test inputs.",
            FailureKind::MissingFile => "Check committed fixture pins and required executables in the guest image.",
            FailureKind::Import => "Check the Python import root, selected helpers and pinned project dependencies.",
            FailureKind::Permission => "Check guest file modes and writable temporary paths while preserving isolation.",
            FailureKind::Timeout => "Check the test deadline and external service assumptions in the isolated environment.",
            FailureKind::Process => "Reproduce the failed child process with the same offline tools and inputs.",
            FailureKind::Multiple => "Inspect setup, subtests and teardown for distinct failures of the same case.",
            FailureKind::Other => "Review the failing case in isolation with the same revision and dependencies.",
        });
    }
    FileDiagnostics {
        state: "repeated",
        failures: profile.counts.clone(),
        lines: profile.lines.clone(),
        missing_inputs: inventory
            .zip(profile.matches.as_deref())
            .map(|(i, m)| i.describe(m)),
        next,
    }
}
