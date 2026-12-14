use super::{browser, spec::Contract};
use crate::sandbox::Runner;
use alchemi_core::audit::{
    Case, Check, Claim, ErrorCheck, ErrorClass, InputCheck, Observation, Runtime, Status,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub type Files = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Reply {
    #[serde(default, deserialize_with = "present_error")]
    pub(super) raised: Option<ErrorClass>,
    pub(super) changed_args: Option<Vec<Vec<usize>>>,
    pub(super) values: Vec<Value>,
    pub(super) durations: Vec<f64>,
}

fn present_error<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ErrorClass>, D::Error> {
    ErrorClass::deserialize(d).map(Some)
}

impl Reply {
    pub(super) fn valid(&self, samples: usize, checked: Option<&Case<Value>>) -> bool {
        self.raised.is_none() && self.valid_samples(samples, checked)
    }

    pub(super) fn valid_call(&self, samples: usize, runtime: Runtime, case: &Case<Value>) -> bool {
        self.raised
            .is_none_or(|e| samples == 1 && (e == ErrorClass::Other || e.supported(runtime)))
            && self.valid_samples(samples, case.preserve_args.then_some(case))
    }

    fn valid_samples(&self, samples: usize, checked: Option<&Case<Value>>) -> bool {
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
            && self.values.len() + usize::from(self.raised.is_some()) == samples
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

// Function calls share the same bindings across audits, comparisons and probes.
// The receipt distinguishes a supporting guest from one that ignored the map.
pub(super) struct Call {
    runtime: Runtime,
    data: String,
    receipt: Option<String>,
}

impl Call {
    pub(super) fn new(spec: &Contract, mut request: Value) -> Result<Self> {
        let receipt = if spec.node_imports.is_empty() {
            None
        } else {
            ensure!(
                spec.node_imports
                    .values()
                    .all(|path| request["files"].get(path).is_some_and(Value::is_string)),
                "nodeImports target absent from source snapshot"
            );
            request["nodeImports"] = json!(spec.node_imports);
            let digest = alchemi_core::strengthen::digest(&request["nodeImports"].to_string());
            Some(format!("node-imports/v1:{digest}\n"))
        };
        Ok(Self {
            runtime: spec.runtime,
            data: request.to_string(),
            receipt,
        })
    }

    pub(super) fn run(&self, runner: &Runner) -> Result<Option<Vec<u8>>> {
        runner
            .example(self.runtime, &self.data)?
            .map(|bytes| self.decode(bytes))
            .transpose()
    }

    fn decode(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        match &self.receipt {
            None => Ok(bytes),
            Some(prefix) => bytes
                .strip_prefix(prefix.as_bytes())
                .map(<[u8]>::to_vec)
                .context("missing Node import receipt"),
        }
    }
}

pub(super) fn observe(
    spec: &Contract,
    case: &Case<Value>,
    files: &BTreeMap<&str, &str>,
    runner: Option<&Runner>,
) -> Observation {
    let runtime = spec.runtime;
    let mut result = Observation {
        error_check: case.expect_error.map(|expected| ErrorCheck {
            expected,
            observed: None,
        }),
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
    let Ok(call) = Call::new(spec, request) else {
        result.evidence = "A nodeImports target is absent from the source snapshot. Check paths and ignore rules.".into();
        return result;
    };
    let mut reply = match call.run(runner) {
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
        .filter(|r| r.valid_call(samples, runtime, case))
    else {
        result.evidence = unavailable.into();
        return result;
    };
    if reply.raised.is_some() && case.expect_error.is_none() {
        result.status = Status::Failed;
        result.evidence = "The call raised an exception before returning JSON.".into();
        return result;
    }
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
    if let Some(check) = &mut result.error_check {
        let observed = reply.raised.map_or("returned", ErrorClass::label);
        check.observed = Some(observed);
        result.output_mismatch = reply.raised != Some(check.expected);
        let expected = check.expected.label();
        result.evidence = match reply.raised {
            None => format!(
                "Expected {expected}, but the call returned a value. Check the validation boundary."
            ),
            Some(ErrorClass::Other) => {
                format!("Expected {expected}, but the call raised a different error.")
            }
            Some(_) if result.output_mismatch => {
                format!("Expected {expected}, but the call raised {observed}.")
            }
            Some(_) => format!("The call raised {expected} as required."),
        };
        result.status = if result.output_mismatch || result.mutated() {
            Status::Failed
        } else {
            Status::Passed
        };
        if result.mutated() {
            result
                .evidence
                .push_str(" The call also changed caller data.");
        }
        return result;
    }
    let Some(expected) = &case.expect else {
        return result;
    };
    let mismatch = reply
        .values
        .iter()
        .find(|value| !matches_value(value, expected));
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
        result.evidence = match (expected, actual) {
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
        let scale = super::scaling::measure(spec, case, config, files, runner);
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
        let mut npm = files.clone();
        if let Some(extra) = runner.and_then(|r| r.workspace.as_ref()) {
            for (name, body) in extra {
                ensure!(
                    npm.insert(name, body).is_none_or(|old| old == body),
                    "conflicting workspace input"
                );
            }
            bounded_inputs(&npm)?;
        }
        let data = runner.map(|_| serde_json::to_string(&npm)).transpose()?;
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

pub(super) fn select<'a>(
    spec: &Contract,
    all: &'a Files,
    bounded: bool,
) -> Result<BTreeMap<&'a str, &'a str>> {
    select_runtime(spec.runtime, all, bounded)
}

pub(super) fn select_runtime(
    runtime: Runtime,
    all: &Files,
    bounded: bool,
) -> Result<BTreeMap<&str, &str>> {
    let selected: BTreeMap<_, _> = all
        .iter()
        .filter(|(path, _)| {
            !path.split('/').any(|p| p.starts_with('.'))
                && path.ends_with(".py") == (runtime == Runtime::Python)
        })
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    if bounded {
        bounded_inputs(&selected)?;
    }
    Ok(selected)
}

pub(super) fn bounded_inputs(selected: &BTreeMap<&str, &str>) -> Result<()> {
    ensure!(
        selected.len() <= 1000
            && selected
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>()
                <= 8 * 1024 * 1024,
        "sandbox limit exceeded (1000 files or 8 MiB)"
    );
    Ok(())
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
                let mut obs = observe(spec, case, &files, runner);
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
    fn node_imports_require_the_guest_to_acknowledge_the_exact_mapping() {
        let mut spec: Contract = serde_json::from_value(json!({
            "version":1,"requirements":[], "nodeImports":{"@shop/math":"math.js"}
        }))
        .unwrap();
        let data = json!({"files":{"math.js":"","alt.js":""}});
        let call = Call::new(&spec, data.clone()).unwrap();
        assert!(call.decode(b"{}".to_vec()).is_err());
        let reply = format!("{}{{}}", call.receipt.as_ref().unwrap()).into_bytes();
        assert_eq!(call.decode(reply.clone()).unwrap(), b"{}");
        spec.node_imports
            .insert("@shop/math".into(), "alt.js".into());
        assert!(
            Call::new(&spec, data.clone())
                .unwrap()
                .decode(reply)
                .is_err()
        );
        spec.node_imports.clear();
        let ordinary = Call::new(&spec, data.clone()).unwrap();
        assert_eq!(ordinary.data, data.to_string());
        assert_eq!(ordinary.decode(b"{}".to_vec()).unwrap(), b"{}");
    }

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
