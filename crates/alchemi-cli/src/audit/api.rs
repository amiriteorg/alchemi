use super::execute::matches_value;
use crate::sandbox::Runner;
use alchemi_adapters::{openapi::unique_json, schema};
use alchemi_core::{
    api::{Expected, Method, Scenario, ScenarioResult, SchemaCheck, StepResult, Violation},
    audit::{Runtime, Status},
};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn validate(scenario: &Scenario<Value>) -> Result<()> {
    ensure!(
        (1..=8).contains(&scenario.steps.len()),
        "an API scenario requires 1–8 requests"
    );
    ensure!(
        serde_json::to_vec(scenario)?.len() <= 16384,
        "API scenario exceeds 16 KiB"
    );
    for step in &scenario.steps {
        let path = &step.path;
        ensure!(
            path.starts_with('/')
                && !path.starts_with("//")
                && path.len() <= 1024
                && path
                    .bytes()
                    .all(|c| c.is_ascii_graphic() && !matches!(c, b'#' | b'\\')),
            "expected a local API path beginning with one slash"
        );
        ensure!(
            step.method != Method::Get || step.json.is_none(),
            "GET cannot carry a request body"
        );
        let code = step.expect.code();
        ensure!((200..=599).contains(&code), "expected a final HTTP status");
        match &step.expect {
            Expected::Schema {
                schema: rule, json, ..
            } => {
                ensure!(
                    !matches!(code, 204 | 205 | 304),
                    "this status requires an empty body"
                );
                let normalized = schema::normalize(None, rule).map_err(anyhow::Error::msg)?;
                ensure!(
                    json.as_ref()
                        .is_none_or(|v| schema::check(&normalized, v).is_ok()),
                    schema::CONFLICT
                );
            }
            Expected::Json { .. } => ensure!(
                !matches!(code, 204 | 205 | 304),
                "this status requires an empty body"
            ),
            Expected::Empty { empty, .. } => {
                ensure!(*empty, "use empty true or supply expected JSON")
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Response {
    pub code: u16,
    pub media: String,
    pub body: Option<String>,
    ms: u32,
}

pub(super) fn json_type(media: &str) -> bool {
    let mime = media
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    mime == "application/json"
        || mime
            .strip_prefix("application/")
            .and_then(|sub| sub.strip_suffix("+json"))
            .is_some_and(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
            })
}

// Explicitly project request inputs. Never serialize the scenario or expected answers to Docker.
pub(super) fn inputs(s: &Scenario<Value>) -> Vec<Value> {
    s.steps
        .iter()
        .map(|step| {
            json!({
                "method": step.method,
                "path": step.path,
                "body": step.json.as_ref().map(Value::to_string)
            })
        })
        .collect()
}

fn request_data(s: &Scenario<Value>, files: &BTreeMap<&str, &str>) -> String {
    let requests = inputs(s);
    json!({"module": s.module, "export": s.export, "files": files, "requests": requests})
        .to_string()
}

fn decode(bytes: &[u8], count: usize) -> Option<Vec<Response>> {
    let replies: Vec<Response> = serde_json::from_slice(bytes).ok()?;
    (replies.len() == count
        && replies.iter().all(|r| {
            (200..=599).contains(&r.code)
                && r.ms <= 6000
                && r.body.as_ref().is_none_or(|b| b.len() <= 16384)
        }))
    .then_some(replies)
}

fn check(result: &mut StepResult, expected: &Expected<Value>, response: &Response) {
    result.actual_status = Some(response.code);
    result.elapsed_ms = Some(response.ms);
    if response.code != expected.code() {
        result.mismatches.push("status");
    }
    match expected {
        Expected::Empty { .. } => {
            if response.body.as_deref() != Some("") {
                result.mismatches.push("empty");
            }
        }
        Expected::Json { .. } | Expected::Schema { .. } => {
            if !json_type(&response.media) {
                result.mismatches.push("contentType");
            }
            let actual = response
                .body
                .as_deref()
                .and_then(|body| unique_json(body).ok());
            let exact = match expected {
                Expected::Json { json, .. } => Some(json),
                Expected::Schema {
                    schema: rule, json, ..
                } => {
                    let violation = match &actual {
                        Some(v) => schema::check(rule, v).err(),
                        None => Some(Violation {
                            rule: "invalidJson",
                            at: vec![],
                        }),
                    };
                    let status = if violation.is_some() {
                        result.mismatches.push("schema");
                        Status::Failed
                    } else {
                        Status::Passed
                    };
                    result.schema_check = Some(SchemaCheck {
                        exact: json.is_some(),
                        status,
                        violation,
                    });
                    json.as_ref()
                }
                Expected::Empty { .. } => unreachable!(),
            };
            if let Some(json) = exact
                && !actual.is_some_and(|v| matches_value(&v, json))
            {
                result.mismatches.push("json");
            }
        }
    }
    result.status = if result.mismatches.is_empty() {
        Status::Passed
    } else {
        Status::Failed
    };
}

pub(super) fn observe(
    runtime: Runtime,
    s: &Scenario<Value>,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> ScenarioResult {
    replay(runtime, s, files, runner).0
}

// Raw exchanges are host-only. A comparison needs them to distinguish
// different responses that both satisfy a permissive schema.
pub(super) fn replay(
    runtime: Runtime,
    s: &Scenario<Value>,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> (ScenarioResult, Vec<Response>) {
    let mut result = ScenarioResult {
        module: s.module.clone(),
        export: s.export.clone(),
        status: Status::Unverified,
        evidence: "Enable the local sandbox to run this API scenario.",
        steps: s
            .steps
            .iter()
            .map(|step| StepResult {
                method: step.method,
                status: Status::Unverified,
                expected_status: step.expect.code(),
                expects_json: !matches!(step.expect, Expected::Empty { .. }),
                schema_check: match &step.expect {
                    Expected::Schema { json, .. } => Some(SchemaCheck {
                        exact: json.is_some(),
                        status: Status::Unverified,
                        violation: None,
                    }),
                    _ => None,
                },
                actual_status: None,
                elapsed_ms: None,
                mismatches: vec![],
            })
            .collect(),
    };
    if !files.contains_key(s.module.as_str()) {
        result.evidence = "Handler module missing from the source snapshot.";
        return (result, vec![]);
    }
    let Some(runner) = runner else {
        return (result, vec![]);
    };
    let bytes = match runner.api(runtime, &request_data(s, files)) {
        Ok(bytes) => bytes,
        Err(message) => {
            result.evidence = message;
            return (result, vec![]);
        }
    };
    let Some(replies) = decode(&bytes, s.steps.len()) else {
        result.evidence = "The HTTP scenario returned incomplete or invalid evidence.";
        return (result, vec![]);
    };
    for ((step, observed), response) in s.steps.iter().zip(&mut result.steps).zip(&replies) {
        check(observed, &step.expect, response);
    }
    result.status = Status::combine(result.steps.iter().map(|step| step.status));
    result.evidence = if result.status == Status::Passed {
        "Every HTTP status and response body matched."
    } else {
        "The API response differed from the contract. Replay the requests in order."
    };
    (result, replies)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_inputs_cross_the_boundary_and_null_is_a_real_request_body() {
        let s:Scenario<Value>=serde_json::from_value(json!({
            "module":"app.mjs","export":"handler","steps":[
                {"method":"PUT","path":"/","json":null,"expect":{"status":201,"json":"PRIVATE_EXPECTATION"}},
                {"method":"GET","path":"/","expect":{"status":200,"json":null}},
                {"method":"GET","path":"/","expect":{"status":200,"schema":{"type":"string","const":"PRIVATE_SCHEMA"}}}
            ]
        })).unwrap();
        let data = request_data(&s, &BTreeMap::new());
        assert!(
            !data.contains("PRIVATE_")
                && !data.contains("schema")
                && !data.contains("201")
                && !data.contains("expect")
        );
        let v: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["requests"][0]["body"], "null");
        assert!(v["requests"][1]["body"].is_null());
        let serialized = serde_json::to_value(s).unwrap();
        assert_eq!(serialized["steps"][0].get("json"), Some(&Value::Null));
        assert!(serialized["steps"][1].get("json").is_none());
    }

    #[test]
    fn partial_or_malformed_responses_never_prove_a_scenario() {
        let reply = json!([{"code":200,"media":"application/json","body":"null","ms":1}]);
        assert!(decode(reply.to_string().as_bytes(), 2).is_none());
        for (field, val) in [
            ("code", json!(101)),
            ("code", json!(600)),
            ("ms", json!(6001)),
            ("body", json!("a".repeat(16385))),
            ("extra", json!(false)),
        ] {
            let mut bad = reply.clone();
            bad[0][field] = val;
            assert!(decode(bad.to_string().as_bytes(), 1).is_none());
        }
        assert!(json_type("Application/Problem+JSON; charset=UTF-8"));
        assert!(!json_type("text/plain"));
        assert!(!json_type("application/jsonp"));
        let mut step = StepResult {
            method: Method::Get,
            status: Status::Unverified,
            expected_status: 200,
            expects_json: true,
            schema_check: None,
            actual_status: None,
            elapsed_ms: None,
            mismatches: vec![],
        };
        let reply = Response {
            code: 500,
            media: "text/html".into(),
            body: Some("unavailable".into()),
            ms: 2,
        };
        check(
            &mut step,
            &Expected::Json {
                status: 200,
                json: Value::Null,
            },
            &reply,
        );
        assert_eq!(step.mismatches, ["status", "contentType", "json"]);
        assert!(!step.witnessed());
    }
}
