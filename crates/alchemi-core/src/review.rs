//! Evidence for a local Git comparison. Static review never attests behavior.
use crate::{
    audit::{Impact, Issue, Priority, Status},
    repair::Run,
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub image: String,
    pub baseline: Run,
    pub current: Run,
    pub regressions: Vec<String>,
    pub fixed: Vec<String>,
    pub removed_checks: Vec<String>,
    pub suite_changed: bool,
}

impl Comparison {
    pub fn new(image: String, baseline: Run, current: Run) -> Self {
        let mut regressions = vec![];
        let mut fixed = vec![];
        let mut removed_checks = vec![];
        let mut inspect = |key: String, old: Status, new: Option<&Status>| match (old, new) {
            (_, None) => removed_checks.push(key),
            (Status::Passed, Some(Status::Failed)) => regressions.push(key),
            (Status::Failed, Some(Status::Passed)) => fixed.push(key),
            _ => {}
        };
        for (key, old) in &baseline.outcomes {
            inspect(key.clone(), *old, current.outcomes.get(key));
        }
        for (key, old) in &baseline.checks {
            inspect(format!("project {key}"), *old, current.checks.get(key));
        }
        let suite_changed = baseline.suite_id != current.suite_id;
        Self {
            image,
            baseline,
            current,
            regressions,
            fixed,
            removed_checks,
            suite_changed,
        }
    }

    pub fn behavior(&self) -> Status {
        if self.baseline.incomplete()
            || self.current.incomplete()
            || !self.removed_checks.is_empty()
        {
            return Status::Unverified;
        }
        Status::combine(
            self.current
                .outcomes
                .values()
                .chain(self.current.checks.values())
                .copied(),
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub base_commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commit: Option<String>,
    pub baseline_id: String,
    pub snapshot_id: String,
    pub verdict: &'static str,
    pub behavior: Status,
    pub impact: Impact,
    pub findings: Vec<Issue>,
    pub unparsed: Vec<String>,
    pub existing: usize,
    pub resolved: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
}

impl Report {
    pub fn decide(&mut self) -> u8 {
        let blocked = self
            .findings
            .iter()
            .any(|i| i.priority == Priority::Blocker);
        let mut attention = !self.findings.is_empty();
        if let Some(pair) = &self.comparison {
            self.behavior = pair.behavior();
            if self.behavior == Status::Unverified {
                self.verdict = "incomplete";
                return 2;
            }
            attention |= pair.suite_changed;
        }
        if !self.unparsed.is_empty() {
            self.verdict = "incomplete";
            return 2;
        }
        self.verdict = if blocked || self.behavior == Status::Failed {
            "blocked"
        } else if attention {
            "review"
        } else {
            "no-new-findings"
        };
        u8::from(self.verdict != "no-new-findings")
    }
}
