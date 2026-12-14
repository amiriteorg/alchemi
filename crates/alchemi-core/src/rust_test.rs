//! Native harness results. Keep names and signatures private.
use crate::audit::Status;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(tag = "stage", rename_all = "camelCase", deny_unknown_fields)]
pub enum Attempt {
    BuildUnavailable {
        #[serde(rename = "oomLimitMiB", skip_serializing_if = "Option::is_none")]
        oom_limit_mib: Option<u32>,
    },
    CollectionUnavailable,
    ExecutionUnavailable,
    #[serde(skip_deserializing)]
    RunnerUnavailable,
    Complete {
        harnesses: u32,
        passed: u32,
        failed: u32,
        ignored: u32,
        // Includes harness identity and each test's actual outcome.
        #[serde(skip_serializing)]
        signature: String,
        #[serde(default, skip_serializing)]
        returns: Option<Vec<bool>>,
    },
}

impl Attempt {
    pub fn matches_budget(&self, large: bool) -> bool {
        match self {
            Self::BuildUnavailable {
                oom_limit_mib: Some(limit),
            } => *limit == if large { 6144 } else { 2048 },
            _ => true,
        }
    }

    pub fn valid(&self) -> bool {
        match self {
            Self::Complete {
                harnesses,
                passed,
                failed,
                ignored,
                signature,
                returns,
            } => {
                returns
                    .as_ref()
                    .is_none_or(|v| (1..=128).contains(&v.len()))
                    && (1..=64).contains(harnesses)
                    && u64::from(*passed) + u64::from(*failed) + u64::from(*ignored) <= 10000
                    && signature.len() == 64
                    && signature
                        .bytes()
                        .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            }
            _ => true,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub head_commit: String,
    pub snapshot_id: String,
    pub image: String,
    pub package: Option<String>,
    pub standalone: Option<String>,
    pub min_tests: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_profile: Option<&'static str>,
    pub inputs: Vec<String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fixtures: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_probe: Option<ReturnProbe>,
    pub attempts: Vec<Attempt>,
    pub behavior: Status,
    pub reason: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnProbe {
    pub file: String,
    pub lines: Vec<usize>,
    pub attempts: Vec<Attempt>,
    pub returned_early: Vec<usize>,
}

impl ReturnProbe {
    /// Only compare marker positions after both pairs agree on the entire suite.
    pub fn evaluate(&mut self, original: &[Attempt], minimum: u32) -> (Status, &'static str) {
        self.returned_early.clear();
        let base = verdict(original, minimum);
        if base.0 != Status::Passed {
            return base;
        }
        let incomplete = (Status::Unverified, "returnProbeIncomplete");
        if verdict(&self.attempts, minimum).0 != Status::Passed {
            return incomplete;
        }
        let (
            Attempt::Complete {
                signature: left,
                harnesses: a,
                passed: p,
                returns: None,
                ..
            },
            Attempt::Complete {
                signature: right,
                harnesses: b,
                passed: q,
                returns: Some(observed),
                ..
            },
        ) = (&original[0], &self.attempts[0])
        else {
            return incomplete;
        };
        if left != right
            || a != b
            || p != q
            || observed.len() != self.lines.len()
            || observed.len() > *p as usize
        {
            return incomplete;
        }
        self.returned_early = self
            .lines
            .iter()
            .zip(observed)
            .filter_map(|(&line, &early)| early.then_some(line))
            .collect();
        if self.returned_early.is_empty() {
            base
        } else {
            (Status::Unverified, "earlyReturnObserved")
        }
    }
}

pub fn verdict(attempts: &[Attempt], minimum: u32) -> (Status, &'static str) {
    use Status::*;
    let [a, b] = attempts else {
        return (Unverified, "notRun");
    };
    if !a.valid() || !b.valid() {
        return (Unverified, "invalidResult");
    }
    // A resource observation is advisory. It cannot change a build verdict.
    if a != b
        && !matches!(
            (a, b),
            (
                Attempt::BuildUnavailable { .. },
                Attempt::BuildUnavailable { .. }
            )
        )
    {
        return (Unverified, "inconsistentRuns");
    }
    match a {
        Attempt::BuildUnavailable { .. } => (Unverified, "buildUnavailable"),
        Attempt::CollectionUnavailable => (Unverified, "collectionUnavailable"),
        Attempt::ExecutionUnavailable => (Unverified, "executionUnavailable"),
        Attempt::RunnerUnavailable => (Unverified, "runnerUnavailable"),
        Attempt::Complete {
            passed,
            failed,
            ignored,
            ..
        } => {
            if *failed > 0 {
                (Failed, "testFailure")
            } else if *ignored > 0 {
                (Unverified, "ignoredTests")
            } else if *passed < minimum.max(1) {
                (Unverified, "insufficientTests")
            } else {
                (Passed, "repeatedPass")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_evidence_is_scoped_to_the_build_and_guest_limit() {
        let read = |s: &str| serde_json::from_str::<Attempt>(s).unwrap();
        let legacy = r#"{"stage":"buildUnavailable"}"#;
        let standard = r#"{"stage":"buildUnavailable","oomLimitMiB":2048}"#;
        let large = r#"{"stage":"buildUnavailable","oomLimitMiB":6144}"#;
        for data in [legacy, standard, large] {
            let a = read(data);
            assert_eq!(serde_json::to_string(&a).unwrap(), data);
            assert_eq!(a.matches_budget(false), data != large);
            assert_eq!(a.matches_budget(true), data != standard);
            for other in [legacy, data] {
                assert_eq!(
                    verdict(&[read(data), read(other)], 1),
                    (Status::Unverified, "buildUnavailable")
                );
            }
        }
        let wrong = read(r#"{"stage":"buildUnavailable","oomLimitMiB":1024}"#);
        assert!(!wrong.matches_budget(false) && !wrong.matches_budget(true));
        assert!(
            serde_json::from_str::<Attempt>(
                r#"{"stage":"buildUnavailable","oomLimitMiB":6144,"detail":"PRIVATE"}"#
            )
            .is_err()
        );
        assert_eq!(
            verdict(&[read(large), Attempt::RunnerUnavailable], 1).1,
            "inconsistentRuns"
        );
    }

    #[test]
    fn return_probe_needs_two_complete_matching_observations_of_the_original_suite() {
        let run = |id: &str, returns: Option<Vec<bool>>| Attempt::Complete {
            harnesses: 1,
            passed: 2,
            failed: 0,
            ignored: 0,
            signature: id.repeat(64),
            returns,
        };
        let original = [run("a", None), run("a", None)];
        let hit = || run("a", Some(vec![false, true]));
        let missed = || run("a", Some(vec![false, false]));
        let mut probe = ReturnProbe {
            file: "tests.rs".into(),
            lines: vec![3, 8],
            attempts: vec![hit(), hit()],
            returned_early: vec![],
        };
        assert_eq!(
            probe.evaluate(&original, 2),
            (Status::Unverified, "earlyReturnObserved")
        );
        assert_eq!(probe.returned_early, [8]);
        for invalid in [
            vec![hit()],
            vec![hit(), missed()],
            vec![
                run("b", Some(vec![false, false])),
                run("b", Some(vec![false, false])),
            ],
            vec![run("a", Some(vec![true])), run("a", Some(vec![true]))],
            vec![run("a", None), run("a", None)],
            vec![Attempt::ExecutionUnavailable, Attempt::ExecutionUnavailable],
        ] {
            probe.attempts = invalid;
            assert_eq!(
                probe.evaluate(&original, 2),
                (Status::Unverified, "returnProbeIncomplete")
            );
            assert!(probe.returned_early.is_empty());
        }
        probe.attempts = vec![missed(), missed()];
        assert_eq!(
            probe.evaluate(&original, 2),
            (Status::Passed, "repeatedPass")
        );
        assert_eq!(
            probe.evaluate(&original, 3),
            (Status::Unverified, "insufficientTests")
        );
    }

    #[test]
    fn equal_totals_cannot_hide_different_tests_or_failure_sets() {
        let sample = |s: &str| Attempt::Complete {
            harnesses: 1,
            passed: 1,
            failed: 1,
            ignored: 0,
            signature: s.repeat(64),
            returns: None,
        };
        for (a, b, expected) in [
            ("a", "b", Status::Unverified),
            ("b", "b", Status::Failed),
            ("x", "x", Status::Unverified),
        ] {
            assert_eq!(verdict(&[sample(a), sample(b)], 1).0, expected);
        }
        assert_eq!(verdict(&[sample("a")], 1).0, Status::Unverified);
    }
}
