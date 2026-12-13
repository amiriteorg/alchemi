//! Mutation evidence. Only reproducible test outcomes count toward the sample.
use crate::audit::{Audit, Status};
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite_id: Option<String>,
    pub test: Status,
    pub prerequisites: bool,
    pub complete: bool,
    pub failures: Vec<String>,
    pub mismatches: Vec<String>,
}

impl Evidence {
    pub fn collect(audit: &Audit) -> Self {
        let test = crate::audit::Check::agreed_test(&audit.checks)
            .map_or(Status::Unverified, |c| c.status);
        let prerequisites = audit
            .checks
            .iter()
            .all(|c| c.is_test() || c.status == Status::Passed)
            && !audit
                .issues
                .iter()
                .any(|issue| issue.rule == "syntax.parse");
        let mut result = Self {
            suite_id: audit.suite_id(),
            test,
            prerequisites,
            complete: test != Status::Unverified
                && audit
                    .test_suite()
                    .is_none_or(|s| s.skipped == 0 && s.collected >= s.min_tests.unwrap_or(1)),
            failures: vec![],
            mismatches: vec![],
        };
        if audit.contract == "draft" {
            return result;
        }
        for r in &audit.requirements {
            if r.cases.is_empty() && r.journeys.is_empty() && r.api.is_empty() {
                result.complete = false;
            }
            for (i, scenario) in r.api.iter().enumerate() {
                for (j, step) in scenario.steps.iter().enumerate() {
                    let key = crate::api::key(&r.id, i, j);
                    result.record(key, step.status, step.witnessed());
                }
            }
            for (index, c) in r.cases.iter().enumerate() {
                let id = format!("{} case {}", r.id, index + 1);
                if c.mutated() {
                    result.record(format!("{id} inputs"), c.status, true);
                } else {
                    result.record(id, c.status, c.output_mismatch);
                }
            }
            for (index, j) in r.journeys.iter().enumerate() {
                result.record(
                    format!("{} journey {}", r.id, index + 1),
                    j.status,
                    !j.mismatches.is_empty(),
                );
            }
        }
        result
    }

    fn record(&mut self, id: String, status: Status, mismatch: bool) {
        if status == Status::Unverified {
            self.complete = false;
        }
        if status == Status::Failed {
            if mismatch {
                self.mismatches.push(id.clone());
            }
            self.failures.push(id);
        }
    }

    pub fn ready(&self) -> bool {
        self.test == Status::Passed
            && self.prerequisites
            && self.complete
            && self.failures.is_empty()
    }
}

#[derive(Serialize, PartialEq, Debug, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Detected,
    Survived,
    Inconclusive,
}

pub fn classify(runs: &[Evidence]) -> (Outcome, Vec<String>) {
    let [a, b] = runs else {
        return (Outcome::Inconclusive, vec![]);
    };
    if a != b || !a.prerequisites || !a.complete {
        return (Outcome::Inconclusive, vec![]);
    }
    match a.test {
        Status::Failed => (Outcome::Detected, vec![]),
        Status::Passed => (Outcome::Survived, a.mismatches.clone()),
        Status::Unverified => (Outcome::Inconclusive, vec![]),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trial {
    pub id: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub kind: &'static str,
    pub guidance: &'static str,
    pub related_tests: Vec<String>,
    pub snapshot_id: String,
    pub runs: Vec<Evidence>,
    pub result: Outcome,
    pub witnesses: Vec<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub available: usize,
    pub detected: usize,
    pub survived: usize,
    pub confirmed_gaps: usize,
    pub inconclusive: usize,
}

/// One normalized SARIF location or current GitHub comment. Trial indexes
/// can be shared when several reviewers flag the same operator.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTarget {
    pub priority: crate::audit::Priority,
    pub file: String,
    pub line: usize,
    pub end_line: usize,
    pub rule: String,
    pub evidence: String,
    pub available: Option<usize>,
    pub trials: Vec<usize>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Review {
    #[serde(rename = "sarifIntegrity", skip_serializing_if = "Option::is_none")]
    pub sarif_integrity: Option<crate::audit::SarifIntegrity>,
    pub id: String,
    pub targets: Vec<ReviewTarget>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    pub version: u8,
    pub snapshot_id: String,
    pub image: String,
    pub contract: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_tests: Option<crate::audit::PythonTests>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_tests: Option<crate::audit::NodeTests>,
    pub baseline: Vec<Evidence>,
    pub summary: Summary,
    pub trials: Vec<Trial>,
    pub verdict: &'static str,
    pub reason: &'static str,
}

impl Report {
    pub fn ready(&self) -> bool {
        self.baseline.len() == 2
            && self.baseline.iter().all(Evidence::ready)
            && self.baseline[0].suite_id == self.baseline[1].suite_id
            && (self.python_tests.is_some() || self.node_tests.is_some())
                == self.baseline[0].suite_id.is_some()
    }

    pub fn finish(&mut self) {
        let mut summary = Summary {
            available: self.summary.available,
            ..Summary::default()
        };
        for trial in &self.trials {
            match trial.result {
                Outcome::Detected => summary.detected += 1,
                Outcome::Survived => {
                    summary.survived += 1;
                    if !trial.witnesses.is_empty() {
                        summary.confirmed_gaps += 1;
                    }
                }
                Outcome::Inconclusive => summary.inconclusive += 1,
            }
        }
        self.summary = summary;
        if let Some(review) = &mut self.review {
            for target in &mut review.targets {
                target.trials = self
                    .trials
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| {
                        (t.file == target.file && (target.line..=target.end_line).contains(&t.line))
                            .then_some(i)
                    })
                    .collect();
            }
        }
        (self.verdict, self.reason) = if !self.ready() {
            (
                "incomplete",
                "Require two passing baselines. Check test discovery, suite identity, syntax, project checks and acceptance examples.",
            )
        } else if self
            .review
            .as_ref()
            .is_some_and(|r| r.targets.is_empty() || r.targets.iter().any(|t| t.trials.is_empty()))
        {
            (
                "incomplete",
                "Some review locations were not sampled. Check eligible operators and the sample limit.",
            )
        } else if self.trials.is_empty() {
            (
                "incomplete",
                "No eligible operators in the selected implementation files.",
            )
        } else if self.summary.inconclusive != 0 {
            (
                "incomplete",
                "Some trials lacked repeatable evidence. Resolve incomplete checks before scoring.",
            )
        } else if self.summary.survived != 0 {
            (
                "gaps",
                "Some changes passed the project tests twice. Review survivors for equivalent behavior.",
            )
        } else {
            (
                "detected",
                "The test command failed twice for every sampled change.",
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(test: Status) -> Evidence {
        Evidence {
            suite_id: None,
            test,
            prerequisites: true,
            complete: true,
            failures: vec![],
            mismatches: vec![],
        }
    }
    #[test]
    fn excludes_flaky_missing_and_build_failures() {
        use Status::*;
        assert_eq!(
            classify(&[run(Passed), run(Failed)]).0,
            Outcome::Inconclusive
        );
        assert_eq!(classify(&[run(Failed)]).0, Outcome::Inconclusive);
        assert_eq!(
            classify(&[run(Unverified), run(Unverified)]).0,
            Outcome::Inconclusive
        );
        let blocked = || Evidence {
            prerequisites: false,
            ..run(Failed)
        };
        assert_eq!(classify(&[blocked(), blocked()]).0, Outcome::Inconclusive);
        assert_eq!(classify(&[run(Failed), run(Failed)]).0, Outcome::Detected);
        assert_eq!(
            classify(&[run(Passed), run(Passed)]),
            (Outcome::Survived, vec![])
        );
    }
}
