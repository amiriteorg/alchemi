//! One pass or fail decision per commit, for work that is built in parts.
//! Every text here comes from a rule or a path. No value from the source.
use crate::{
    audit::{Priority, Status},
    review::Excluded,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VERSION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Passed,
    Failed,
    /// Nobody can tell. Never treat this as a pass or as a defect.
    Broken,
}

/// Where a finding was at one commit.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct Place {
    pub commit: String,
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    /// The finding is gone or unchanged, but the check that would show it was
    /// loosened after the gate first reported it.
    Refused,
}

/// A check that changed while somebody repaired a finding.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
pub struct Tampered {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub what: String,
}

impl std::fmt::Display for Tampered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.file)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, " {}", self.what)
    }
}

/// One finding for its owner, with all they need to reproduce and repair it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    /// Stable for the life of the finding. Later decisions keep it.
    pub id: String,
    /// The rule and the shape of the code, without its line or any value.
    /// Equal code in one place has an equal site.
    pub site: String,
    pub rule: String,
    /// Changes with the rule, the scanner or the project's committed rules.
    pub rule_digest: String,
    /// Who has to act.
    pub owner: String,
    pub state: State,
    pub priority: Priority,
    pub file: String,
    pub line: usize,
    pub title: String,
    pub evidence: String,
    pub action: String,
    /// Where the gate first reported it. A repair is measured from here.
    pub seen: Place,
    /// Where its owner introduced it, if that is another commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Place>,
    /// Suggested files for the repair: this one and its nearest tests.
    pub scope: Vec<String>,
    /// Files that depend on this one, at most 20.
    pub affected: Vec<String>,
    /// What an import of another part's file may not use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<Private>,
    /// Fails now and has to pass after the repair.
    pub check: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tampered: Vec<Tampered>,
}

/// Code that only one part uses.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Private {
    pub file: String,
    /// These names, or the whole file if there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Before {
    #[serde(flatten)]
    pub place: Place,
    pub result: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct After {
    pub commit: String,
    pub result: &'static str,
}

/// The same check failed at one commit and passed at another.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Closed {
    pub id: String,
    pub rule: String,
    pub rule_digest: String,
    pub owner: String,
    pub before: Before,
    pub after: After,
}

/// A finding that an earlier step already answered for.
#[derive(Clone, Debug, Serialize)]
pub struct Known {
    pub id: String,
    pub rule: String,
    pub owner: String,
    pub file: String,
    pub line: usize,
    pub change: &'static str,
}

/// An earlier finding that this run can't follow. Nobody repaired it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stale {
    pub id: String,
    pub rule: String,
    pub rule_digest: String,
    pub owner: String,
    pub why: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Coverage {
    pub changed: usize,
    pub reviewed: usize,
    /// Changed files that no rule reads, at most 100.
    pub skipped: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub version: u8,
    pub decision: Verdict,
    pub reason: String,
    pub base_commit: String,
    pub head_commit: String,
    /// Digest of the analyzer sources this binary was built from.
    pub scanner: String,
    /// Digest of the rules committed at the base.
    pub policy: String,
    /// Digest of what the parts agreed on, if the operator gave a plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    pub owner: String,
    /// Static rules never show how the code behaves.
    pub behavior: Status,
    /// Findings to repair per owner, including those with none.
    pub owners: BTreeMap<String, usize>,
    /// What is left to parts of the plan that this run does not list.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub waiting: BTreeMap<String, usize>,
    pub tasks: Vec<Task>,
    pub closed: Vec<Closed>,
    pub changed: Vec<Known>,
    pub accepted: Vec<Task>,
    pub advisories: Vec<Task>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stale: Vec<Stale>,
    /// Tests that changed while somebody repaired code elsewhere. For a reviewer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weakened: Vec<Tampered>,
    /// Findings the base already has.
    pub existing: usize,
    pub coverage: Coverage,
    /// Changed files that parse neither before nor after the change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<Excluded>,
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Decision {
    /// Set the verdict from the evidence and return the exit code.
    pub fn decide(&mut self) -> u8 {
        for task in &self.tasks {
            *self.owners.entry(task.owner.clone()).or_default() += 1;
        }
        let refused: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| t.state == State::Refused)
            .collect();
        let open = self.tasks.len() - refused.len();
        let mut reason = Vec::new();
        if open > 0 {
            reason.push(count(open, "new finding", "new findings"));
        }
        if !refused.is_empty() {
            let mut names: Vec<_> = refused.iter().flat_map(|t| &t.tampered).collect();
            names.sort();
            names.dedup();
            let more = names.len().saturating_sub(3);
            names.truncate(3);
            let mut names: Vec<_> = names.iter().map(ToString::to_string).collect();
            if more > 0 {
                names.push(format!("and {more} more"));
            }
            reason.push(format!(
                "{} refused: {}",
                count(refused.len(), "repair", "repairs"),
                names.join(", ")
            ));
        }
        self.decision = if !self.tasks.is_empty() {
            Verdict::Failed
        } else if !self.unchecked.is_empty() {
            reason.push(format!(
                "cannot parse {} before or after the change",
                self.unchecked[0]
            ));
            Verdict::Broken
        } else {
            reason.push("no new findings".into());
            Verdict::Passed
        };
        if !self.closed.is_empty() {
            reason.push(format!("{} closed", self.closed.len()));
        }
        let waiting: usize = self.waiting.values().sum();
        if waiting > 0 {
            reason.push(format!("{waiting} left to other parts"));
        }
        let skipped = self.coverage.changed - self.coverage.reviewed;
        if skipped > 0 {
            reason.push(format!(
                "{} not reviewed",
                count(skipped, "changed file", "changed files")
            ));
        }
        self.reason = reason.join(", ");
        match self.decision {
            Verdict::Passed => 0,
            Verdict::Failed => 1,
            Verdict::Broken => 2,
        }
    }
}

/// What a later decision takes from an earlier one: which findings to follow.
/// Whether they are still there is always read from Git again.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prior {
    pub version: u8,
    pub base_commit: String,
    pub head_commit: String,
    pub plan: Option<String>,
    pub tasks: Vec<Earlier>,
    pub accepted: Vec<Earlier>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Earlier {
    pub id: String,
    pub site: String,
    pub rule: String,
    pub rule_digest: String,
    pub owner: String,
    pub state: State,
    pub file: String,
    pub line: usize,
    pub seen: Place,
    pub origin: Option<Place>,
    pub private: Option<Private>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(commit: &str) -> Place {
        Place {
            commit: commit.into(),
            file: "a.test.ts".into(),
            line: 2,
        }
    }

    fn task(owner: &str, state: State, tampered: Vec<Tampered>) -> Task {
        Task {
            id: "1".repeat(64),
            site: "2".repeat(64),
            rule: "quality.empty-catch".into(),
            rule_digest: "3".repeat(64),
            owner: owner.into(),
            state,
            priority: Priority::Review,
            file: "a.test.ts".into(),
            line: 2,
            title: String::new(),
            evidence: String::new(),
            action: String::new(),
            seen: place("c1"),
            origin: None,
            scope: vec![],
            affected: vec![],
            private: None,
            check: vec![],
            tampered,
        }
    }

    fn decision() -> Decision {
        Decision {
            version: VERSION,
            decision: Verdict::Broken,
            reason: String::new(),
            base_commit: "b".into(),
            head_commit: "h".into(),
            scanner: String::new(),
            policy: String::new(),
            plan: None,
            owner: "api".into(),
            behavior: Status::Unverified,
            owners: BTreeMap::from([("api".into(), 0), ("web".into(), 0)]),
            waiting: BTreeMap::new(),
            tasks: vec![],
            closed: vec![],
            changed: vec![],
            accepted: vec![],
            advisories: vec![],
            stale: vec![],
            weakened: vec![],
            existing: 0,
            coverage: Coverage::default(),
            unchecked: vec![],
            excluded: vec![],
        }
    }

    #[test]
    fn a_task_fails_the_gate_and_counts_for_its_owner() {
        let mut d = decision();
        assert_eq!(d.decide(), 0);
        assert_eq!(d.reason, "no new findings");
        d.tasks = vec![task("api", State::Open, vec![])];
        // A finding is certain even if another file could not be read.
        d.unchecked = vec!["odd.ts".into()];
        assert_eq!((d.decide(), d.decision), (1, Verdict::Failed));
        assert_eq!(d.owners["api"], 1);
        assert_eq!(d.owners["web"], 0);
        d.waiting = BTreeMap::from([("web".into(), 2), ("docs".into(), 1)]);
        d.decide();
        assert_eq!(d.reason, "1 new finding, 3 left to other parts");
        d.waiting.clear();
        d.tasks.clear();
        assert_eq!((d.decide(), d.decision), (2, Verdict::Broken));
        assert!(d.reason.contains("odd.ts"));
    }

    #[test]
    fn a_refusal_names_the_check_and_coverage_is_part_of_the_reason() {
        let mut d = decision();
        let lost = |line| Tampered {
            file: "a.test.ts".into(),
            line: Some(line),
            what: "lost a test".into(),
        };
        d.tasks = vec![
            task("api", State::Refused, vec![lost(4)]),
            task(
                "api",
                State::Refused,
                vec![lost(4), lost(9), lost(12), lost(20)],
            ),
        ];
        d.coverage.changed = 3;
        d.coverage.reviewed = 2;
        d.decide();
        assert_eq!(
            d.reason,
            "2 repairs refused: a.test.ts:4 lost a test, a.test.ts:9 lost a test, a.test.ts:12 lost a test, and 1 more, 1 changed file not reviewed"
        );
    }

    #[test]
    fn a_later_decision_can_read_an_earlier_one() {
        let mut d = decision();
        d.tasks = vec![task("api", State::Open, vec![])];
        d.accepted = vec![task("web", State::Open, vec![])];
        d.decide();
        let prior: Prior = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(prior.version, VERSION);
        assert_eq!(prior.tasks[0].seen, place("c1"));
        assert_eq!(prior.accepted[0].owner, "web");
        assert!(serde_json::from_str::<Prior>("{}").is_err());
    }
}
