//! Evidence for two independent executions per Xcode destination.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
pub enum Status {
    Passed,
    Failed,
    Skipped,
    #[serde(rename = "Expected Failure")]
    ExpectedFailure,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub file: String,
    pub line: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub id: String,
    pub ui: bool,
    pub status: Status,
    pub duration_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Simulator {
    pub device: String,
    pub runtime: String,
    pub appearance: &'static str,
    pub content_size: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub min_tests: u32,
    pub require_ui: bool,
    pub max_test_ms: Option<u32>,
}

#[derive(Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Passed,
    Failed,
    Unverified,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    pub simulator: Option<Simulator>,
    pub attempts: [Vec<Observation>; 2],
    pub suite_changed: bool,
    pub unstable: Vec<String>,
    pub slow: BTreeSet<String>,
    pub verdict: Verdict,
}

impl Policy {
    pub fn assess(
        &self,
        simulator: Option<Simulator>,
        attempts: [Vec<Observation>; 2],
    ) -> Destination {
        let [first, second] = &attempts;
        let suite_changed = !same_suite(first, second);
        let previous: BTreeMap<_, _> = first.iter().map(|t| (&t.id, t.status)).collect();
        let unstable = second
            .iter()
            .filter(|t| previous.get(&t.id).is_some_and(|s| *s != t.status))
            .map(|t| t.id.clone())
            .collect();
        let slow: BTreeSet<_> = attempts
            .iter()
            .flatten()
            .filter(|t| self.max_test_ms.is_some_and(|max| t.duration_ms > max))
            .map(|t| t.id.clone())
            .collect();
        let verdict = if !slow.is_empty()
            || attempts
                .iter()
                .flatten()
                .any(|t| t.status == Status::Failed)
        {
            Verdict::Failed
        } else if suite_changed
            || attempts.iter().any(|run| {
                run.is_empty()
                    || run.len() < self.min_tests as usize
                    || (self.require_ui && !run.iter().any(|t| t.ui))
                    || run.iter().any(|t| t.status != Status::Passed)
            })
        {
            Verdict::Unverified
        } else {
            Verdict::Passed
        };
        Destination {
            simulator,
            attempts,
            suite_changed,
            unstable,
            slow,
            verdict,
        }
    }
}

fn same_suite(a: &[Observation], b: &[Observation]) -> bool {
    fn identity(t: &Observation) -> (&str, bool) {
        (&t.id, t.ui)
    }
    a.iter().map(identity).eq(b.iter().map(identity))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub snapshot_id: String,
    pub image: String,
    pub policy: Policy,
    pub destinations: Vec<Destination>,
    pub different_suites: bool,
    pub verdict: Verdict,
}

impl Report {
    pub fn new(
        snapshot_id: String,
        image: String,
        policy: Policy,
        destinations: Vec<Destination>,
    ) -> Self {
        let different_suites = destinations
            .windows(2)
            .any(|pair| !same_suite(&pair[0].attempts[0], &pair[1].attempts[0]));
        let verdict = if destinations.iter().any(|d| d.verdict == Verdict::Failed) {
            Verdict::Failed
        } else if different_suites
            || destinations.is_empty()
            || destinations
                .iter()
                .any(|d| d.verdict == Verdict::Unverified)
        {
            Verdict::Unverified
        } else {
            Verdict::Passed
        };
        Self {
            version: 1,
            snapshot_id,
            image,
            policy,
            destinations,
            different_suites,
            verdict,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::{ExpectedFailure, Failed, Passed, Skipped};

    fn test(id: &str, status: Status, duration_ms: u32) -> Vec<Observation> {
        vec![Observation {
            id: id.into(),
            status,
            ui: true,
            location: None,
            duration_ms,
        }]
    }

    #[test]
    fn only_a_complete_repeated_suite_can_pass() {
        let policy = Policy {
            min_tests: 1,
            require_ui: true,
            max_test_ms: Some(50),
        };
        let pass = || test("a", Passed, 50);
        let mut unit = pass();
        unit[0].ui = false;
        for run in [
            vec![],
            unit,
            test("a", Skipped, 0),
            test("a", ExpectedFailure, 1),
            test("b", Passed, 1),
        ] {
            let result = policy.assess(None, [pass(), run]);
            assert!(result.verdict == Verdict::Unverified);
        }
        let stable = policy.assess(None, [pass(), pass()]);
        assert!(stable.verdict == Verdict::Passed);
        let other = policy.assess(None, [test("b", Passed, 1), test("b", Passed, 2)]);
        let report = Report::new(String::new(), String::new(), policy, vec![stable, other]);
        assert!(report.different_suites && report.verdict == Verdict::Unverified);
    }

    #[test]
    fn failures_and_slow_observations_survive_a_clean_rerun() {
        let policy = Policy {
            min_tests: 1,
            require_ui: false,
            max_test_ms: Some(50),
        };
        for (status, ms) in [(Failed, 1), (Passed, 51)] {
            let result = policy.assess(None, [test("a", status, ms), test("a", Passed, 50)]);
            assert!(result.verdict == Verdict::Failed);
            assert_eq!(result.unstable.contains(&"a".to_string()), status == Failed);
            assert_eq!(result.slow.contains("a"), ms > 50);
        }
    }
}
