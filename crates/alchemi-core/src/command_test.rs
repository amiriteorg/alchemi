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
