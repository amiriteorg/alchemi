use super::{browser, spec::Contract};
use crate::sandbox::Runner;
use alchemi_core::audit::{Case, Check, Claim, Observation, Runtime, Status};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub type Files = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reply {
    pub(super) values: Vec<Value>,
    pub(super) durations: Vec<f64>,
}

impl Reply {
    pub(super) fn valid(&self, samples: usize) -> bool {
        self.values.len() == samples
            && self.durations.len() == samples
            && self
                .durations
                .iter()
                .all(|n| n.is_finite() && *n >= 0.0 && *n <= 10000.0)
    }
}

pub(super) fn matches_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| matches_value(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, x)| b.get(k).is_some_and(|y| matches_value(x, y)))
        }
        (Value::Number(x), Value::Number(y)) if x.is_f64() || y.is_f64() => {
            let (x_raw, y_raw) = (x.as_f64(), y.as_f64());
            x_raw == y_raw
                && (x.is_f64() && y.is_f64() || x_raw.is_some_and(|v| v.abs() < 9007199254740992.0))
        }
        _ => a == b,
    }
}

fn observe(
    runtime: Runtime,
    case: &Case<Value>,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> Observation {
    let mut result = Observation {
        module: case.module.clone(),
        export: case.export.clone(),
        status: Status::Unverified,
        evidence: String::new(),
        samples: 0,
        median_ms: None,
        max_median_ms: case.max_median_ms,
        scaling: None,
        output_mismatch: false,
    };
    if !files.contains_key(case.module.as_str()) {
        result.evidence =
            "Module absent from the source snapshot. Check its path and ignore rules.".into();
        return result;
    }
    let Some(runner) = runner else {
        result.evidence = "Enable the local sandbox to run this example.".into();
        return result;
    };
    let samples = if case.max_median_ms.is_some() { 5 } else { 1 };
    let request = json!({"files":files,"module":case.module,"export":case.export,"args":case.args,"samples":samples});
    let unavailable = "No valid evidence. Check the image, socket, time limit and result size.";
    let mut reply = match runner.example(runtime, &request.to_string()) {
        Ok(Some(bytes)) => serde_json::from_slice::<Reply>(&bytes).ok(),
        Ok(None) => {
            result.status = Status::Failed;
            result.evidence =
                "Import, call or JSON conversion failed. Check dependencies and the signature."
                    .into();
            return result;
        }
        Err(_) => None,
    };
    let Some(reply) = reply.as_mut().filter(|r| r.valid(samples)) else {
        result.evidence = unavailable.into();
        return result;
    };
    result.samples = samples;
    reply.durations.sort_by(f64::total_cmp);
    let median = reply.durations[samples / 2];
    result.median_ms = Some(median);
    if let Some(actual) = reply
        .values
        .iter()
        .find(|value| !matches_value(value, &case.expect))
    {
        result.status = Status::Failed;
        result.output_mismatch = true;
        result.evidence = match (&case.expect, actual) {
            (Value::Number(a),Value::Number(b))=>format!("Expected {a}, received {b}. Check the boundary and reproduce this result."),
            _=>"The returned JSON differs from the expected result. Check the returned type and fields.".into(),
        };
    } else if let Some(limit) = case.max_median_ms
        && median > limit
    {
        result.status = Status::Failed;
        result.evidence = format!(
            "Median {median:.3} ms exceeds {limit} ms. Profile this call with the same input."
        );
    } else if let Some(config) = &case.scaling {
        let scale = super::scaling::measure(runtime, case, config, files, runner);
        result.status = scale.status;
        result.output_mismatch = !scale.mismatch_sizes.is_empty();
        result.evidence = scale.evidence();
        result.scaling = Some(scale);
    } else {
        result.status = Status::Passed;
        result.evidence = "All returned values matched the expected JSON.".into();
    }
    result
}

pub(super) fn checks(
    spec: &Contract,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> Result<Vec<Check>> {
    let mut checks = vec![];
    if let Some(policy) = spec.node_tests {
        checks.push(super::suite::node(policy.min_tests, files, runner));
    }
    if let Some(framework) = spec.python_tests {
        checks.push(super::suite::check(framework, files, runner));
    }
    if let Some(manifest) = files.get("package.json") {
        let package: Value = serde_json::from_str(manifest)
            .map_err(|_| anyhow::anyhow!("invalid root package.json"))?;
        let data = runner.map(|_| serde_json::to_string(&files)).transpose()?;
        for name in ["build", "typecheck", "test"] {
            let Some(script) = package["scripts"].get(name) else {
                continue;
            };
            let (status, evidence) = if script.as_str().is_none_or(|s| s.trim().is_empty()) {
                (Status::Failed, "The declared script is empty or invalid.")
            } else if matches!(
                script.as_str().map(str::trim),
                Some("true" | "exit 0" | ":")
            ) {
                (
                    Status::Unverified,
                    "This script only signals success. Replace it with a real check.",
                )
            } else if let (Some(runner), Some(data)) = (runner, &data) {
                match runner.npm(data, name) {
                    Ok(true) => (
                        Status::Passed,
                        "The declared npm script exited successfully.",
                    ),
                    Ok(false) => (
                        Status::Failed,
                        "The npm script failed in a fresh offline container. Reproduce with the pinned image.",
                    ),
                    Err(_) => (
                        Status::Unverified,
                        "Check the Docker engine, image and stage deadline.",
                    ),
                }
            } else {
                (
                    Status::Unverified,
                    "Enable the local sandbox to run this script.",
                )
            };
            checks.push(Check {
                name,
                suite: None,
                status,
                evidence,
            });
        }
    }
    Ok(checks)
}

fn select<'a>(
    spec: &Contract,
    all: &'a Files,
    bounded: bool,
) -> Result<BTreeMap<&'a str, &'a str>> {
    let selected: BTreeMap<_, _> = all
        .iter()
        .filter(|(path, _)| {
            !path.split('/').any(|p| p.starts_with('.'))
                && path.ends_with(".py") == (spec.runtime == Runtime::Python)
        })
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    if bounded {
        ensure!(
            selected.len() <= 1000
                && selected
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>()
                    <= 8 * 1024 * 1024,
            "sandbox limit exceeded (1000 files or 8 MiB)"
        );
    }
    Ok(selected)
}

pub(super) fn runtime_files<'a>(
    spec: &Contract,
    all: &'a Files,
) -> Result<BTreeMap<&'a str, &'a str>> {
    Ok(select(spec, all, true)?
        .into_iter()
        .filter(|(k, _)| !browser::asset(k))
        .collect())
}

pub fn run(
    spec: &Contract,
    all: &Files,
    runner: Option<&Runner>,
    issues: &mut Vec<alchemi_core::audit::Issue>,
) -> Result<(Vec<Check>, Vec<Claim>)> {
    let selected = select(spec, all, runner.is_some())?;
    let assets = selected
        .iter()
        .filter(|(k, _)| browser::available(k))
        .map(|(&k, &v)| (k, v))
        .collect();
    let mut files = selected;
    files.retain(|k, _| !browser::asset(k));
    let checks = checks(spec, &files, runner)?;
    let mut requirements = vec![];
    for req in &spec.requirements {
        let cases: Vec<_> = req
            .cases
            .iter()
            .enumerate()
            .map(|(i, case)| {
                let mut obs = observe(spec.runtime, case, &files, runner);
                if let Some(cell) = req.table.as_ref().and_then(|t| t.coverage.cell(i + 1))
                    && obs.output_mismatch
                {
                    obs.evidence = format!(
                        "Result differs from decision row {} at input positions {:?}.",
                        cell.row, cell.positions
                    );
                }
                obs
            })
            .collect();
        let journeys: Vec<_> = req
            .journeys
            .iter()
            .enumerate()
            .map(|(index, journey)| {
                browser::observe(journey, &assets, runner, &req.id, index + 1, issues)
            })
            .collect();
        let api: Vec<_> = req
            .api
            .iter()
            .map(|scenario| super::api::observe(spec.runtime, scenario, &files, runner))
            .collect();
        requirements.push(Claim {
            table: req.table.as_ref().map(|t| t.coverage.clone()),
            id: req.id.clone(),
            title: req.title.clone(),
            status: Status::combine(
                cases
                    .iter()
                    .map(|case| case.status)
                    .chain(journeys.iter().map(|j| j.status))
                    .chain(api.iter().map(|s| s.status)),
            ),
            journeys,
            api,
            cases,
        });
    }
    Ok((checks, requirements))
}
