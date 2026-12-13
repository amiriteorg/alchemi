//! Evidence for a requirement-level repair. Raw diffs never enter the serialized report.
use crate::{
    audit::{Audit, Status},
    fingerprint,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_tests: Option<u32>,
    pub snapshot_id: String,
    pub verdict: &'static str,
    pub outcomes: BTreeMap<String, Status>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub scaling: BTreeMap<String, crate::scaling::Measurement>,
    pub checks: BTreeMap<&'static str, Status>,
    pub blockers: usize,
}

impl Run {
    pub fn from_audit(a: &Audit) -> Self {
        let mut outcomes = BTreeMap::new();
        let mut scaling = BTreeMap::new();
        for r in &a.requirements {
            if r.cases.is_empty() && r.journeys.is_empty() && r.api.is_empty() {
                outcomes.insert(r.id.clone(), Status::Unverified);
            }
            for (i, scenario) in r.api.iter().enumerate() {
                for (j, step) in scenario.steps.iter().enumerate() {
                    let key = crate::api::key(&r.id, i, j);
                    outcomes.insert(key, step.status);
                }
            }
            for (i, c) in r.cases.iter().enumerate() {
                let key = format!("{} case {}", r.id, i + 1);
                if let Some(data) = &c.scaling {
                    scaling.insert(key.clone(), data.clone());
                }
                if let Some(check) = &c.input_check {
                    outcomes.insert(format!("{key} inputs"), check.status);
                }
                outcomes.insert(key, c.status);
            }
            for (i, j) in r.journeys.iter().enumerate() {
                outcomes.insert(format!("{} journey {}", r.id, i + 1), j.status);
            }
        }
        Self {
            suite_id: a.suite_id(),
            skipped_tests: a.test_suite().map(|s| s.skipped),
            snapshot_id: a.snapshot_id.clone(),
            verdict: a.verdict,
            outcomes,
            scaling,
            checks: a.checks.iter().map(|c| (c.name, c.status)).collect(),
            blockers: a.summary.blockers,
        }
    }

    pub fn incomplete(&self) -> bool {
        self.skipped_tests.is_some_and(|s| s > 0)
            || self.outcomes.is_empty()
            || self
                .outcomes
                .values()
                .chain(self.checks.values())
                .any(|&s| s == Status::Unverified)
    }

    pub fn reproduced(&self) -> bool {
        self.verdict == "failed"
            && !self.incomplete()
            && self.outcomes.values().any(|&s| s == Status::Failed)
    }

    fn clears_scaling(&self, before: &Run) -> bool {
        before
            .scaling
            .iter()
            .all(|(key, m)| self.scaling.get(key).is_some_and(|a| a.clears(m)))
    }

    fn green(&self, before: &Run) -> bool {
        self.verdict == "passed"
            && self.clears_scaling(before)
            && self.blockers == 0
            && self.snapshot_id != before.snapshot_id
            && self.outcomes.keys().eq(before.outcomes.keys())
            && self.checks.keys().eq(before.checks.keys())
            && self.suite_id == before.suite_id
            && self
                .outcomes
                .values()
                .chain(self.checks.values())
                .all(|&s| s == Status::Passed)
    }
}

#[derive(Serialize)]
pub struct AddedIssue {
    pub rule: String,
    pub file: String,
    pub line: usize,
}

// Use a multiset so an additional copy of an existing finding is a regression.
fn additions(before: &Audit, after: &Audit) -> Vec<AddedIssue> {
    let mut counts = BTreeMap::new();
    for issue in &before.issues {
        *counts
            .entry((&issue.file, issue.line, &issue.rule, &issue.evidence))
            .or_insert(0usize) += 1;
    }
    let mut added = vec![];
    for issue in &after.issues {
        if let Some(n) = counts.get_mut(&(&issue.file, issue.line, &issue.rule, &issue.evidence))
            && *n > 0
        {
            *n -= 1;
        } else {
            added.push(AddedIssue {
                rule: issue.rule.clone(),
                file: issue.file.clone(),
                line: issue.line,
            });
        }
    }
    added
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    #[serde(skip)]
    baseline_id: String,
    #[serde(skip)]
    image: Option<String>,
    pub files: Vec<String>,
    pub diff_id: String,
    pub candidate: Run,
    pub confirmation: Option<Run>,
    pub regressions: Vec<String>,
    pub resolved: Vec<String>,
    pub new_issues: Vec<AddedIssue>,
    pub reason: &'static str,
}

impl Attempt {
    pub fn compare(before: &Audit, candidate: &Audit, diff: &str, files: Vec<String>) -> Self {
        let baseline = Run::from_audit(before);
        let run = Run::from_audit(candidate);
        let mut regressions = vec![];
        let mut resolved = vec![];
        for (key, old) in &baseline.outcomes {
            match (old, run.outcomes.get(key)) {
                (Status::Failed, Some(Status::Passed)) => resolved.push(key.clone()),
                (Status::Passed, Some(Status::Passed)) => {}
                (Status::Passed, _) => regressions.push(key.clone()),
                _ => {}
            }
        }
        for (name, old) in &baseline.checks {
            if *old == Status::Passed && run.checks.get(name) != Some(&Status::Passed) {
                regressions.push(if before.runtime == crate::audit::Runtime::Python {
                    "Python project tests".into()
                } else if *name == "node:test" {
                    "Node project tests".into()
                } else {
                    format!("npm run {name}")
                });
            }
        }
        if baseline.suite_id != run.suite_id {
            regressions.push(match before.runtime {
                crate::audit::Runtime::Python => "Python test collection changed".into(),
                crate::audit::Runtime::Node => "Node test collection changed".into(),
            });
        }
        let new_issues = additions(before, candidate);
        let reason = if run.incomplete() {
            "Candidate evidence is incomplete."
        } else if !regressions.is_empty() {
            "A previously passing check regressed."
        } else if !new_issues.is_empty() {
            "The change introduced findings."
        } else if run.verdict == "passed" && !run.clears_scaling(&baseline) {
            "The largest workload did not improve beyond measurement noise."
        } else if !run.green(&baseline) {
            "The change did not clear the audit."
        } else {
            "Awaiting independent confirmation."
        };
        Self {
            baseline_id: before.snapshot_id.clone(),
            image: candidate.image.clone(),
            files,
            diff_id: fingerprint([diff]),
            candidate: run,
            confirmation: None,
            regressions,
            resolved,
            new_issues,
            reason,
        }
    }

    pub fn can_confirm(&self, baseline: &Run) -> bool {
        baseline.reproduced()
            && baseline.snapshot_id == self.baseline_id
            && self.candidate.green(baseline)
            && !self.resolved.is_empty()
            && self.new_issues.is_empty()
            && self.regressions.is_empty()
            && !self.files.is_empty()
    }

    pub fn confirm(
        &mut self,
        before: &Audit,
        repeat: &Audit,
        diff: String,
    ) -> Option<VerifiedRepair> {
        let second = Run::from_audit(repeat);
        let baseline = Run::from_audit(before);
        let valid = self.can_confirm(&baseline)
            && second.green(&baseline)
            && second.snapshot_id == self.candidate.snapshot_id
            && additions(before, repeat).is_empty()
            && !diff.trim().is_empty()
            && fingerprint([diff.as_str()]) == self.diff_id
            && before.image.is_some()
            && before.image == self.image
            && before.image == repeat.image;
        self.confirmation = Some(second);
        self.reason = if valid {
            "Two independent candidate audits passed."
        } else {
            "The confirmation run did not reproduce a clean audit."
        };
        valid.then_some(VerifiedRepair(diff))
    }
}

/// A diff is available only through the confirmation gate.
pub struct VerifiedRepair(String);
impl VerifiedRepair {
    pub fn as_patch(&self) -> &str {
        &self.0
    }
}

/// A fresh audit with exactly one selected comment omitted. Only stable
/// comparisons count. A crash or budget failure cannot establish necessity.
#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    pub snapshot_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite_id: Option<String>,
    pub valid: bool,
    pub checks: BTreeMap<&'static str, Status>,
    pub failures: Vec<String>,
    pub mismatches: Vec<String>,
}

impl Control {
    pub fn collect(before: &Run, audit: &Audit) -> Self {
        let run = Run::from_audit(audit);
        let evidence = crate::challenge::Evidence::collect(audit);
        let valid = !run.incomplete()
            && run.suite_id == before.suite_id
            && run.checks.keys().eq(before.checks.keys())
            && audit.checks.iter().all(|check| {
                check.status == Status::Passed
                    || (check.is_test()
                        && before.checks.get(check.name) == Some(&Status::Failed)
                        && !evidence.mismatches.is_empty())
            })
            && run.outcomes.keys().eq(before.outcomes.keys())
            && run.verdict
                == if evidence.failures.is_empty() {
                    "passed"
                } else {
                    "failed"
                }
            && evidence.prerequisites;
        Self {
            snapshot_id: run.snapshot_id,
            suite_id: run.suite_id,
            valid,
            checks: run.checks,
            failures: evidence.failures,
            mismatches: evidence.mismatches,
        }
    }
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Contribution {
    Required,
    Unnecessary,
    Inconclusive,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Omission {
    pub comment_id: String,
    pub runs: [Control; 2],
    pub status: Contribution,
}

impl Omission {
    pub fn assess(comment_id: String, runs: [Control; 2], original: &[String]) -> Self {
        let [a, b] = &runs;
        let status = if a != b
            || !a.valid
            || a.failures != a.mismatches
            || !a.mismatches.iter().all(|key| original.contains(key))
        {
            Contribution::Inconclusive
        } else if a.mismatches.is_empty() {
            Contribution::Unnecessary
        } else {
            Contribution::Required
        };
        Self {
            comment_id,
            runs,
            status,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub image: String,
    pub submission_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<crate::audit::Suggestion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<crate::audit::Suggestion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub original_mismatches: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub omissions: Vec<Omission>,
    pub baseline: Run,
    pub mode: &'static str,
    pub attempts: Vec<Attempt>,
    pub verdict: &'static str,
    pub verified: bool,
    pub reason: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_repeated_original_mismatch_can_support_an_edit() {
        let control = |key: &str| Control {
            snapshot_id: "omission".into(),
            suite_id: None,
            checks: BTreeMap::new(),
            valid: true,
            failures: vec![key.into()],
            mismatches: vec![key.into()],
        };
        let assess = |a, b| Omission::assess("42".into(), [a, b], &["boundary".into()]).status;
        assert_eq!(
            assess(control("boundary"), control("boundary")),
            Contribution::Required
        );
        assert_eq!(
            assess(control("other"), control("other")),
            Contribution::Inconclusive
        );
        assert_eq!(
            assess(control("boundary"), control("other")),
            Contribution::Inconclusive
        );
        let mut missed = control("boundary");
        missed.mismatches.clear();
        let mut again = control("boundary");
        again.mismatches.clear();
        assert_eq!(assess(missed, again), Contribution::Inconclusive);
    }

    #[test]
    fn green_requires_identical_suite_and_fresh_input() {
        let make = |snapshot: &str| Run {
            suite_id: None,
            skipped_tests: None,
            snapshot_id: snapshot.into(),
            verdict: "passed",
            scaling: BTreeMap::new(),
            outcomes: BTreeMap::from([("A".into(), Status::Passed)]),
            checks: BTreeMap::from([("test", Status::Passed)]),
            blockers: 0,
        };
        let before = make("before");
        let mut after = make("after");
        assert!(!before.green(&before));
        assert!(after.green(&before));
        after.checks.clear();
        assert!(!after.green(&before));
        after = make("after");
        after.outcomes.clear();
        assert!(!after.green(&before));
        after.outcomes.insert("A".into(), Status::Unverified);
        assert!(after.incomplete());
        assert!(!after.green(&before));
    }

    #[test]
    fn confirmation_binds_the_diff_runtime_and_both_snapshots() {
        use crate::audit::{Claim, Observation, Runtime, Summary};
        fn audit(snapshot: &str, status: Status) -> Audit {
            let passed = status == Status::Passed;
            Audit {
                version: 1,
                project: "app".into(),
                snapshot_id: snapshot.into(),
                runtime: Runtime::Node,
                image: Some("runtime".into()),
                review_inputs: None,
                snyk_inputs: None,
                external_analyzers: vec![],
                checklist: None,
                examples: None,
                openapi: None,
                contract: "external",
                verdict: if passed { "passed" } else { "failed" },
                summary: Summary {
                    source_files: 1,
                    browser_assets: None,
                    test_files: 0,
                    passed: passed.into(),
                    failed: (!passed).into(),
                    unverified: 0,
                    blockers: 0,
                },
                requirements: vec![Claim {
                    id: "A".into(),
                    title: "Double".into(),
                    status,
                    table: None,
                    invariants: vec![],
                    journeys: vec![],
                    api: vec![],
                    cases: vec![Observation {
                        error_check: None,
                        module: "a.js".into(),
                        export: "double".into(),
                        status,
                        evidence: String::new(),
                        samples: 1,
                        median_ms: None,
                        max_median_ms: None,
                        scaling: None,
                        input_check: None,
                        output_mismatch: !passed,
                    }],
                }],
                checks: vec![],
                issues: vec![],
                impact: None,
                modules: vec![],
            }
        }
        let base = audit("original", Status::Failed);
        let candidate = audit("changed", Status::Passed);
        let trial = || Attempt::compare(&base, &candidate, "diff", vec!["a.js".into()]);
        assert!(trial().confirm(&base, &candidate, "diff".into()).is_some());
        assert!(trial().confirm(&base, &candidate, "other".into()).is_none());
        assert!(
            trial()
                .confirm(&audit("stale", Status::Failed), &candidate, "diff".into())
                .is_none()
        );
        for repeat in [
            audit("other", Status::Passed),
            audit("changed", Status::Failed),
            audit("changed", Status::Unverified),
        ] {
            assert!(trial().confirm(&base, &repeat, "diff".into()).is_none());
        }
        let mut other = audit("changed", Status::Passed);
        other.image = Some("other".into());
        assert!(trial().confirm(&base, &other, "diff".into()).is_none());
        assert!(
            Attempt::compare(&base, &other, "diff", vec!["a.js".into()])
                .confirm(&base, &candidate, "diff".into())
                .is_none()
        );
    }
}
