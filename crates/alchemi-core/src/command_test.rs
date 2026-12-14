//! Evaluate exact command behavior without serializing outputs or their hashes.
use crate::{audit::Status, strengthen::digest};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Observation {
    exit_code: u8,
    stdout: String,
    stderr: String,
}

impl Observation {
    fn valid(&self) -> bool {
        [&self.stdout, &self.stderr].iter().all(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
    }
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Plan,
    Incomplete,
    Inconsistent,
    Match,
    Mismatch,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseResult {
    pub id: String,
    pub behavior: Status,
    pub reason: Reason,
    pub completed: usize,
    pub mismatches: Vec<&'static str>,
}

impl CaseResult {
    pub fn plan(id: String) -> Self {
        Self {
            id,
            behavior: Status::Unverified,
            reason: Reason::Plan,
            completed: 0,
            mismatches: vec![],
        }
    }

    pub fn evaluate(
        id: String,
        pair: [Option<Observation>; 2],
        exit: u8,
        stdout: &str,
        stderr: &str,
    ) -> Self {
        let mut result = Self::plan(id);
        result.completed = pair.iter().flatten().filter(|o| o.valid()).count();
        result.reason = match pair {
            [Some(a), Some(b)] if result.completed == 2 => {
                if a != b {
                    Reason::Inconsistent
                } else {
                    if a.exit_code != exit {
                        result.mismatches.push("exitCode");
                    }
                    if a.stdout != digest(stdout) {
                        result.mismatches.push("stdout");
                    }
                    if a.stderr != digest(stderr) {
                        result.mismatches.push("stderr");
                    }
                    if result.mismatches.is_empty() {
                        result.behavior = Status::Passed;
                        Reason::Match
                    } else {
                        result.behavior = Status::Failed;
                        Reason::Mismatch
                    }
                }
            }
            _ => Reason::Incomplete,
        };
        result
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub head_commit: String,
    pub snapshot_id: String,
    pub image: String,
    pub inputs: Vec<String>,
    pub cases: Vec<CaseResult>,
    pub behavior: Status,
}

pub fn verdict(cases: &[CaseResult]) -> Status {
    if cases.is_empty() || cases.iter().any(|c| c.behavior == Status::Unverified) {
        Status::Unverified
    } else {
        Status::combine(cases.iter().map(|c| c.behavior))
    }
}

/// Only the examples in this comparison are in scope. No patch is issued.
#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Plan,
    Incomplete,
    BaselinePassed,
    Regressed,
    StillFailing,
    Resolved,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub version: u8,
    pub snapshot_id: String,
    pub changed_files: usize,
    pub original: Report,
    pub candidate: Report,
    pub resolved: Vec<String>,
    pub regressed: Vec<String>,
    pub still_failing: Vec<String>,
    pub unverified: Vec<String>,
    pub outcome: Outcome,
    pub verified_patch: bool,
}

impl Comparison {
    pub fn pin(original: &Report, candidate: &Report) -> String {
        crate::fingerprint([
            "node-command-comparison/v1",
            &original.snapshot_id,
            &candidate.snapshot_id,
        ])
    }

    pub fn new(original: Report, candidate: Report, changed_files: usize) -> Self {
        let mut result = Self {
            version: 1,
            snapshot_id: Self::pin(&original, &candidate),
            changed_files,
            original,
            candidate,
            resolved: vec![],
            regressed: vec![],
            still_failing: vec![],
            unverified: vec![],
            outcome: Outcome::Incomplete,
            verified_patch: false,
        };
        let before = &result.original.cases;
        let after = &result.candidate.cases;
        if before.is_empty()
            || before.len() != after.len()
            || before.iter().zip(after).any(|(a, b)| a.id != b.id)
            || result.original.head_commit == result.candidate.head_commit
            || changed_files == 0
            || result.original.image != result.candidate.image
            || result.original.inputs != result.candidate.inputs
        {
            return result;
        }
        use Status::{Failed, Passed, Unverified};
        for (a, b) in before.iter().zip(after) {
            match (a.behavior, b.behavior) {
                (Failed, Passed) => result.resolved.push(a.id.clone()),
                (Passed, Failed) => result.regressed.push(a.id.clone()),
                (Failed, Failed) => result.still_failing.push(a.id.clone()),
                (Unverified, _) | (_, Unverified) => result.unverified.push(a.id.clone()),
                (Passed, Passed) => {}
            }
        }
        result.outcome = if before.iter().chain(after).all(|c| c.reason == Reason::Plan) {
            Outcome::Plan
        } else if !result.unverified.is_empty() {
            Outcome::Incomplete
        } else if !result.regressed.is_empty() {
            Outcome::Regressed
        } else if !result.still_failing.is_empty() {
            Outcome::StillFailing
        } else if result.resolved.is_empty() {
            Outcome::BaselinePassed
        } else {
            Outcome::Resolved
        };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observe(out: &str) -> Option<Observation> {
        Some(Observation {
            exit_code: 0,
            stdout: digest(out),
            stderr: digest(""),
        })
    }
    #[test]
    fn only_repeatable_results_count() {
        let check = |pair| CaseResult::evaluate("x".into(), pair, 0, "ok", "");
        let failure = check([observe("a"), observe("a")]);
        assert_eq!(failure.behavior, Status::Failed);
        let unstable = check([observe("a"), observe("b")]);
        assert_eq!(unstable.reason, Reason::Inconsistent);
        assert_eq!(verdict(&[failure, unstable]), Status::Unverified);
        assert_eq!(verdict(&[]), Status::Unverified);
        let malformed = || {
            Some(Observation {
                exit_code: 0,
                stdout: "bad".into(),
                stderr: digest(""),
            })
        };
        assert_eq!(check([malformed(), malformed()]).completed, 0);
        assert_eq!(check([observe("ok"), None]).behavior, Status::Unverified);
    }
}
