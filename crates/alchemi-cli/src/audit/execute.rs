use super::{browser, spec::Contract};
use crate::sandbox::Runner;
use alchemi_core::audit::{Case, Check, Claim, InputCheck, Observation, Runtime, Status};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub type Files = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Reply {
    pub(super) changed_args: Option<Vec<Vec<usize>>>,
    pub(super) values: Vec<Value>,
    pub(super) durations: Vec<f64>,
}

impl Reply {
    pub(super) fn valid(&self, samples: usize, checked: Option<&Case<Value>>) -> bool {
        let inputs_valid = match (&self.changed_args, checked) {
            (None, None) => true,
            (Some(rows), Some(case)) => {
                rows.len() == samples
                    && rows.iter().all(|row| {
                        row.windows(2).all(|p| p[0] < p[1])
                            && row.iter().all(|&i| {
                                i > 0
                                    && case
                                        .args
                                        .get(i - 1)
                                        .is_some_and(|v| v.is_array() || v.is_object())
                            })
                    })
            }
            _ => false,
        };
        inputs_valid
            && self.values.len() == samples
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
        input_check: case.preserve_args.then_some(InputCheck {
            status: Status::Unverified,
            changed_args: vec![],
        }),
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
    let request = json!({"files":files,"module":case.module,"export":case.export,"args":case.args,"samples":samples,"checkInputs":case.preserve_args});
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
    let Some(reply) = reply
        .as_mut()
        .filter(|r| r.valid(samples, case.preserve_args.then_some(case)))
    else {
        result.evidence = unavailable.into();
        return result;
    };
    if let (Some(check), Some(rows)) = (&mut result.input_check, &reply.changed_args) {
        check.changed_args.extend(rows.iter().flatten());
        check.changed_args.sort_unstable();
        check.changed_args.dedup();
        check.status = if check.changed_args.is_empty() {
            Status::Passed
        } else {
            Status::Failed
        };
    }
    result.samples = samples;
    reply.durations.sort_by(f64::total_cmp);
    let median = reply.durations[samples / 2];
    result.median_ms = Some(median);
    let mismatch = reply
        .values
        .iter()
        .find(|value| !matches_value(value, &case.expect));
    result.output_mismatch = mismatch.is_some();
    if let Some(check) = &result.input_check
        && !check.changed_args.is_empty()
    {
        result.status = Status::Failed;
        let output = if result.output_mismatch {
            "differed"
        } else {
            "matched"
        };
        let args = match check.changed_args.as_slice() {
            [position] => format!("Argument {position}"),
            positions => format!(
                "Arguments {}",
                positions
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        result.evidence = format!(
            "{args} changed during the call. The output {output}. Work on a copy to preserve caller data."
        );
    } else if let Some(actual) = mismatch {
        result.status = Status::Failed;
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
                if obs.output_mismatch && !obs.mutated() {
                    if let Some(group) = req.generated.iter().find(|g| g.order(i + 1).is_some()) {
                        obs.evidence = format!(
                            "Result differs from the expected answer for case {}.",
                            group.invariant.case
                        );
                    } else if req.generated.iter().any(|g| g.invariant.case == i + 1) {
                        obs.evidence = "Original case differs from its expected answer.".into();
                    }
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
            invariants: req.generated.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_replies_require_a_complete_ordered_set_of_mutable_positions() {
        let case: Case<Value> = serde_json::from_value(json!({
            "module":"app.js","export":"go","args":[[],0,{}],"expect":1,"preserveArgs":true
        }))
        .unwrap();
        let reply = |rows: Value| {
            serde_json::from_value::<Reply>(json!({
                "values":[1,1],"durations":[1,1],"changedArgs":rows
            }))
            .unwrap()
        };
        assert!(reply(json!([[], [1, 3]])).valid(2, Some(&case)));
        assert!(!reply(json!([[], []])).valid(2, None));
        for rows in [
            Value::Null,
            json!([[]]),
            json!([[0], []]),
            json!([[3, 1], []]),
            json!([[2], []]),
            json!([[1, 1], []]),
            json!([[], [4]]),
        ] {
            assert!(!reply(rows).valid(2, Some(&case)));
        }
    }
}
