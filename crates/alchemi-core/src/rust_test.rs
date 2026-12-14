//! Native harness results. Only counts and fixed reason codes leave the CLI.
use crate::audit::Status;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(tag = "stage", rename_all = "camelCase", deny_unknown_fields)]
pub enum Attempt {
    BuildUnavailable,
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
    },
}

impl Attempt {
    pub fn valid(&self) -> bool {
        match self {
            Self::Complete {
                harnesses,
                passed,
                failed,
                ignored,
                signature,
            } => {
                (1..=64).contains(harnesses)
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
    pub attempts: Vec<Attempt>,
    pub behavior: Status,
    pub reason: &'static str,
}

pub fn verdict(attempts: &[Attempt], minimum: u32) -> (Status, &'static str) {
    use Status::*;
    let [a, b] = attempts else {
        return (Unverified, "notRun");
    };
    if !a.valid() || !b.valid() {
        return (Unverified, "invalidResult");
    }
    if a != b {
        return (Unverified, "inconsistentRuns");
    }
    match a {
        Attempt::BuildUnavailable => (Unverified, "buildUnavailable"),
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
    fn equal_totals_cannot_hide_different_tests_or_failure_sets() {
        let sample = |s: &str| Attempt::Complete {
            harnesses: 1,
            passed: 1,
            failed: 1,
            ignored: 0,
            signature: s.repeat(64),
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
