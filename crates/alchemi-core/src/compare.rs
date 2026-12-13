//! Differential evidence intentionally excludes argument values and observed outputs.
use super::audit::Runtime;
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
    Failed,
    Missing,
    Unstable,
    Conflict,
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
    pub reference: Observation,
    pub candidate: Observation,
    pub comparison: Option<Comparison>,
}

impl Probe {
    pub fn outcome(&self) -> Outcome {
        use Observation::*;
        match (self.reference, self.candidate, self.comparison) {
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

#[derive(Serialize, Default)]
pub struct Summary {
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
    pub summary: Summary,
    pub verdict: &'static str,
}

impl Report {
    pub fn finish(&mut self, probes: Vec<Probe>) {
        self.trials.clear();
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
        self.verdict = if summary.seeds == 0 || summary.inconclusive > 0 {
            "incomplete"
        } else if summary.changed > 0 {
            "changed"
        } else {
            "matched"
        };
        self.summary = summary;
    }
}
