//! Single-test quarantine policy. Never remove a test from discovery or execution.
use crate::{
    audit::Status,
    review::{Report, Trial},
};
use serde::{Deserialize, Serialize};

pub const LABEL: &str = "alchemi-quarantined";
pub const SAMPLES: usize = 6;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Note {
    pub version: u8,
    pub label: String,
    pub framework: String,
    pub commit: String,
    pub snapshot_id: String,
    pub scope_id: String,
    pub attempts: [Trial; SAMPLES],
}

fn hex(id: &str, n: usize) -> bool {
    id.len() == n
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

// A failure-set digest identifies one test only when the count is exactly one.
fn same_test(t: &Trial, first: &Trial, id: &str) -> bool {
    t.suite_id == first.suite_id
        && t.collected == first.collected
        && t.skipped == 0
        && match t.failed {
            0 => t.failure_id.is_none(),
            1 => t.failure_id.as_deref() == Some(id) && (id == t.suite_id) == (t.collected == 1),
            _ => false,
        }
}

impl Note {
    pub fn failure_id(&self) -> Option<&str> {
        let first = &self.attempts[0];
        let limit = match self.framework.as_str() {
            "node:test" => 10_000,
            "unittest" | "pytest" => 1_000_000,
            _ => return None,
        };
        let id = self.attempts.iter().find_map(|t| t.failure_id.as_deref())?;
        let failures = self.attempts.iter().filter(|t| t.failed == 1).count();
        (self.version == 1
            && self.label == LABEL
            && (hex(&self.commit, 40) || hex(&self.commit, 64))
            && [&self.scope_id, &self.snapshot_id, &first.suite_id, id]
                .iter()
                .all(|v| hex(v, 64))
            && (1..=limit).contains(&first.collected)
            && (3..SAMPLES).contains(&failures)
            && self.attempts.iter().all(|t| same_test(t, first, id)))
        .then_some(id)
    }

    pub fn matches_failure(&self, first: &Trial) -> bool {
        first.failed == 1
            && self
                .failure_id()
                .is_some_and(|id| same_test(first, &self.attempts[0], id))
    }

    pub fn confirmed(&self, first: &Trial, retries: &[Option<Trial>; 2]) -> bool {
        let Some(id) = self.failure_id() else {
            return false;
        };
        let [Some(a), Some(b)] = retries else {
            return false;
        };
        self.matches_failure(first)
            && same_test(a, first, id)
            && same_test(b, first, id)
            && (a.failed == 0 || b.failed == 0)
    }
}

/// A quarantine exception can cover only the native check. All other
/// results, including the raw failure itself, remain part of the report.
pub fn sole_failure(r: &Report, framework: &str) -> bool {
    let Some(c) = &r.comparison else {
        return false;
    };
    let name = if framework == "node:test" {
        "node:test"
    } else {
        "test"
    };
    r.verdict == "blocked"
        && r.behavior == Status::Failed
        && r.findings.is_empty()
        && r.unparsed.is_empty()
        && c.test_replay.is_none()
        && !c.suite_changed
        && c.removed_checks.is_empty()
        && !c.baseline.incomplete()
        && !c.current.incomplete()
        && c.current.suite_id.is_some()
        && c.current.blockers == 0
        && c.current.outcomes.values().all(|&s| s == Status::Passed)
        && c.current.checks.get(name) == Some(&Status::Failed)
        && c.current
            .checks
            .iter()
            .all(|(&key, &s)| key == name || s == Status::Passed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trial(failed: bool) -> Trial {
        Trial {
            suite_id: "a".repeat(64),
            collected: 2,
            failed: u32::from(failed),
            skipped: 0,
            failure_id: failed.then(|| "b".repeat(64)),
        }
    }
    fn note(mask: u8) -> Note {
        Note {
            version: 1,
            label: LABEL.into(),
            framework: "node:test".into(),
            commit: "0".repeat(40),
            snapshot_id: "1".repeat(64),
            scope_id: "2".repeat(64),
            attempts: std::array::from_fn(|i| trial(mask & (1 << i) != 0)),
        }
    }
    #[test]
    fn all_admission_sequences_require_three_failures_and_a_pass() {
        for mask in 0u8..64 {
            assert_eq!(
                note(mask).failure_id().is_some(),
                (3..6).contains(&mask.count_ones())
            );
        }
    }
    #[test]
    fn never_exclude_a_different_test_a_stable_failure_or_incomplete_results() {
        let n = note(7);
        let pass = Some(trial(false));
        let fail = Some(trial(true));
        assert!(n.confirmed(&trial(true), &[pass.clone(), fail.clone()]));
        assert!(!n.confirmed(&trial(true), &[fail.clone(), fail]));
        assert!(!n.confirmed(&trial(true), &[pass.clone(), None]));
        for invalid in [
            Trial {
                skipped: 1,
                ..trial(true)
            },
            Trial {
                collected: 3,
                ..trial(true)
            },
            Trial {
                suite_id: "c".repeat(64),
                ..trial(true)
            },
            Trial {
                failure_id: Some("c".repeat(64)),
                ..trial(true)
            },
            Trial {
                failed: 2,
                ..trial(true)
            },
            Trial {
                failure_id: None,
                ..trial(true)
            },
        ] {
            let mut bad = note(7);
            bad.attempts[0] = invalid.clone();
            assert!(bad.failure_id().is_none());
            assert!(!n.matches_failure(&invalid));
            assert!(!n.confirmed(&trial(true), &[Some(invalid), pass.clone()]));
        }
    }
}
