//! Evaluate exact command behavior without serializing outputs or their hashes.
use crate::{audit::Status, strengthen::digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Manifest = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generated {
    command: Observation,
    files: Vec<(String, String)>,
}

impl Generated {
    pub fn checked(self) -> Option<Observation> {
        let count = self.files.len();
        if count > 1024
            || self
                .files
                .iter()
                .any(|(path, bytes)| !valid_hash(path) || !valid_hash(bytes))
        {
            return None;
        }
        let files: Manifest = self.files.into_iter().collect();
        (files.len() == count).then_some(Observation {
            files: Some(files),
            ..self.command
        })
    }
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

#[derive(Serialize)]
pub struct Drift {
    missing: usize,
    unexpected: usize,
    changed: usize,
}

impl Drift {
    fn between(expected: &Manifest, actual: &Manifest) -> Self {
        Self {
            missing: expected.keys().filter(|k| !actual.contains_key(*k)).count(),
            unexpected: actual.keys().filter(|k| !expected.contains_key(*k)).count(),
            changed: expected
                .iter()
                .filter(|(k, v)| actual.get(*k).is_some_and(|got| got != *v))
                .count(),
        }
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Observation {
    exit_code: u8,
    stdout: String,
    stderr: String,
    #[serde(skip)]
    files: Option<Manifest>,
}

impl Observation {
    fn valid(&self) -> bool {
        valid_hash(&self.stdout) && valid_hash(&self.stderr)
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<Drift>,
}

impl CaseResult {
    pub fn plan(id: String) -> Self {
        Self {
            id,
            behavior: Status::Unverified,
            reason: Reason::Plan,
            completed: 0,
            mismatches: vec![],
            drift: None,
        }
    }

    pub fn evaluate(
        id: String,
        pair: [Option<Observation>; 2],
        exit: u8,
        stdout: &str,
        stderr: &str,
        expected: Option<&Manifest>,
    ) -> Self {
        let mut result = Self::plan(id);
        result.completed = pair
            .iter()
            .flatten()
            .filter(|o| {
                o.valid()
                    && o.files.is_some() == expected.is_some()
                    && expected.is_none_or(|m| !m.is_empty())
            })
            .count();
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
                    if let (Some(want), Some(got)) = (expected, a.files.as_ref())
                        && want != got
                    {
                        result.mismatches.push("generatedFiles");
                        result.drift = Some(Drift::between(want, got));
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_files: Option<usize>,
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
            if original.version == 2 {
                "python-generator-comparison/v2"
            } else {
                "node-command-comparison/v1"
            },
            &original.snapshot_id,
            &candidate.snapshot_id,
        ])
    }

    pub fn new(original: Report, candidate: Report, changed_files: usize) -> Self {
        let mut result = Self {
            version: original.version,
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
            || result.original.version != result.candidate.version
            || result.original.generated_files != result.candidate.generated_files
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
            files: None,
        })
    }
    #[test]
    fn reject_invalid_or_ambiguous_generated_files() {
        let hash = digest("");
        let entry = (hash.clone(), hash.clone());
        for files in [
            vec![entry.clone(), entry.clone()],
            vec![(hash.clone(), "bad".into())],
            vec![("bad".into(), hash.clone())],
            vec![entry; 1025],
        ] {
            let reply = Generated {
                command: observe("").unwrap(),
                files,
            };
            assert!(reply.checked().is_none());
        }
    }

    #[test]
    fn only_repeatable_results_count() {
        let check = |pair| CaseResult::evaluate("x".into(), pair, 0, "ok", "", None);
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
                files: None,
            })
        };
        assert_eq!(check([malformed(), malformed()]).completed, 0);
        assert_eq!(check([observe("ok"), None]).behavior, Status::Unverified);
    }
}
