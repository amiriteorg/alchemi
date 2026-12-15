//! Native harness results. Keep names and signatures private.
use crate::audit::Status;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(tag = "stage", rename_all = "camelCase", deny_unknown_fields)]
pub enum Attempt {
    BuildUnavailable {
        #[serde(rename = "oomLimitMiB", skip_serializing_if = "Option::is_none")]
        oom_limit_mib: Option<u32>,
        #[serde(rename = "lowSpaceLimitMiB", skip_serializing_if = "Option::is_none")]
        low_space_limit_mib: Option<u32>,
    },
    CollectionUnavailable,
    ExecutionUnavailable,
    #[serde(skip_deserializing)]
    RunnerUnavailable,
    #[serde(skip_deserializing)]
    RunnerDeadline {
        #[serde(rename = "limitSeconds")]
        limit_seconds: u64,
    },
    Complete {
        harnesses: u32,
        passed: u32,
        failed: u32,
        ignored: u32,
        // Includes harness identity and each test's actual outcome.
        #[serde(skip_serializing)]
        signature: String,
        #[serde(default, skip_serializing)]
        control: Option<String>,
        #[serde(default, skip_serializing)]
        returns: Option<Vec<bool>>,
    },
}

impl Attempt {
    pub fn matches_budget(&self, large: bool) -> bool {
        match self {
            Self::RunnerDeadline { limit_seconds } => {
                *limit_seconds == if large { 240 } else { 60 }
            }
            Self::BuildUnavailable {
                oom_limit_mib,
                low_space_limit_mib,
            } => {
                let (memory, space) = if large { (6144, 3072) } else { (2048, 1024) };
                oom_limit_mib.is_none_or(|limit| limit == memory)
                    && low_space_limit_mib.is_none_or(|limit| limit == space)
            }
            _ => true,
        }
    }

    pub fn valid(&self) -> bool {
        match self {
            Self::RunnerDeadline { limit_seconds } => matches!(limit_seconds, 60 | 240),
            Self::Complete {
                harnesses,
                passed,
                failed,
                ignored,
                signature,
                control,
                returns,
            } => {
                returns
                    .as_ref()
                    .is_none_or(|v| (1..=128).contains(&v.len()))
                    && (1..=64).contains(harnesses)
                    && u64::from(*passed) + u64::from(*failed) + u64::from(*ignored) <= 10000
                    && std::iter::once(signature).chain(control).all(|s| {
                        s.len() == 64
                            && s.bytes()
                                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
                    })
                    && !(control.is_some() && returns.is_some())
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored_replay: Option<IgnoredReplay>,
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

#[derive(Serialize)]
pub struct IgnoredReplay {
    pub status: &'static str,
    pub attempts: Vec<Attempt>,
}

impl IgnoredReplay {
    pub fn evaluate(&mut self, original: &[Attempt], minimum: u32) -> (Status, &'static str) {
        let baseline = verdict(original, minimum);
        if baseline.1 != "ignoredTests" {
            self.status = "notRun";
            return baseline;
        }
        self.status = "inconclusive";
        let result = verdict(&self.attempts, minimum);
        if result.0 == Status::Unverified {
            return baseline;
        }
        // The masked replay signature contains every harness and test, with
        // exactly the originally ignored identities marked as ignored.
        if let (
            Attempt::Complete {
                signature,
                harnesses,
                passed,
                ignored,
                control: None,
                returns: None,
                ..
            },
            Attempt::Complete {
                control: Some(control),
                harnesses: actual,
                passed: ok,
                failed,
                ignored: 0,
                returns: None,
                ..
            },
        ) = (&original[0], &self.attempts[0])
            && signature == control
            && harnesses == actual
            && passed + ignored == ok + failed
        {
            if result.0 == Status::Failed {
                self.status = "failed";
                return (Status::Failed, "ignoredReplayFailure");
            }
            self.status = "passed";
        }
        baseline
    }
}

/// Only the process holding both private harness signatures can make this comparison.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GuardComparison {
    NotRun,
    Inconclusive,
    DifferentSuite,
    Matched {
        newly_reached: Vec<usize>,
        newly_skipped: Vec<usize>,
        still_skipped: Vec<usize>,
    },
}

impl GuardComparison {
    /// Both images must receive the same original and instrumented payloads.
    /// Re-evaluate the traces here instead of trusting reported line sets.
    pub fn compare(left: &Report, right: &Report) -> Self {
        if left.image == right.image
            || left.head_commit != right.head_commit
            || left.min_tests != right.min_tests
            || left.package != right.package
            || left.standalone != right.standalone
            || left.ignored_replay.is_some()
            || right.ignored_replay.is_some()
            || left.build_profile != right.build_profile
            || left.inputs != right.inputs
            || left.fixtures != right.fixtures
        {
            return Self::Inconclusive;
        }
        let (Some(a), Some(b)) = (&left.return_probe, &right.return_probe) else {
            return Self::Inconclusive;
        };
        if a.file != b.file || a.lines != b.lines || a.lines.is_empty() {
            return Self::Inconclusive;
        }
        if left.attempts.is_empty() && right.attempts.is_empty() {
            return Self::NotRun;
        }
        let (Ok(before), Ok(after)) = (
            a.observations(&left.attempts, left.min_tests),
            b.observations(&right.attempts, right.min_tests),
        ) else {
            return Self::Inconclusive;
        };
        if left.attempts != right.attempts {
            return Self::DifferentSuite;
        }
        let mut newly_reached = Vec::new();
        let mut newly_skipped = Vec::new();
        let mut still_skipped = Vec::new();
        for ((&line, &was_early), &is_early) in a.lines.iter().zip(before).zip(after) {
            match (was_early, is_early) {
                (true, false) => newly_reached.push(line),
                (false, true) => newly_skipped.push(line),
                (true, true) => still_skipped.push(line),
                (false, false) => (),
            }
        }
        Self::Matched {
            newly_reached,
            newly_skipped,
            still_skipped,
        }
    }
}

impl ReturnProbe {
    /// Only compare marker positions after both pairs agree on the entire suite.
    pub fn evaluate(&mut self, original: &[Attempt], minimum: u32) -> (Status, &'static str) {
        self.returned_early.clear();
        let observed = match self.observations(original, minimum) {
            Ok(observed) => observed,
            Err(outcome) => return outcome,
        };
        self.returned_early = self
            .lines
            .iter()
            .zip(observed)
            .filter_map(|(&line, &early)| early.then_some(line))
            .collect();
        if self.returned_early.is_empty() {
            (Status::Passed, "repeatedPass")
        } else {
            (Status::Unverified, "earlyReturnObserved")
        }
    }

    fn observations(
        &self,
        original: &[Attempt],
        minimum: u32,
    ) -> Result<&[bool], (Status, &'static str)> {
        let base = verdict(original, minimum);
        if base.0 != Status::Passed {
            return Err(base);
        }
        let incomplete = Err((Status::Unverified, "returnProbeIncomplete"));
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
        Ok(observed)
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
        Attempt::RunnerDeadline { .. } => (Unverified, "runnerDeadline"),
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
    fn replay_needs_the_original_partition_and_matching_expanded_outcomes() {
        let run = |passed, failed, ignored, id: &str, mask: Option<&str>| Attempt::Complete {
            harnesses: 1,
            passed,
            failed,
            ignored,
            signature: id.repeat(64),
            control: mask.map(|m| m.repeat(64)),
            returns: None,
        };
        let original = || run(1, 0, 1, "a", None);
        let baseline = [original(), original()];
        let full = || run(2, 0, 0, "b", Some("a"));
        let failed = || run(1, 1, 0, "c", Some("a"));
        let mut replay = IgnoredReplay {
            status: "notRun",
            attempts: vec![full(), full()],
        };
        assert_eq!(
            replay.evaluate(&baseline, 2),
            (Status::Unverified, "ignoredTests")
        );
        assert_eq!(replay.status, "passed");
        let text = serde_json::to_string(&replay).unwrap();
        assert!(!text.contains("signature") && !text.contains("control"));
        assert_eq!(
            replay.evaluate(&baseline, 3),
            (Status::Unverified, "ignoredTests")
        );
        assert_eq!(replay.status, "inconclusive");
        replay.attempts = vec![failed(), failed()];
        assert_eq!(
            replay.evaluate(&baseline, 3),
            (Status::Failed, "ignoredReplayFailure")
        );
        assert_eq!(replay.status, "failed");
        for attempts in [
            vec![full()],
            vec![full(), failed()],
            vec![full(), run(2, 0, 0, "c", Some("a"))],
            vec![original(), original()],
            vec![Attempt::RunnerUnavailable, Attempt::RunnerUnavailable],
            (0..2).map(|_| run(2, 0, 0, "b", Some("d"))).collect(),
            (0..2).map(|_| run(1, 1, 0, "b", Some("d"))).collect(),
            (0..2).map(|_| run(1, 0, 0, "b", Some("a"))).collect(),
            (0..2).map(|_| run(0, 1, 1, "b", Some("a"))).collect(),
        ] {
            replay.attempts = attempts;
            assert_eq!(
                replay.evaluate(&baseline, 1),
                (Status::Unverified, "ignoredTests")
            );
            assert_eq!(replay.status, "inconclusive");
        }
        assert!(!run(2, 0, 0, "b", Some("x")).valid());
    }

    #[test]
    fn runner_deadline_is_host_only_and_requires_a_matching_pair() {
        let hit = || Attempt::RunnerDeadline { limit_seconds: 60 };
        let large = Attempt::RunnerDeadline { limit_seconds: 240 };
        let wire = r#"{"stage":"runnerDeadline","limitSeconds":60}"#;
        assert_eq!(serde_json::to_string(&hit()).unwrap(), wire);
        assert!(serde_json::from_str::<Attempt>(wire).is_err());
        assert!(hit().matches_budget(false) && !hit().matches_budget(true));
        assert!(large.matches_budget(true) && !large.matches_budget(false));
        assert!(!Attempt::RunnerDeadline { limit_seconds: 2 }.valid());
        assert_eq!(
            verdict(&[hit(), hit()], 1),
            (Status::Unverified, "runnerDeadline")
        );
        for other in [large, Attempt::RunnerUnavailable] {
            assert_eq!(
                verdict(&[hit(), other], 1),
                (Status::Unverified, "inconsistentRuns")
            );
        }
    }

    #[test]
    fn build_space_evidence_cannot_cross_profiles_or_change_the_verdict() {
        let parse = |s: &str| serde_json::from_str::<Attempt>(s).unwrap();
        let plain = r#"{"stage":"buildUnavailable"}"#;
        for (data, large) in [
            (
                r#"{"stage":"buildUnavailable","lowSpaceLimitMiB":1024}"#,
                false,
            ),
            (
                r#"{"stage":"buildUnavailable","oomLimitMiB":6144,"lowSpaceLimitMiB":3072}"#,
                true,
            ),
        ] {
            let a = parse(data);
            assert_eq!(serde_json::to_string(&a).unwrap(), data);
            assert!(a.matches_budget(large));
            assert!(!a.matches_budget(!large));
            for other in [plain, data] {
                assert_eq!(
                    verdict(&[parse(data), parse(other)], 1),
                    (Status::Unverified, "buildUnavailable")
                );
            }
        }
        let wrong =
            parse(r#"{"stage":"buildUnavailable","oomLimitMiB":6144,"lowSpaceLimitMiB":1024}"#);
        assert!(!wrong.matches_budget(false) && !wrong.matches_budget(true));
    }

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
            control: None,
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
    fn comparing_guards_requires_complete_private_traces_for_the_same_suite() {
        let report = |image: &str, id: &str, early: bool| {
            let run = |returns| Attempt::Complete {
                harnesses: 1,
                passed: 1,
                failed: 0,
                ignored: 0,
                signature: id.repeat(64),
                control: None,
                returns,
            };
            let marked = || run(Some(vec![early]));
            Report {
                version: 1,
                head_commit: "a".repeat(40),
                image: format!("sha256:{}", image.repeat(64)),
                snapshot_id: image.repeat(64),
                package: None,
                standalone: Some("tests.rs".into()),
                min_tests: 1,
                inputs: vec!["tests.rs".into()],
                fixtures: Default::default(),
                build_profile: None,
                attempts: vec![run(None), run(None)],
                ignored_replay: None,
                return_probe: Some(ReturnProbe {
                    file: "tests.rs".into(),
                    lines: vec![7],
                    attempts: vec![marked(), marked()],
                    returned_early: vec![],
                }),
                behavior: Status::Unverified,
                reason: "notRun",
            }
        };
        let a = report("a", "c", true);
        let mut b = report("b", "c", false);
        let compare = |other: &Report| GuardComparison::compare(&a, other);
        assert_eq!(
            compare(&b),
            GuardComparison::Matched {
                newly_reached: vec![7],
                newly_skipped: vec![],
                still_skipped: vec![]
            }
        );
        assert_eq!(compare(&a), GuardComparison::Inconclusive);
        assert_eq!(
            compare(&report("b", "d", false)),
            GuardComparison::DifferentSuite
        );
        b.min_tests = 2;
        assert_eq!(compare(&b), GuardComparison::Inconclusive);
        b.min_tests = 1;
        b.return_probe.as_mut().unwrap().attempts.pop();
        assert_eq!(compare(&b), GuardComparison::Inconclusive);
        assert!(!serde_json::to_string(&a).unwrap().contains(&"c".repeat(64)));
    }

    #[test]
    fn equal_totals_cannot_hide_different_tests_or_failure_sets() {
        let sample = |s: &str| Attempt::Complete {
            harnesses: 1,
            passed: 1,
            failed: 1,
            ignored: 0,
            signature: s.repeat(64),
            control: None,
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
