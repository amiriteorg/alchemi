use crate::sandbox::Runner;
use alchemi_core::audit::{Check, PythonTests, Status, TestSuite};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    id: String,
    collected: u32,
    failed: u32,
    skipped: u32,
}

impl Reply {
    fn validate(self, framework: &'static str, min_tests: Option<u32>) -> Option<TestSuite> {
        if self.id.len() != 64
            || !self
                .id
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            || self.collected > 1_000_000
        {
            return None;
        }
        let passed = self
            .collected
            .checked_sub(self.failed)?
            .checked_sub(self.skipped)?;
        Some(TestSuite {
            framework,
            min_tests,
            id: self.id,
            collected: self.collected,
            passed,
            failed: self.failed,
            skipped: self.skipped,
        })
    }
}

pub(super) fn check(
    framework: PythonTests,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> Check {
    let mut check = Check {
        name: "test",
        status: Status::Unverified,
        evidence: "Enable the local sandbox to run the Python suite.",
        suite: None,
    };
    let Some(runner) = runner else { return check };
    let data = serde_json::json!({"files":files,"framework":framework});
    let suite = runner
        .python_suite(&data.to_string())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Reply>(&bytes).ok())
        .and_then(|reply| reply.validate(framework.label(), None));
    let Some(suite) = suite else {
        check.evidence = "No valid Python test results. Check discovery, imports, the pinned image and the runner deadline.";
        return check;
    };
    (check.status, check.evidence) = if suite.failed > 0 {
        (Status::Failed, "Python project tests failed.")
    } else if suite.collected == 0 {
        (
            Status::Unverified,
            "No Python tests were collected. Check file names and the selected framework.",
        )
    } else if suite.skipped > 0 {
        (
            Status::Unverified,
            "Some Python tests were skipped or marked as expected failures.",
        )
    } else {
        (Status::Passed, "All collected Python tests passed.")
    };
    check.suite = Some(suite);
    check
}

pub(super) fn node(min_tests: u32, files: &BTreeMap<&str, &str>, runner: Option<&Runner>) -> Check {
    let mut check = Check {
        name: "node:test",
        status: Status::Unverified,
        evidence: "Enable the local sandbox to collect Node tests.",
        suite: None,
    };
    let Some(runner) = runner else { return check };
    let data = serde_json::json!({"files":files});
    let suite = runner
        .node_suite(&data.to_string())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Reply>(&bytes).ok())
        .filter(|reply| reply.collected <= 10000)
        .and_then(|reply| reply.validate("node:test", Some(min_tests)));
    let Some(suite) = suite else {
        check.evidence = "Incomplete Node collection. Check for empty files, duplicate names, skipped suites, import failures or an unsupported runner.";
        return check;
    };
    (check.status, check.evidence) = if suite.failed > 0 {
        (Status::Failed, "Node project tests failed.")
    } else if suite.skipped > 0 {
        (
            Status::Unverified,
            "Some Node tests were skipped or marked TODO.",
        )
    } else if suite.collected < min_tests {
        (
            Status::Unverified,
            "Fewer Node tests ran than the contract requires. Check discovery and missing tests.",
        )
    } else {
        (
            Status::Passed,
            "All collected Node tests passed and met the required count.",
        )
    };
    check.suite = Some(suite);
    check
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_inconsistent_counts_or_bad_digests() {
        for (id, failed, skipped) in [("a", 2, 1), ("b", u32::MAX, 0), ("z", 0, 0)] {
            assert!(
                Reply {
                    id: id.repeat(64),
                    collected: 2,
                    failed,
                    skipped
                }
                .validate("unittest", None)
                .is_none()
            );
        }
    }
}
