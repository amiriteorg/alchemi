use crate::sandbox::Runner;
use alchemi_core::audit::{Check, PythonTests, Status, TestSuite};
use alchemi_core::review::Trial;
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

fn digest(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

impl Reply {
    fn validate(self, framework: &'static str, min_tests: Option<u32>) -> Option<TestSuite> {
        if !digest(&self.id) || self.collected > 1_000_000 {
            return None;
        }
        let passed = self
            .collected
            .checked_sub(self.failed)?
            .checked_sub(self.skipped)?;
        Some(TestSuite {
            failure_id: None,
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

pub(super) fn replay(
    spec: &super::spec::Contract,
    files: &BTreeMap<&str, &str>,
    runner: &Runner,
) -> Option<Trial> {
    let mut request = serde_json::json!({"files":files,"replay":true});
    let (bytes, label, min) = if let Some(policy) = spec.node_tests {
        (
            runner.node_suite(&request.to_string()).ok()?,
            "node:test",
            Some(policy.min_tests),
        )
    } else {
        let framework = spec.python_tests?;
        request["framework"] = serde_json::json!(framework);
        (
            runner.python_suite(&request.to_string()).ok()?,
            framework.label(),
            None,
        )
    };
    trial(&bytes, label, min)
}

pub(super) fn trial(bytes: &[u8], label: &'static str, min: Option<u32>) -> Option<Trial> {
    let suite = identified(bytes, label, min)?;
    Some(observation(&suite))
}

pub(super) fn observation(suite: &TestSuite) -> Trial {
    Trial {
        suite_id: suite.id.clone(),
        collected: suite.collected,
        failed: suite.failed,
        skipped: suite.skipped,
        failure_id: suite.failure_id.clone(),
    }
}

fn identified(bytes: &[u8], label: &'static str, min: Option<u32>) -> Option<TestSuite> {
    let mut json = alchemi_adapters::openapi::unique_json(std::str::from_utf8(bytes).ok()?).ok()?;
    let failure_id = json
        .as_object_mut()?
        .remove("failureId")
        .map(serde_json::from_value::<String>)
        .transpose()
        .ok()?;
    let mut suite = serde_json::from_value::<Reply>(json)
        .ok()?
        .validate(label, min)?;
    if min.is_some_and(|n| suite.collected < n || suite.collected > 10000)
        || failure_id.is_some() != (suite.failed > 0)
        || failure_id
            .as_ref()
            .is_some_and(|id| !digest(id) || (id == &suite.id) != (suite.failed == suite.collected))
    {
        return None;
    }
    suite.failure_id = failure_id;
    Some(suite)
}

fn collection(
    bytes: &[u8],
    label: &'static str,
    min: Option<u32>,
    capture: bool,
) -> Option<TestSuite> {
    if capture {
        return identified(bytes, label, min);
    }
    let reply = serde_json::from_slice::<Reply>(bytes).ok()?;
    if min.is_some() && reply.collected > 10000 {
        return None;
    }
    reply.validate(label, min)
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
    let mut data = serde_json::json!({"files":files,"framework":framework});
    if runner.capture_failure_ids {
        data["replay"] = true.into();
    }
    let suite = runner
        .python_suite(&data.to_string())
        .ok()
        .and_then(|bytes| collection(&bytes, framework.label(), None, runner.capture_failure_ids));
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
    let mut data = serde_json::json!({"files":files});
    if runner.capture_failure_ids {
        data["replay"] = true.into();
    }
    let suite = runner.node_suite(&data.to_string()).ok().and_then(|bytes| {
        collection(
            &bytes,
            "node:test",
            Some(min_tests),
            runner.capture_failure_ids,
        )
    });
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

    #[test]
    fn replay_requires_a_digest_of_exactly_the_failed_set() {
        let suite = "1".repeat(64);
        let mut v = serde_json::json!({"id":suite,"collected":2,"failed":1,"skipped":0});
        let parse = |v: &serde_json::Value| trial(v.to_string().as_bytes(), "node:test", Some(1));
        assert!(parse(&v).is_none());
        for invalid in [
            serde_json::json!(suite),
            serde_json::json!("short"),
            serde_json::Value::Null,
        ] {
            v["failureId"] = invalid;
            assert!(parse(&v).is_none());
        }
        v["failureId"] = serde_json::json!("2".repeat(64));
        assert_eq!(parse(&v).unwrap().failed, 1);
        v["failed"] = serde_json::json!(2);
        assert!(parse(&v).is_none());
        v["failureId"] = serde_json::json!(suite);
        assert_eq!(parse(&v).unwrap().failed, 2);
        v["failed"] = serde_json::json!(0);
        assert!(parse(&v).is_none());
        v.as_object_mut().unwrap().remove("failureId");
        assert!(parse(&v).is_some());
        let duplicate = format!(r#"{{"collected":0,{}"#, &v.to_string()[1..]);
        assert!(trial(duplicate.as_bytes(), "node:test", Some(1)).is_none());
    }
}
