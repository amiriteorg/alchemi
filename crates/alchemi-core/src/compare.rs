//! Differential evidence intentionally excludes argument values and observed outputs.
use super::{
    audit::{Runtime, Status},
    scaling::{LEVELS, Measurement, RUNS},
};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Increment,
    Decrement,
    Zero,
    Toggle,
    Shorten,
    Extend,
    Empty,
    Reverse,
}

#[derive(Clone, Copy, Serialize, Debug)]
pub struct Variation {
    /// One-based argument position. Object keys and array indices remain private.
    pub argument: usize,
    pub depth: usize,
    pub change: Change,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Observation {
    Returned,
    Raised,
    Failed,
    Missing,
    Unstable,
    Conflict,
    Mutated,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Matched,
    Changed,
    Inconclusive,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Comparison {
    Same,
    ChangedArgs,
    Accepted,
    ErrorClass,
    Higher,
    Lower,
    ShorterArray,
    LongerArray,
    ObjectKeys,
    JsonType,
    Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub requirement_id: String,
    pub case: usize,
    pub module: String,
    pub export: String,
    pub variation: Option<Variation>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub preserve_args: bool,
    pub reference: Observation,
    pub candidate: Observation,
    pub comparison: Option<Comparison>,
}

impl Probe {
    pub fn outcome(&self) -> Outcome {
        use Observation::*;
        match (self.reference, self.candidate, self.comparison) {
            (Raised, Raised, Some(Comparison::Same)) => Outcome::Matched,
            (Raised, Raised, Some(Comparison::ErrorClass))
            | (Raised, Returned, Some(Comparison::Accepted)) => Outcome::Changed,
            (Returned | Raised, Mutated, Some(Comparison::ChangedArgs)) => Outcome::Changed,
            (Returned, Returned, Some(Comparison::Same)) => Outcome::Matched,
            (Returned, Returned, Some(_)) => Outcome::Changed,
            _ => Outcome::Inconclusive,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trial {
    #[serde(flatten)]
    pub probe: Probe,
    pub result: Outcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HttpState {
    Passed,
    Conflict,
    Unstable,
    Unavailable,
}

#[derive(Clone, Copy, Serialize)]
pub struct HttpObservation {
    pub state: HttpState,
    pub status: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HttpChange {
    Same,
    Status,
    ContentType,
    FieldsAdded,
    FieldsRemoved,
    ObjectKeys,
    LongerArray,
    ShorterArray,
    JsonType,
    Value,
    Body,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpTrial {
    pub requirement_id: String,
    pub scenario: usize,
    pub step: usize,
    pub module: String,
    pub export: String,
    pub method: crate::api::Method,
    pub expected_status: u16,
    pub expects_json: bool,
    pub reference: HttpObservation,
    pub candidate: HttpObservation,
    /// Fixed categories only. No raw routes, headers, response values or hashes.
    pub comparison: Option<HttpChange>,
    pub result: Outcome,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Serialize, Default)]
pub struct Summary {
    #[serde(skip_serializing_if = "is_zero")]
    pub requests: usize,
    pub seeds: usize,
    pub generated: usize,
    pub matched: usize,
    pub changed: usize,
    pub inconclusive: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub snapshot_id: String,
    pub reference_snapshot_id: String,
    pub image: String,
    pub runtime: Runtime,
    pub limit: u8,
    pub trials: Vec<Trial>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub http: Vec<HttpTrial>,
    pub summary: Summary,
    /// Absent for output-only comparisons. Empty when behavior prevented timing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<Vec<Workload>>,
    pub verdict: &'static str,
}

impl Report {
    pub fn finish(&mut self, probes: Vec<Probe>) {
        self.trials.clear();
        self.performance = None;
        let mut summary = Summary::default();
        for probe in probes {
            if probe.variation.is_some() {
                summary.generated += 1;
            } else {
                summary.seeds += 1;
            }
            let result = probe.outcome();
            match result {
                Outcome::Matched => summary.matched += 1,
                Outcome::Changed => summary.changed += 1,
                Outcome::Inconclusive => summary.inconclusive += 1,
            }
            self.trials.push(Trial { probe, result });
        }
        summary.requests = self.http.len();
        for row in &self.http {
            match row.result {
                Outcome::Matched => summary.matched += 1,
                Outcome::Changed => summary.changed += 1,
                Outcome::Inconclusive => summary.inconclusive += 1,
            }
        }
        self.verdict = if summary.seeds + summary.requests == 0 || summary.inconclusive > 0 {
            "incomplete"
        } else if summary.changed > 0 {
            "changed"
        } else {
            "matched"
        };
        self.summary = summary;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Trend {
    Faster,
    Slower,
    WithinTolerance,
    Unclear,
}

#[derive(Serialize)]
pub struct Workload {
    /// One-based index into the supplied trials.
    pub trial: usize,
    pub reference: Measurement,
    pub candidate: Measurement,
    pub trends: Option<[Trend; LEVELS]>,
}

fn bounds(m: &Measurement, index: usize) -> [f64; 2] {
    let a = m.runs[0].levels[index].median_interval_ms;
    let b = m.runs[1].levels[index].median_interval_ms;
    [a[0].min(b[0]), a[1].max(b[1])]
}

// The entire envelope of both runs must clear both margins. An overlap
// with the slowdown threshold cannot establish a passing result.
fn trend([rl, rh]: [f64; 2], [cl, ch]: [f64; 2], identical: bool) -> Trend {
    let limit = |ms: f64| (ms * 1.25).max(ms + 0.5);
    if cl > limit(rh) {
        if identical {
            Trend::Unclear
        } else {
            Trend::Slower
        }
    } else if rl > limit(ch) {
        if identical {
            Trend::Unclear
        } else {
            Trend::Faster
        }
    } else if ch <= limit(rl) {
        Trend::WithinTolerance
    } else {
        Trend::Unclear
    }
}

impl Report {
    pub fn assess_performance(&mut self, mut workloads: Vec<Workload>) {
        if self.verdict != "matched" {
            self.performance = Some(vec![]);
            return;
        }
        let identical = self.reference_snapshot_id == self.snapshot_id;
        let mut uncertain = false;
        let mut slower = false;
        let mut over_budget = false;
        let complete = !workloads.is_empty()
            && workloads.iter().all(|w| {
                [&w.reference, &w.candidate].iter().all(|m| {
                    m.runs.len() == RUNS
                        && m.mismatch_sizes.is_empty()
                        && m.mutated_sizes.is_empty()
                })
            });
        for w in &mut workloads {
            w.trends = None;
            if complete {
                let trends = std::array::from_fn(|i| {
                    trend(bounds(&w.reference, i), bounds(&w.candidate, i), identical)
                });
                slower |= trends.contains(&Trend::Slower);
                uncertain |=
                    trends.contains(&Trend::Unclear) || w.candidate.status == Status::Unverified;
                over_budget |= w.candidate.timing_failure();
                w.trends = Some(trends);
            }
        }
        self.verdict = if !complete {
            "incomplete"
        } else if slower {
            "regressed"
        } else if over_budget {
            "overBudget"
        } else if uncertain {
            "incomplete"
        } else {
            "matched"
        };
        self.performance = Some(workloads);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_margins_and_both_runs_matter() {
        use Trend::*;
        let reference = [4.0, 4.0];
        assert_eq!(trend(reference, [5.0, 5.0], false), WithinTolerance);
        assert_eq!(trend(reference, [5.1, 6.0], false), Slower);
        assert_eq!(trend([5.1, 6.0], reference, false), Faster);
        assert_eq!(trend(reference, [5.1, 6.0], true), Unclear);
        assert_eq!(trend([4.0, 6.0], [6.0, 6.1], false), Unclear);
        assert_eq!(trend(reference, [4.9, 5.1], false), Unclear);
        assert_eq!(trend([0.0, 0.01], [0.3, 0.4], false), WithinTolerance);
        assert_eq!(trend([0.0, 0.01], [0.52, 0.8], false), Slower);
    }

    #[test]
    fn budgets_uncertainty_and_incomplete_sweeps_gate_the_whole_comparison() {
        use crate::scaling::{Input, Run, SAMPLES, Scaling};
        let measure = |a, b| {
            let config = Scaling {
                argument: 0,
                input: Input::Range,
                sizes: [1, 2, 4],
                expected: [1, 2, 4],
                max_growth: None,
                max_p95_ms: Some(5.0),
            };
            let mut m = Measurement::new(&config);
            for ms in [a, b] {
                m.runs
                    .push(Run::from_samples(config.sizes, [[ms; SAMPLES]; LEVELS]).unwrap());
            }
            m.assess();
            m
        };
        let report = |workloads| {
            let mut r = Report {
                version: 1,
                snapshot_id: "new".into(),
                reference_snapshot_id: "old".into(),
                image: String::new(),
                runtime: Runtime::Node,
                limit: 0,
                trials: vec![],
                http: vec![],
                summary: Summary::default(),
                performance: None,
                verdict: "matched",
            };
            r.assess_performance(workloads);
            r
        };
        let pair = |reference, candidate| Workload {
            trial: 1,
            reference,
            candidate,
            trends: None,
        };
        let slow = || measure(7.0, 7.0);
        let fast = || measure(3.0, 3.0);
        assert_eq!(report(vec![pair(slow(), slow())]).verdict, "overBudget");
        assert_eq!(report(vec![pair(fast(), slow())]).verdict, "regressed");
        assert_eq!(report(vec![pair(slow(), fast())]).verdict, "matched");
        assert_eq!(
            report(vec![pair(slow(), measure(4.0, 7.0))]).verdict,
            "incomplete"
        );
        assert_eq!(report(vec![]).verdict, "incomplete");
        let mut partial = fast();
        partial.runs.pop();
        let r = report(vec![pair(slow(), fast()), pair(fast(), partial)]);
        assert_eq!(r.verdict, "incomplete");
        assert!(r.performance.unwrap().iter().all(|w| w.trends.is_none()));
    }
}
