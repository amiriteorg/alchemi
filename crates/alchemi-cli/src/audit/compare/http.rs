//! Differential replay of ordered requests. Never serialize private observations.
use super::{Side, execute, inputs};
use crate::audit::api;
use alchemi_adapters::openapi::unique_json;
use alchemi_core::{
    api::{Expected, Scenario},
    audit::Status,
    compare::{HttpChange, HttpObservation, HttpState, HttpTrial, Outcome},
};
use anyhow::{Result, ensure};
use serde_json::Value;

struct Exchange {
    code: u16,
    json_media: bool,
    body: String,
    json: Option<Value>,
    passed: bool,
}

impl Exchange {
    fn difference(&self, other: &Self) -> HttpChange {
        if self.code != other.code {
            return HttpChange::Status;
        }
        if self.json_media != other.json_media {
            return HttpChange::ContentType;
        }
        match (&self.json, &other.json) {
            (Some(a), Some(b)) if execute::matches_value(a, b) => HttpChange::Same,
            (Some(Value::Object(a)), Some(Value::Object(b))) if a.keys().ne(b.keys()) => {
                if b.keys().all(|k| a.contains_key(k)) {
                    HttpChange::FieldsRemoved
                } else if a.keys().all(|k| b.contains_key(k)) {
                    HttpChange::FieldsAdded
                } else {
                    HttpChange::ObjectKeys
                }
            }
            (Some(Value::Array(a)), Some(Value::Array(b))) if a.len() > b.len() => {
                HttpChange::ShorterArray
            }
            (Some(Value::Array(a)), Some(Value::Array(b))) if a.len() < b.len() => {
                HttpChange::LongerArray
            }
            (Some(a), Some(b)) if std::mem::discriminant(a) != std::mem::discriminant(b) => {
                HttpChange::JsonType
            }
            (Some(_), Some(_)) => HttpChange::Value,
            _ if self.body == other.body => HttpChange::Same,
            _ => HttpChange::Body,
        }
    }
}

enum Replay {
    Stable(Vec<Exchange>),
    Unstable,
    Unavailable,
}

impl Replay {
    fn observe(&self, i: usize) -> HttpObservation {
        let state = match self {
            Self::Stable(rows) => {
                return HttpObservation {
                    state: if rows[i].passed {
                        HttpState::Passed
                    } else {
                        HttpState::Conflict
                    },
                    status: Some(rows[i].code),
                };
            }
            Self::Unstable => HttpState::Unstable,
            Self::Unavailable => HttpState::Unavailable,
        };
        HttpObservation {
            state,
            status: None,
        }
    }

    fn run(side: &Side, scenario: &Scenario<Value>) -> Result<Self> {
        let project = &side.project;
        let files = execute::runtime_files(&project.spec, &side.files)?;
        let once = || -> Option<Vec<Exchange>> {
            let (result, replies) = api::replay(
                project.spec.runtime,
                scenario,
                &files,
                project.runner.as_ref(),
            );
            if replies.len() != scenario.steps.len() {
                return None;
            }
            result
                .steps
                .into_iter()
                .zip(replies)
                .map(|(step, response)| {
                    let body = response.body?;
                    let json = unique_json(&body).ok();
                    if json.as_ref().is_some_and(|v| !inputs::representable(v)) {
                        return None;
                    }
                    Some(Exchange {
                        code: response.code,
                        json_media: step.expects_json && api::json_type(&response.media),
                        body,
                        json,
                        passed: step.status == Status::Passed,
                    })
                })
                .collect()
        };
        // One unstable exchange makes the whole stateful sequence unreliable.
        Ok(match (once(), once()) {
            (Some(a), Some(b))
                if a.iter()
                    .zip(&b)
                    .all(|(x, y)| x.passed == y.passed && x.difference(y) == HttpChange::Same) =>
            {
                Self::Stable(a)
            }
            (None, None) => Self::Unavailable,
            _ => Self::Unstable,
        })
    }
}

pub(super) fn compare(reference: &Side, candidate: &Side) -> Result<Vec<HttpTrial>> {
    let mut trials = Vec::new();
    for req in &reference.project.spec.requirements {
        for (index, scenario) in req.api.iter().enumerate() {
            let left = Replay::run(reference, scenario)?;
            let right = Replay::run(candidate, scenario)?;
            for (i, step) in scenario.steps.iter().enumerate() {
                let comparison = match (&left, &right) {
                    (Replay::Stable(a), Replay::Stable(b))
                        if a.iter().all(|x| x.passed)
                            && b.iter().all(|x| x.passed || x.code < 500) =>
                    {
                        Some(a[i].difference(&b[i]))
                    }
                    _ => None,
                };
                let result = match comparison {
                    None => Outcome::Inconclusive,
                    Some(HttpChange::Same) => Outcome::Matched,
                    Some(_) => Outcome::Changed,
                };
                ensure!(
                    reference.id != candidate.id || result != Outcome::Changed,
                    "identical snapshots returned different HTTP results"
                );
                trials.push(HttpTrial {
                    requirement_id: req.id.clone(),
                    scenario: index + 1,
                    step: i + 1,
                    module: scenario.module.clone(),
                    export: scenario.export.clone(),
                    method: step.method,
                    expected_status: step.expect.code(),
                    expects_json: !matches!(step.expect, Expected::Empty { .. }),
                    reference: left.observe(i),
                    candidate: right.observe(i),
                    comparison,
                    result,
                });
            }
        }
    }
    Ok(trials)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn report_only_the_direction_of_structural_changes() {
        let reply = |value: Value| Exchange {
            code: 200,
            json_media: true,
            body: value.to_string(),
            json: Some(value),
            passed: true,
        };
        let a = reply(json!({"a":1}));
        let b = reply(json!({"a":1,"b":2}));
        assert_eq!(a.difference(&b), HttpChange::FieldsAdded);
        assert_eq!(b.difference(&a), HttpChange::FieldsRemoved);
        assert_eq!(a.difference(&reply(json!({"b":1}))), HttpChange::ObjectKeys);
        let x = reply(json!([1]));
        let y = reply(json!([1, 2]));
        assert_eq!(x.difference(&y), HttpChange::LongerArray);
        assert_eq!(y.difference(&x), HttpChange::ShorterArray);
        assert_eq!(x.difference(&a), HttpChange::JsonType);
        assert_eq!(x.difference(&reply(json!([1.0]))), HttpChange::Same);
    }
}
