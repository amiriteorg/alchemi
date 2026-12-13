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
    fn validate(self, framework: PythonTests) -> Option<TestSuite> {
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
        .and_then(|reply| reply.validate(framework));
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
                .validate(PythonTests::Unittest)
                .is_none()
            );
        }
    }
}
