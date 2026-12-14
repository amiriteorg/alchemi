//! Locate the first failure without assuming the history stays broken.
use crate::review::Trial;
use serde::Serialize;

pub const MAX_DISTANCE: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Signal {
    Passed,
    OutputMismatch,
    ErrorMismatch,
    InputMutation,
    Performance,
    ResponseMismatch,
    JourneyMismatch,
    TestFailures,
    Unverified,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Attempt {
    pub signal: Signal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite: Option<Trial>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub commit: String,
    pub snapshot_id: String,
    pub attempts: [Attempt; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Located,
    GoodFailed,
    BadPassed,
    Unstable,
    Incomplete,
    SuiteChanged,
    FailureChanged,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub test: String,
    pub image: String,
    pub history: Vec<String>,
    pub probes: Vec<Probe>,
    pub verdict: Verdict,
    pub first_bad: Option<String>,
    pub last_good: Option<String>,
}

fn suite(t: &Attempt) -> Option<(&str, u32)> {
    t.suite.as_ref().map(|s| (s.suite_id.as_str(), s.collected))
}

impl Report {
    pub fn search<E>(
        test: String,
        image: String,
        history: Vec<String>,
        mut run: impl FnMut(&str) -> Result<(String, [Attempt; 2]), E>,
    ) -> Result<Self, E> {
        let mut report = Self {
            version: 1,
            test,
            image,
            history,
            probes: vec![],
            verdict: Verdict::Incomplete,
            first_bad: None,
            last_good: None,
        };
        if !(2..=MAX_DISTANCE + 1).contains(&report.history.len()) {
            return Ok(report);
        }
        let tip = report.history.len() - 1;
        let (mut low, mut high) = (0, tip);
        let mut visited = vec![false; tip + 1];
        let mut index = 0;
        loop {
            let commit = &report.history[index];
            let (snapshot_id, attempts) = run(commit)?;
            report.probes.push(Probe {
                commit: commit.clone(),
                snapshot_id,
                attempts,
            });
            visited[index] = true;
            let current = report.probes.last().unwrap();
            let [a, b] = &current.attempts;
            if [a, b].iter().any(|t| t.signal == Signal::Unverified) {
                break;
            }
            if a != b {
                report.verdict = Verdict::Unstable;
                break;
            }
            // Identical inputs in separate commits must also agree.
            if report
                .probes
                .iter()
                .any(|p| p.snapshot_id == current.snapshot_id && p.attempts[0] != *a)
            {
                report.verdict = Verdict::Unstable;
                break;
            }
            if suite(a) != suite(&report.probes[0].attempts[0]) {
                report.verdict = Verdict::SuiteChanged;
                break;
            }
            let passed = a.signal == Signal::Passed;
            if index == 0 {
                if !passed {
                    report.verdict = Verdict::GoodFailed;
                    break;
                }
                index = tip;
                continue;
            }
            if index == tip && passed {
                report.verdict = Verdict::BadPassed;
                break;
            }
            if !passed && *a != report.probes[1].attempts[0] {
                report.verdict = Verdict::FailureChanged;
                break;
            }
            if passed {
                low = low.max(index);
            } else {
                high = index;
            }
            if high > low + 1 {
                index = low + (high - low) / 2;
            } else if let Some(gap) = visited[..high].iter().position(|v| !v) {
                // A passing midpoint may follow an earlier failure and revert.
                // Verify the whole prefix before naming the first bad commit.
                index = gap;
            } else {
                report.first_bad = Some(report.history[high].clone());
                report.last_good = Some(report.history[high - 1].clone());
                report.verdict = Verdict::Located;
                break;
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Signal::*;

    fn search(signals: &[[Signal; 2]]) -> Report {
        Report::search(
            "PRICE case 1".into(),
            "image".into(),
            (0..signals.len()).map(|i| i.to_string()).collect(),
            |id| {
                Ok::<_, ()>((
                    id.into(),
                    signals[id.parse::<usize>().unwrap()].map(|signal| Attempt {
                        signal,
                        suite: None,
                    }),
                ))
            },
        )
        .unwrap()
    }

    #[test]
    fn every_possible_short_history_including_reverts() {
        for mask in 0..256 {
            let mut cases = vec![[Passed; 2]];
            for i in 0..8 {
                cases.push(
                    [if mask & (1 << i) == 0 {
                        Passed
                    } else {
                        OutputMismatch
                    }; 2],
                );
            }
            cases.push([OutputMismatch; 2]);
            let first = cases.iter().position(|p| p[0] != Passed).unwrap();
            let report = search(&cases);
            assert_eq!(report.verdict, Verdict::Located);
            assert_eq!(report.first_bad.unwrap(), first.to_string());
            assert_eq!(report.last_good.unwrap(), (first - 1).to_string());
            let visited: std::collections::BTreeSet<_> =
                report.probes.iter().map(|p| p.commit.clone()).collect();
            assert_eq!(visited.len(), report.probes.len());
            assert!((0..=first).all(|i| visited.contains(&i.to_string())));
        }
    }

    #[test]
    fn identical_inputs_across_revisions_must_agree() {
        let report = Report::search(
            "PRICE case 1".into(),
            "image".into(),
            vec!["a".into(), "b".into()],
            |id| {
                let signal = if id == "a" { Passed } else { OutputMismatch };
                Ok::<_, ()>((
                    "same".into(),
                    std::array::from_fn(|_| Attempt {
                        signal,
                        suite: None,
                    }),
                ))
            },
        )
        .unwrap();
        assert_eq!(report.verdict, Verdict::Unstable);
        assert!(report.first_bad.is_none() && report.last_good.is_none());
    }

    #[test]
    fn ambiguous_boundaries_never_name_a_commit() {
        let pass = [Passed; 2];
        let fail = [OutputMismatch; 2];
        for (history, verdict) in [
            (vec![pass, pass], Verdict::BadPassed),
            (vec![fail, fail], Verdict::GoodFailed),
            (
                vec![pass, [Passed, OutputMismatch], fail],
                Verdict::Unstable,
            ),
            (
                vec![pass, [Unverified; 2], pass, pass, fail],
                Verdict::Incomplete,
            ),
            (
                vec![pass, [InputMutation; 2], fail],
                Verdict::FailureChanged,
            ),
            (vec![pass; MAX_DISTANCE + 2], Verdict::Incomplete),
        ] {
            let report = search(&history);
            assert_eq!(report.verdict, verdict);
            assert!(report.first_bad.is_none() && report.last_good.is_none());
        }
    }
}
