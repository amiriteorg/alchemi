//! Evidence for a size sweep. Each pass has 21 measured calls at each size.
//! Only values matched by the CLI are eligible for a timing decision.
use crate::audit::Status;
use serde::{Deserialize, Serialize};

pub const SAMPLES: usize = 21;
pub const WARMUPS: usize = 3;
pub const LEVELS: usize = 3;
pub const RUNS: usize = 2;
pub const FLOOR_MS: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Input {
    Range,
    Cycle,
    Size,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scaling<T> {
    pub argument: usize,
    pub input: Input,
    pub sizes: [usize; LEVELS],
    pub expected: [T; LEVELS],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_growth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_p95_ms: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Level {
    pub size: usize,
    pub samples_ms: [f64; SAMPLES],
    pub median_ms: f64,
    pub median_interval_ms: [f64; 2],
    pub p95_ms: f64,
    pub mad_ms: f64,
}

fn sorted(mut samples: [f64; SAMPLES]) -> [f64; SAMPLES] {
    samples.sort_by(f64::total_cmp);
    samples
}

// For 21 independent observations the 6th and 16th order statistics
// bracket the population median with nominal 97.34% coverage.
fn interval(values: &[f64; SAMPLES]) -> [f64; 2] {
    [values[5], values[15]]
}

impl Level {
    fn new(size: usize, samples_ms: [f64; SAMPLES]) -> Self {
        let times = sorted(samples_ms);
        let median_ms = times[SAMPLES / 2];
        Self {
            size,
            samples_ms,
            median_ms,
            median_interval_ms: interval(&times),
            p95_ms: times[19],
            mad_ms: sorted(times.map(|t| (t - median_ms).abs()))[SAMPLES / 2],
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub levels: [Level; LEVELS],
    pub growth: f64,
    pub growth_interval: [f64; 2],
}

impl Run {
    pub fn from_samples(sizes: [usize; LEVELS], times: [[f64; SAMPLES]; LEVELS]) -> Option<Self> {
        if !times
            .iter()
            .flatten()
            .all(|t| t.is_finite() && (0.0..=10000.0).contains(t))
        {
            return None;
        }
        let ratios = sorted(std::array::from_fn(|i| {
            times[2][i] / times[0][i].max(FLOOR_MS)
        }));
        Some(Self {
            levels: std::array::from_fn(|i| Level::new(sizes[i], times[i])),
            growth: ratios[SAMPLES / 2],
            growth_interval: interval(&ratios),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    WithinBudget,
    Growth,
    Tail,
    Uncertain,
    Mismatch,
    Mutation,
    Unavailable,
    CallFailed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub input: Input,
    pub sizes: [usize; LEVELS],
    pub max_growth: Option<f64>,
    pub max_p95_ms: Option<f64>,
    pub warmups: usize,
    pub floor_ms: f64,
    pub status: Status,
    pub reason: Reason,
    pub mismatch_sizes: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mutated_sizes: Vec<usize>,
    pub runs: Vec<Run>,
}

impl Measurement {
    pub fn new<T>(config: &Scaling<T>) -> Self {
        Self {
            input: config.input,
            sizes: config.sizes,
            max_growth: config.max_growth,
            max_p95_ms: config.max_p95_ms,
            warmups: WARMUPS,
            floor_ms: FLOOR_MS,
            status: Status::Unverified,
            reason: Reason::Unavailable,
            mismatch_sizes: vec![],
            mutated_sizes: vec![],
            runs: vec![],
        }
    }

    pub fn assess(&mut self) {
        if !self.mutated_sizes.is_empty() {
            self.status = Status::Failed;
            self.reason = Reason::Mutation;
            return;
        }
        if !self.mismatch_sizes.is_empty() {
            self.status = Status::Failed;
            self.reason = Reason::Mismatch;
            return;
        }
        if self.runs.len() != RUNS {
            return;
        }
        (self.status, self.reason) = if self
            .max_growth
            .is_some_and(|max| self.runs.iter().all(|r| r.growth_interval[0] > max))
        {
            (Status::Failed, Reason::Growth)
        } else if self
            .max_p95_ms
            .is_some_and(|max| self.runs.iter().all(|r| r.levels[2].p95_ms > max))
        {
            (Status::Failed, Reason::Tail)
        } else if self.runs.iter().all(|r| {
            self.max_growth
                .is_none_or(|max| r.growth_interval[1] <= max)
                && self.max_p95_ms.is_none_or(|max| r.levels[2].p95_ms <= max)
        }) {
            (Status::Passed, Reason::WithinBudget)
        } else {
            (Status::Unverified, Reason::Uncertain)
        };
    }

    pub fn evidence(&self) -> String {
        match self.reason {
            Reason::WithinBudget=>"Every output matched and both runs met the scaling budgets.".into(),
            Reason::Growth=>"Both runs exceeded the time growth budget. Check for repeated scans inside loops.".into(),
            Reason::Tail=>"Both runs exceeded the p95 time budget at the largest size. Profile the slow calls.".into(),
            Reason::Uncertain=>"Timing evidence overlaps a budget or differs between runs. Repeat on an idle machine.".into(),
            Reason::Mutation => {
                let mut detail = format!("Caller data changed at workload sizes {:?}.", self.mutated_sizes);
                if !self.mismatch_sizes.is_empty() {
                    detail.push_str(&format!(" Incorrect output at sizes {:?}.", self.mismatch_sizes));
                }
                detail + " Copy inputs before modifying them."
            }
            Reason::Mismatch=>format!("Incorrect output at workload sizes {:?}. Check the algorithm before optimizing.",self.mismatch_sizes),
            Reason::Unavailable=>"Scaling measurements are incomplete. Check the image, runtime deadline and reply size.".into(),
            Reason::CallFailed=>"A scaled call failed or could not return JSON. Check the larger inputs.".into(),
        }
    }

    /// A better ratio obtained by slowing the smallest workload is insufficient.
    pub fn clears(&self, before: &Self) -> bool {
        self.status == Status::Passed
            && self.runs.len() == RUNS
            && self.input == before.input
            && self.sizes == before.sizes
            && self.max_growth == before.max_growth
            && self.max_p95_ms == before.max_p95_ms
            && (before.reason != Reason::Growth
                || (before.runs.len() == RUNS
                    && self.runs.iter().all(|after| {
                        before.runs.iter().all(|prior| {
                            after.levels[2].median_interval_ms[1]
                                < prior.levels[2].median_interval_ms[0]
                        })
                    })))
    }

    pub fn timing_failure(&self) -> bool {
        matches!(self.reason, Reason::Growth | Reason::Tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> Scaling<usize> {
        Scaling {
            argument: 0,
            input: Input::Range,
            sizes: [1, 2, 4],
            expected: [1, 2, 4],
            max_growth: Some(8.0),
            max_p95_ms: Some(20.0),
        }
    }
    fn measure(a: [f64; SAMPLES], b: [f64; SAMPLES]) -> Measurement {
        let mut m = Measurement::new(&config());
        for v in [a, b] {
            m.runs
                .push(Run::from_samples(m.sizes, [[1.0; SAMPLES], [2.0; SAMPLES], v]).unwrap());
        }
        m.assess();
        m
    }
    #[test]
    fn quantiles_and_repeatability_gate_the_verdict() {
        let fast = [4.0; SAMPLES];
        let slow = [16.0; SAMPLES];
        let mut noisy = fast;
        noisy[..6].fill(12.0);
        assert_eq!(measure(fast, fast).status, Status::Passed);
        assert_eq!(measure(slow, slow).reason, Reason::Growth);
        assert_eq!(measure(fast, slow).reason, Reason::Uncertain);
        assert_eq!(measure(noisy, noisy).status, Status::Unverified);
        let mut tail = fast;
        tail[0] = 23.0;
        assert_eq!(measure(tail, tail).status, Status::Passed);
        tail[1] = 27.0;
        assert_eq!(measure(tail, fast).reason, Reason::Uncertain);
        assert_eq!(
            measure([8.0; SAMPLES], [8.0; SAMPLES]).status,
            Status::Passed
        );
        let mut m = measure(tail, tail);
        assert_eq!(m.reason, Reason::Tail);
        assert_eq!(m.runs[0].levels[2].p95_ms, 23.0);
        m.mismatch_sizes.push(2);
        m.assess();
        assert_eq!(m.reason, Reason::Mismatch);
    }
    #[test]
    fn rejects_invalid_timings_and_stabilizes_short_calls() {
        for value in [f64::NAN, f64::INFINITY, -1.0, 10001.0] {
            assert!(Run::from_samples([1, 2, 3], [[value; SAMPLES]; LEVELS]).is_none());
        }
        let m = Run::from_samples([1, 2, 3], [[0.0; SAMPLES], [0.02; SAMPLES], [0.1; SAMPLES]])
            .unwrap();
        assert_eq!(m.growth, 1.0);
        let level = Level::new(1, std::array::from_fn(|i| i as f64));
        assert_eq!(
            (level.median_ms, level.mad_ms, level.p95_ms),
            (10.0, 5.0, 19.0)
        );
        assert_eq!(level.median_interval_ms, [5.0, 15.0]);
    }
    #[test]
    fn slowing_the_small_input_cannot_authorize_a_repair() {
        let baseline = measure([16.0; SAMPLES], [16.0; SAMPLES]);
        let mut fake = Measurement::new(&config());
        let run = Run::from_samples(
            config().sizes,
            [[4.0; SAMPLES], [8.0; SAMPLES], [16.0; SAMPLES]],
        )
        .unwrap();
        fake.runs = vec![run.clone(), run];
        fake.assess();
        assert_eq!(fake.status, Status::Passed);
        assert!(!fake.clears(&baseline));
        assert!(measure([4.0; SAMPLES], [4.0; SAMPLES]).clears(&baseline));
    }
}
