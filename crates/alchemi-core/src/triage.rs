//! Classify evidence from a pinned CI artifact and fresh isolated attempts.
use crate::{
    audit::Status,
    bisect::{Attempt, Signal},
};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Regression,
    Flaky,
    Infrastructure,
    Dependency,
    ExistingFailure,
    Inconclusive,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub commit: String,
    pub snapshot_id: String,
    pub input_id: String,
    pub recorded: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_tests: Option<u32>,
    pub attempts: [Attempt; 2],
}

impl Evidence {
    pub fn unavailable(&self) -> bool {
        self.attempts
            .iter()
            .all(|a| a.signal == Signal::Unverified && a.suite.is_none())
    }

    fn comparable(&self, native: bool) -> bool {
        self.attempts.iter().all(|a| {
            a.signal != Signal::Unverified
                && match &a.suite {
                    Some(t) => {
                        native
                            && self.suite_id.as_ref() == Some(&t.suite_id)
                            && self.skipped_tests == Some(0)
                            && t.skipped == 0
                            && t.collected > 0
                    }
                    None => !native,
                }
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restoration {
    pub module_id: String,
    pub input_id: String,
    pub attempts: [Attempt; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub run_id: String,
    pub image: String,
    pub test: String,
    pub baseline: Evidence,
    pub current: Evidence,
    pub health: Option<[bool; 2]>,
    pub restoration: Option<Restoration>,
    pub verdict: Verdict,
}

impl Report {
    pub fn needs_health(&self) -> bool {
        [&self.baseline, &self.current]
            .iter()
            .all(|e| e.recorded == Status::Unverified && e.unavailable() && e.suite_id.is_none())
    }

    pub fn can_restore(&self) -> bool {
        self.baseline.recorded == Status::Passed
            && self
                .baseline
                .attempts
                .iter()
                .all(|a| a.signal == Signal::Passed)
            && self.current.recorded != Status::Passed
            && self.current.unavailable()
            && self.baseline.input_id != self.current.input_id
            && self.test.contains(" case ")
    }

    pub fn classify(&self) -> Verdict {
        use Verdict::*;
        let base = &self.baseline;
        let head = &self.current;
        if self.needs_health() && self.health == Some([false; 2]) {
            return Infrastructure;
        }
        if self.can_restore()
            && self.restoration.as_ref().is_some_and(|r| {
                r.input_id != head.input_id && r.attempts.iter().all(|a| a.signal == Signal::Passed)
            })
        {
            return Dependency;
        }
        let native = !self.test.contains(' ');
        if head.recorded != Status::Failed || !head.comparable(native) {
            return Inconclusive;
        }
        let [a, b] = &head.attempts;
        if a.suite.as_ref().map(|t| t.collected) != b.suite.as_ref().map(|t| t.collected) {
            return Inconclusive;
        }
        // The recorded failure and a fresh pass share the exact same input.
        if a.signal == Signal::Passed || b.signal == Signal::Passed {
            return Flaky;
        }
        let [c, d] = &base.attempts;
        if a != b
            || c != d
            || !base.comparable(native)
            || base.suite_id != head.suite_id
            || c.suite.as_ref().map(|t| t.collected) != a.suite.as_ref().map(|t| t.collected)
        {
            return Inconclusive;
        }
        match base.recorded {
            Status::Passed if c.signal == Signal::Passed => {
                if base.input_id == head.input_id {
                    Flaky
                } else {
                    Regression
                }
            }
            Status::Failed if c == a => ExistingFailure,
            _ => Inconclusive,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Signal::*;
    use Verdict::*;

    fn evidence(id: &str, recorded: Status, signal: Signal) -> Evidence {
        Evidence {
            commit: id.into(),
            snapshot_id: id.into(),
            input_id: id.into(),
            recorded,
            suite_id: None,
            skipped_tests: None,
            attempts: std::array::from_fn(|_| Attempt {
                signal,
                suite: None,
            }),
        }
    }

    fn report() -> Report {
        Report {
            version: 1,
            test: "PRICE case 1".into(),
            image: "image".into(),
            run_id: "run".into(),
            baseline: evidence("parent", Status::Passed, Passed),
            current: evidence("head", Status::Failed, OutputMismatch),
            health: None,
            restoration: None,
            verdict: Inconclusive,
        }
    }

    #[test]
    fn distinguishes_flips_preexisting_failures_and_changed_failures() {
        let mut r = report();
        assert_eq!(r.classify(), Regression);
        r.current.attempts[1].signal = Passed;
        assert_eq!(r.classify(), Flaky);
        for signal in [Unverified, ErrorMismatch] {
            r.current.attempts[1].signal = signal;
            assert_eq!(r.classify(), Inconclusive);
        }
        r.current.attempts[1].signal = OutputMismatch;
        r.baseline.input_id = r.current.input_id.clone();
        assert_eq!(r.classify(), Flaky);
        r.baseline = evidence("parent", Status::Failed, OutputMismatch);
        assert_eq!(r.classify(), ExistingFailure);
        r.baseline.recorded = Status::Unverified;
        assert_eq!(r.classify(), Inconclusive);
    }

    #[test]
    fn requires_agreeing_independent_controls_before_naming_a_cause() {
        let mut r = report();
        r.current = evidence("head", Status::Unverified, Unverified);
        assert_eq!(r.classify(), Inconclusive);
        r.restoration = Some(Restoration {
            module_id: "m".into(),
            input_id: "fixed".into(),
            attempts: r.baseline.attempts.clone(),
        });
        assert_eq!(r.classify(), Dependency);
        r.restoration.as_mut().unwrap().attempts[0].signal = Unverified;
        assert_eq!(r.classify(), Inconclusive);
        r.restoration = None;
        r.baseline = evidence("old", Status::Unverified, Unverified);
        for control in [[true, true], [false, true], [true, false]] {
            r.health = Some(control);
            assert_eq!(r.classify(), Inconclusive);
        }
        r.health = Some([false, false]);
        assert_eq!(r.classify(), Infrastructure);
    }
}
