//! The gateway accepts only bounded graph attributes. No repository strings,
//! network, files, executable names or model prose cross this interface.
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Task {
    Security,
    Efficiency,
    Simplification,
    Apple,
}

impl Task {
    fn choices(self) -> (&'static str, [(&'static str, &'static str); 2]) {
        match self {
            Self::Security => (
                "Route without explicit middleware (1) registers a named handler (2).",
                [
                    (
                        "boundary",
                        "Review the router's global middleware and the handler's intended access policy.",
                    ),
                    (
                        "contract",
                        "Add an acceptance example for the intended permission boundary.",
                    ),
                ],
            ),
            Self::Efficiency => (
                "A loop (1) calls a function with an I/O operation (2).",
                [
                    (
                        "measure",
                        "Count requests at two workload sizes before changing the implementation.",
                    ),
                    (
                        "batch",
                        "Check whether independent requests can share one batch.",
                    ),
                ],
            ),
            Self::Simplification => (
                "A forwarding function (1) calls another forwarding function (2).",
                [
                    (
                        "compatibility",
                        "Check whether downstream callers rely on both entry points.",
                    ),
                    (
                        "consolidate",
                        "Compare behavior before and after consolidating the two forwarding layers.",
                    ),
                ],
            ),
            Self::Apple => (
                "A main actor function (1) calls a function containing a blocking sleep (2).",
                [
                    (
                        "trace",
                        "Measure main-thread stalls during the interaction.",
                    ),
                    (
                        "suspend",
                        "Evaluate an asynchronous suspension and test cancellation behavior.",
                    ),
                ],
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Slice {
    pub task: Task,
    pub cross_file: bool,
    pub multiple_callers: bool,
}

#[derive(Deserialize)]
struct Completion {
    content: String,
    stop: bool,
    stop_type: String,
    truncated: bool,
    tokens_predicted: u32,
    tokens_evaluated: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    action: String,
    sites: [u8; 2],
}

#[derive(Serialize, Clone, Copy)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum Triage {
    Accepted {
        action: &'static str,
        guidance: &'static str,
        sites: [u8; 2],
    },
    Abstained,
    Budget,
    Unavailable,
}
impl Triage {
    pub fn incomplete(self) -> bool {
        matches!(self, Self::Budget | Self::Unavailable)
    }
}

impl Slice {
    fn request(self) -> Vec<u8> {
        let (facts, [(a, first), (b, second)]) = self.task.choices();
        let prompt = format!(
            "Choose a next review step for this static hint. {facts} Cross-file: {}. Multiple call sites for target: {}. Choose {a} ({first}), {b} ({second}) or abstain. Return JSON with action and sites [1,2].",
            self.cross_file, self.multiple_callers
        );
        serde_json::to_vec(&json!({
            "prompt":prompt,"n_predict":64,"temperature":0,"stream":false,"cache_prompt":false,
            "json_schema":{"type":"object","properties":{
                "action":{"enum":[a,b,"abstain"]},
                "sites":{"type":"array","items":{"type":"integer","enum":[1,2]},"minItems":2,"maxItems":2}
            },"required":["action","sites"],"additionalProperties":false}
        })).expect("fixed request schema")
    }

    fn validate(self, bytes: &[u8]) -> Option<Triage> {
        let completion: Completion = serde_json::from_slice(bytes).ok()?;
        if !completion.stop
            || completion.truncated
            || completion.stop_type != "eos"
            || !(1..=64).contains(&completion.tokens_predicted)
            || !(1..=768).contains(&completion.tokens_evaluated)
        {
            return None;
        }
        let answer: Answer = serde_json::from_str(&completion.content).ok()?;
        if !matches!(answer.sites, [1, 2] | [2, 1]) {
            return None;
        }
        if answer.action == "abstain" {
            return Some(Triage::Abstained);
        }
        let (action, guidance) = self
            .task
            .choices()
            .1
            .into_iter()
            .find(|(key, _)| *key == answer.action)?;
        Some(Triage::Accepted {
            action,
            guidance,
            sites: [1, 2],
        })
    }
}

pub struct Session {
    limit: u8,
    calls: u8,
    results: BTreeMap<Slice, Triage>,
}
impl Session {
    pub fn new(limit: u8) -> Self {
        Self {
            limit: limit.min(8),
            calls: 0,
            results: BTreeMap::new(),
        }
    }
    pub fn calls(&self) -> u8 {
        self.calls
    }

    pub fn route(&mut self, slice: Slice, send: impl FnOnce(Vec<u8>) -> Option<Vec<u8>>) -> Triage {
        if let Some(result) = self.results.get(&slice) {
            return *result;
        }
        if self.calls >= self.limit {
            return Triage::Budget;
        }
        self.calls += 1;
        let result = send(slice.request())
            .and_then(|bytes| slice.validate(&bytes))
            .unwrap_or(Triage::Unavailable);
        self.results.insert(slice, result);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_or_unbounded_completions() {
        let slice = Slice {
            task: Task::Apple,
            cross_file: true,
            multiple_callers: false,
        };
        let response = json!({"content":r#"{"action":"trace","sites":[1,2]}"#,"stop_type":"eos","stop":true,"truncated":false,"tokens_predicted":17,"tokens_evaluated":90});
        assert!(matches!(
            slice.validate(response.to_string().as_bytes()),
            Some(Triage::Accepted { .. })
        ));
        for (field, bad) in [
            ("truncated", json!(true)),
            ("stop", json!(false)),
            ("stop_type", json!("limit")),
            ("tokens_predicted", json!(65)),
            ("tokens_evaluated", json!(769)),
        ] {
            let mut invalid = response.clone();
            invalid[field] = bad;
            assert!(slice.validate(invalid.to_string().as_bytes()).is_none());
        }
    }
}
