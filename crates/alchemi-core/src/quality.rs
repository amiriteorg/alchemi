//! Policy over fresh, independent nightly reports. No report ingestion or execution.
use crate::{
    audit::{Issue, Priority, Status},
    review::{Comparison, Report},
};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Gate {
    Passed,
    Review,
    Failed,
    Unverified,
}

impl From<Status> for Gate {
    fn from(value: Status) -> Self {
        match value {
            Status::Passed => Self::Passed,
            Status::Failed => Self::Failed,
            Status::Unverified => Self::Unverified,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretSite {
    pub file: String,
    pub line: usize,
    pub end_line: usize,
    pub rule: String,
}

#[derive(Serialize, Debug, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum SecretGap {
    Snapshot,
    Scanner,
    Report,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretScan {
    pub image: String,
    pub status: Gate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_files: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<SecretSite>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<SecretGap>,
}

impl SecretScan {
    pub fn new(image: String, result: Result<(usize, Vec<SecretSite>), SecretGap>) -> Self {
        match result {
            Ok((count, sites)) if count > 0 => Self {
                image,
                status: if sites.is_empty() {
                    Gate::Passed
                } else {
                    Gate::Review
                },
                submitted_files: Some(count),
                findings: Some(sites),
                gap: None,
            },
            other => Self {
                image,
                status: Gate::Unverified,
                submitted_files: None,
                findings: None,
                gap: Some(other.err().unwrap_or(SecretGap::Snapshot)),
            },
        }
    }

    pub fn action(&self) -> Option<&'static str> {
        match self.gap {
            Some(SecretGap::Snapshot) => {
                Some("Check the committed tree for unsupported entries and analyzer size limits.")
            }
            Some(SecretGap::Scanner) => {
                Some("Check the local Docker socket and pinned Gitleaks image, then rerun.")
            }
            Some(SecretGap::Report) => {
                Some("Check the pinned scanner's output format and reported locations.")
            }
            None if self.status == Gate::Review => Some(
                "Review matches privately. Revoke and replace any real credentials and remove them from source.",
            ),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub version: u8,
    pub profile: &'static str,
    pub head_commit: String,
    pub web_implementation_files: usize,
    pub security_findings: usize,
    pub web_security: Gate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_scan: Option<SecretScan>,
    pub source_review: Gate,
    pub requirements: Gate,
    pub project_tests: Gate,
    pub exit_code: u8,
    pub actions: Vec<&'static str>,
    pub inventory: Report,
    pub verification: Option<Report>,
}

pub fn security(issue: &Issue) -> bool {
    issue.rule.starts_with("alchemi.security.")
}

fn findings<'a>(items: impl Iterator<Item = &'a Issue>) -> Gate {
    let mut result = Gate::Passed;
    for item in items {
        if item.priority == Priority::Blocker {
            return Gate::Failed;
        }
        result = Gate::Review;
    }
    result
}

fn runtime(pair: &Comparison) -> (Gate, Gate) {
    let a = &pair.baseline;
    let b = &pair.current;
    let requirements = if a.outcomes == b.outcomes {
        Status::combine(b.outcomes.values().copied()).into()
    } else {
        Gate::Unverified
    };
    let tests = if a.suite_id.is_some()
        && a.suite_id == b.suite_id
        && a.skipped_tests == Some(0)
        && b.skipped_tests == Some(0)
        && ["test", "node:test"]
            .iter()
            .all(|k| a.checks.get(k) == b.checks.get(k))
    {
        Status::combine(
            ["test", "node:test"]
                .into_iter()
                .filter_map(|k| b.checks.get(k).copied()),
        )
        .into()
    } else {
        Gate::Unverified
    };
    (requirements, tests)
}

impl Quality {
    pub fn assess(
        head: String,
        web_implementation_files: usize,
        product: bool,
        inventory: Report,
        verification: Option<Report>,
    ) -> Result<Self, &'static str> {
        Self::assess_with_secrets(
            head,
            web_implementation_files,
            product,
            inventory,
            verification,
            None,
        )
    }

    pub fn assess_with_secrets(
        head: String,
        web_implementation_files: usize,
        product: bool,
        inventory: Report,
        verification: Option<Report>,
        secret_scan: Option<SecretScan>,
    ) -> Result<Self, &'static str> {
        for report in std::iter::once(&inventory).chain(&verification) {
            if report.base_commit != head
                || report.head_commit.as_ref() != Some(&head)
                || report.target_commit.is_some()
                || report.baseline_id != report.snapshot_id
            {
                return Err("quality requires two observations of the selected commit");
            }
        }
        if inventory.comparison.is_some() || (!product && verification.is_some()) {
            return Err("unexpected quality evidence");
        }
        if let Some(report) = &verification {
            let pair = report
                .comparison
                .as_ref()
                .ok_or("runtime comparison missing")?;
            if pair.baseline.snapshot_id != report.baseline_id
                || pair.current.snapshot_id != report.snapshot_id
            {
                return Err("runtime snapshot mismatch");
            }
        }
        let mut actions = Vec::new();
        let incomplete = !inventory.unparsed.is_empty();
        let web_security = if web_implementation_files == 0 || incomplete {
            Gate::Unverified
        } else {
            findings(inventory.findings.iter().filter(|i| security(i)))
        };
        let source_review = if incomplete {
            Gate::Unverified
        } else {
            findings(inventory.findings.iter().filter(|i| !security(i)))
        };
        let (requirements, project_tests) = verification
            .as_ref()
            .and_then(|r| r.comparison.as_ref())
            .map(runtime)
            .unwrap_or((Gate::Unverified, Gate::Unverified));
        if incomplete {
            actions.push("Resolve the unparsed files and rerun the inventory.");
        }
        if web_implementation_files == 0 {
            actions.push("No web implementation was selected. Obtain a security review for the actual stack.");
        }
        let security_findings = inventory
            .findings
            .iter()
            .filter(|item| security(item))
            .count();
        if security_findings > 0 {
            actions.push(
                "Review the flagged security sites, correct unsafe uses and add regression tests.",
            );
        }
        if inventory
            .findings
            .iter()
            .any(|i| !security(i) && i.rule != "syntax.parse")
        {
            actions.push("Work through the source findings, starting with blockers.");
        }
        let mut required = vec![web_security, source_review];
        if let Some(scan) = &secret_scan {
            required.push(scan.status);
            actions.extend(scan.action());
        }
        if product {
            required.extend([requirements, project_tests]);
            if let Some(report) = &verification {
                let gate = match report.verdict {
                    "no-new-findings" => Gate::Passed,
                    "blocked" => Gate::Failed,
                    "review" => Gate::Review,
                    _ => Gate::Unverified,
                };
                required.push(gate);
                if requirements == Gate::Failed {
                    actions.push("Reproduce each failed requirement and add a test that fails before the repair.");
                } else if requirements == Gate::Unverified {
                    actions.push("Check the independent examples and both sandbox observations.");
                }
                if project_tests == Gate::Unverified {
                    actions.push("Require matching test collection with no skips using nodeTests or pythonTests.");
                } else if project_tests == Gate::Failed {
                    actions.push("Reproduce the failing project suite with the same runner image.");
                }
                if gate != Gate::Passed {
                    actions.push("Inspect the runtime review, including budgets and build checks.");
                }
            } else {
                actions.push("Supply an external --spec, --sandbox-image and --docker-socket for product checks.");
            }
        } else {
            actions.push(
                "Use --profile product with an independent contract to check behavior and tests.",
            );
        }
        let exit_code = if required.contains(&Gate::Unverified) {
            2
        } else {
            u8::from(required.iter().any(|g| *g != Gate::Passed))
        };
        Ok(Self {
            version: 1,
            profile: if product { "product" } else { "static" },
            head_commit: head,
            web_implementation_files,
            web_security,
            security_findings,
            secret_scan,
            source_review,
            requirements,
            project_tests,
            exit_code,
            actions,
            inventory,
            verification,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair::Run;

    #[test]
    fn only_a_nonempty_submitted_tree_can_pass_the_secret_check() {
        let scan = |result| SecretScan::new("image".into(), result);
        assert_eq!(scan(Ok((0, vec![]))).status, Gate::Unverified);
        assert_eq!(scan(Ok((1, vec![]))).status, Gate::Passed);
        for gap in [SecretGap::Snapshot, SecretGap::Scanner, SecretGap::Report] {
            let missing = scan(Err(gap));
            assert_eq!(missing.status, Gate::Unverified);
            assert!(missing.findings.is_none() && missing.action().is_some());
        }
    }

    fn sample() -> Run {
        Run {
            suite_id: Some("suite".into()),
            skipped_tests: Some(0),
            snapshot_id: "snapshot".into(),
            verdict: "passed",
            outcomes: [("case".into(), Status::Passed)].into(),
            scaling: Default::default(),
            checks: [("node:test", Status::Passed)].into(),
            blockers: 0,
        }
    }

    #[test]
    fn missing_skipped_or_changed_collections_do_not_cancel_requirement_evidence() {
        for field in ["missing", "skipped", "changed", "disagreement"] {
            let mut second = sample();
            match field {
                "missing" => second.suite_id = None,
                "skipped" => second.skipped_tests = Some(1),
                "changed" => second.suite_id = Some("other".into()),
                _ => {
                    second.checks.insert("node:test", Status::Failed);
                }
            }
            let pair = Comparison::new("image".into(), sample(), second);
            assert_eq!(runtime(&pair), (Gate::Passed, Gate::Unverified));
        }
    }

    #[test]
    fn conflicting_examples_leave_passing_project_tests_visible() {
        let mut second = sample();
        second.outcomes.insert("case".into(), Status::Failed);
        let pair = Comparison::new("image".into(), sample(), second);
        assert_eq!(runtime(&pair), (Gate::Unverified, Gate::Passed));
    }
}
