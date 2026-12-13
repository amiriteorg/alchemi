//! Evidence for a test-only change. Reports never contain the test source or oracle.
use crate::{
    audit::{Check, Status},
    challenge::{self, Outcome},
    fingerprint,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub fn digest(observed: &str) -> String {
    format!("{:x}", Sha256::digest(observed.as_bytes()))
}

#[derive(Serialize)]
pub struct Test {
    pub file: String,
    pub witnesses: Vec<String>,
    /// With just this assertion inverted, the clean project must fail twice.
    pub controls: Vec<Check>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub trial_id: String,
    /// Inverting only the matching assertions should restore a passing suite on the mutant.
    pub controls: Vec<Check>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub before: challenge::Report,
    pub after: Option<challenge::Report>,
    pub original_count: Option<u32>,
    pub retained_suite_id: Option<String>,
    pub candidate_count: Option<u32>,
    pub tests: Vec<Test>,
    pub replays: Vec<Replay>,
    pub reason: &'static str,
    pub verified: bool,
    pub diff_id: Option<String>,
}

fn controlled(checks: &[Check], status: Status, suite: Option<&str>, count: Option<u32>) -> bool {
    checks.len() == 2
        && checks.iter().all(|c| {
            c.is_test()
                && c.status == status
                && c.suite.as_ref().map(|s| s.id.as_str()) == suite
                && c.suite.as_ref().map(|s| s.collected) == count
                && c.suite.as_ref().is_none_or(|s| {
                    s.skipped == 0 && s.failed == u32::from(status == Status::Failed)
                })
        })
}

impl Report {
    pub fn new(before: challenge::Report, original_count: Option<u32>) -> Self {
        Self {
            version: 1,
            before,
            after: None,
            original_count,
            retained_suite_id: None,
            candidate_count: None,
            tests: vec![],
            replays: vec![],
            reason: "No confirmed output gap in the sample.",
            verified: false,
            diff_id: None,
        }
    }

    pub fn comparison(&self) -> bool {
        let Some(after) = &self.after else {
            return false;
        };
        let before = &self.before;
        if !before.ready()
            || !after.ready()
            || before.summary.confirmed_gaps == 0
            || before.summary.inconclusive != 0
            || after.summary.inconclusive != 0
            || self.retained_suite_id != before.baseline[0].suite_id
            || before.snapshot_id == after.snapshot_id
            || before.verdict == "incomplete"
            || after.verdict == "incomplete"
            || before.review != after.review
            || before.image != after.image
            || before.contract != after.contract
            || before.python_tests != after.python_tests
            || before.node_tests != after.node_tests
            || before.summary.available != after.summary.available
            || before.trials.len() != after.trials.len()
            || after.summary.confirmed_gaps != 0
            || !(1..=4).contains(&self.tests.len())
        {
            return false;
        }
        if before.python_tests.is_some() || before.node_tests.is_some() {
            if self
                .original_count
                .is_none_or(|n| n.checked_add(self.tests.len() as u32) != self.candidate_count)
                || before.baseline[0].suite_id == after.baseline[0].suite_id
            {
                return false;
            }
        } else if self.original_count.is_some() || self.candidate_count.is_some() {
            return false;
        }
        before.trials.iter().zip(&after.trials).all(|(a, b)| {
            a.id == b.id
                && a.file == b.file
                && a.line == b.line
                && a.column == b.column
                && a.kind == b.kind
                && a.snapshot_id != b.snapshot_id
                && a.runs.len() == 2
                && b.runs.len() == 2
                && a.runs[0].failures == b.runs[0].failures
                && a.runs[0].mismatches == b.runs[0].mismatches
                && (a.result != Outcome::Detected || b.result == Outcome::Detected)
                && (a.witnesses.is_empty()
                    || (b.result == Outcome::Detected
                        && self.tests.iter().any(|test| test.covers(a))))
        })
    }

    pub fn prove(&mut self, patch: &str) {
        self.verified = false;
        self.diff_id = None;
        self.reason = "The new tests did not reliably close the gaps on the same mutation sample.";
        if patch.is_empty() || !self.comparison() {
            return;
        }
        let suite = self
            .after
            .as_ref()
            .and_then(|r| r.baseline[0].suite_id.as_deref());
        self.reason = "A deliberately inverted assertion did not fail twice. Check test discovery.";
        if !self.tests.iter().all(|t| {
            controlled(&t.controls, Status::Failed, suite, self.candidate_count)
                && self.before.trials.iter().any(|a| t.covers(a))
        }) {
            return;
        }
        self.reason = "The changed suite still failed after inverting the expected mismatches.";
        let gaps = self
            .before
            .trials
            .iter()
            .filter(|t| !t.witnesses.is_empty());
        if self.replays.len() != self.before.summary.confirmed_gaps
            || !gaps.zip(&self.replays).all(|(a, b)| {
                a.id == b.trial_id
                    && controlled(&b.controls, Status::Passed, suite, self.candidate_count)
            })
        {
            return;
        }
        self.verified = true;
        self.reason =
            "The new tests caught every confirmed gap twice and preserved prior detections.";
        self.diff_id = Some(fingerprint([patch]));
    }
}

impl Test {
    pub fn covers(&self, trial: &challenge::Trial) -> bool {
        self.witnesses.iter().any(|w| trial.witnesses.contains(w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::challenge::{Evidence, Summary, Trial};

    fn run(status: Status, changed: bool) -> Evidence {
        let keys = if changed {
            vec!["A case 1".into()]
        } else {
            vec![]
        };
        Evidence {
            suite_id: None,
            test: status,
            prerequisites: true,
            complete: true,
            failures: keys.clone(),
            mismatches: keys,
        }
    }
    fn measurement(expanded: bool) -> challenge::Report {
        let status = if expanded {
            Status::Failed
        } else {
            Status::Passed
        };
        let runs = vec![run(status, true), run(status, true)];
        let (result, witnesses) = challenge::classify(&runs);
        let mut report = challenge::Report {
            review: None,
            version: 1,
            snapshot_id: format!("baseline-{expanded}"),
            image: "node".into(),
            contract: "external",
            python_tests: None,
            node_tests: None,
            baseline: vec![run(Status::Passed, false), run(Status::Passed, false)],
            summary: Summary {
                available: 1,
                ..Default::default()
            },
            trials: vec![Trial {
                id: "operator".into(),
                file: "src/app.mjs".into(),
                line: 2,
                column: 3,
                kind: "boundary",
                guidance: "check edge",
                related_tests: vec![],
                snapshot_id: format!("mutant-{expanded}"),
                runs,
                result,
                witnesses,
            }],
            verdict: "",
            reason: "",
        };
        report.finish();
        report
    }
    fn candidate() -> Report {
        let check = |status| Check {
            name: "test",
            evidence: "observed",
            status,
            suite: None,
        };
        let mut report = Report::new(measurement(false), None);
        report.after = Some(measurement(true));
        report.tests.push(Test {
            file: "new.test.mjs".into(),
            witnesses: vec!["A case 1".into()],
            controls: vec![check(Status::Failed), check(Status::Failed)],
        });
        report.replays.push(Replay {
            trial_id: "operator".into(),
            controls: vec![check(Status::Passed), check(Status::Passed)],
        });
        report
    }

    #[test]
    fn no_patch_identity_without_the_same_sample_and_repeated_controls() {
        let variations: [fn(&mut Report); 10] = [
            |r| r.before.baseline.clear(),
            |r| r.after.as_mut().unwrap().trials[0].column += 1,
            |r| r.after.as_mut().unwrap().trials[0].kind = "arithmetic",
            |r| r.after.as_mut().unwrap().trials[0].id = "other".into(),
            |r| r.after.as_mut().unwrap().trials[0].runs.clear(),
            |r| r.tests[0].controls[0].status = Status::Passed,
            |r| r.tests[0].witnesses.clear(),
            |r| r.replays[0].controls[1].status = Status::Failed,
            |r| r.replays[0].trial_id = "other".into(),
            |r| r.replays.clear(),
        ];
        for change in variations {
            let mut r = candidate();
            r.prove("patch");
            assert!(r.verified && r.diff_id.is_some());
            change(&mut r);
            r.prove("patch");
            assert!(!r.verified && r.diff_id.is_none());
        }
    }
}
