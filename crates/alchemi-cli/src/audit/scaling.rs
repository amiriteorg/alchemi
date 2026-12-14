//! Generate bounded workloads locally. The containers get arguments and order only.
use super::{
    execute::{Call, Reply, matches_value},
    spec::Contract,
};
use crate::sandbox::Runner;
use alchemi_core::{
    audit::{Case, Status},
    scaling::{Input, LEVELS, Measurement, RUNS, Reason, Run, SAMPLES, Scaling, WARMUPS},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn validate(case: &Case<Value>, config: &Scaling<Value>) -> Result<()> {
    let [small, medium, large] = config.sizes;
    ensure!(
        small > 0 && small < medium && medium < large && large <= 32768,
        "scaling sizes must increase from 1 to at most 32768"
    );
    ensure!(
        config.max_growth.is_some() || config.max_p95_ms.is_some(),
        "scaling needs a growth or p95 budget"
    );
    for limit in [config.max_growth, config.max_p95_ms].into_iter().flatten() {
        ensure!(
            limit.is_finite() && limit > 0.0,
            "scaling budgets must be positive"
        );
    }
    let seed = case
        .args
        .get(config.argument)
        .ok_or_else(|| anyhow::anyhow!("scaling argument absent"))?;
    match config.input {
        Input::Size => ensure!(
            seed.is_u64(),
            "size requires a nonnegative integer argument"
        ),
        Input::Range => ensure!(seed.is_array(), "range requires an array argument"),
        Input::Cycle => {
            let items = seed
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| anyhow::anyhow!("cycle requires a nonempty array"))?;
            ensure!(
                serde_json::to_vec(seed)?
                    .len()
                    .saturating_mul(large.div_ceil(items.len()))
                    <= 1024 * 1024,
                "cycle input would exceed 1 MiB"
            );
        }
    }
    Ok(())
}

fn arguments(case: &Case<Value>, config: &Scaling<Value>, size: usize) -> Vec<Value> {
    let mut args = case.args.clone();
    args[config.argument] = match config.input {
        Input::Size => json!(size),
        Input::Range => Value::Array((0..size).map(Value::from).collect()),
        Input::Cycle => Value::Array(
            case.args[config.argument]
                .as_array()
                .expect("validated cycle")
                .iter()
                .cycle()
                .take(size)
                .cloned()
                .collect(),
        ),
    };
    args
}

// Each size runs first, middle and last equally often. Reverse the second pass.
fn schedule(reverse: bool) -> Vec<usize> {
    (0..SAMPLES + WARMUPS)
        .flat_map(|round| {
            (0..LEVELS).map(move |slot| {
                let level = (round + slot) % LEVELS;
                if reverse { LEVELS - 1 - level } else { level }
            })
        })
        .collect()
}

pub(super) fn measure(
    spec: &Contract,
    case: &Case<Value>,
    config: &Scaling<Value>,
    files: &BTreeMap<&str, &str>,
    runner: &Runner,
) -> Measurement {
    let [result] = measure_sides(spec, case, config, [files], runner);
    result
}

// Reverse project order as well as workload order on the second pass.
// Each request contains files from just one side of the comparison.
pub(super) fn measure_sides<const N: usize>(
    spec: &Contract,
    case: &Case<Value>,
    config: &Scaling<Value>,
    sides: [&BTreeMap<&str, &str>; N],
    runner: &Runner,
) -> [Measurement; N] {
    let mut results = std::array::from_fn(|_| Measurement::new(config));
    let inputs = config.sizes.map(|size| arguments(case, config, size));
    for trial in 0..RUNS {
        let order = schedule(trial == 1);
        for slot in 0..N {
            let index = if trial == 0 { slot } else { N - 1 - slot };
            let result = &mut results[index];
            if result.runs.len() != trial {
                continue;
            }
            let files = sides[index];
            let request = json!({"files":files,"module":case.module,"export":case.export,
            "checkInputs":case.preserve_args,"batches":inputs,"order":order,"samples":order.len()});
            let reply = match Call::new(spec, request).and_then(|call| call.run(runner)) {
                Ok(Some(bytes)) => serde_json::from_slice::<Reply>(&bytes).ok(),
                Ok(None) => {
                    result.reason = Reason::CallFailed;
                    result.status = Status::Failed;
                    continue;
                }
                Err(_) => None,
            };
            let Some(reply) =
                reply.filter(|r| r.valid(order.len(), case.preserve_args.then_some(case)))
            else {
                continue;
            };
            let mut times = [[0.0; SAMPLES]; LEVELS];
            for (i, &level) in order.iter().enumerate() {
                let size = config.sizes[level];
                if reply
                    .changed_args
                    .as_ref()
                    .is_some_and(|rows| !rows[i].is_empty())
                    && !result.mutated_sizes.contains(&size)
                {
                    result.mutated_sizes.push(size);
                }
                if !matches_value(&reply.values[i], &config.expected[level])
                    && !result.mismatch_sizes.contains(&size)
                {
                    result.mismatch_sizes.push(size);
                }
                let round = i / LEVELS;
                if round >= WARMUPS {
                    times[level][round - WARMUPS] = reply.durations[i];
                }
            }
            if !result.mismatch_sizes.is_empty() || !result.mutated_sizes.is_empty() {
                result.mutated_sizes.sort_unstable();
                result.mismatch_sizes.sort_unstable();
                continue;
            }
            let Some(run) = Run::from_samples(config.sizes, times) else {
                continue;
            };
            result.runs.push(run);
        }
    }
    for result in &mut results {
        result.assess();
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_schedules_balance_every_position() {
        for reverse in [true, false] {
            let order = schedule(reverse);
            for slot in 0..LEVELS {
                for level in 0..LEVELS {
                    assert_eq!(
                        order
                            .iter()
                            .skip(LEVELS * WARMUPS + slot)
                            .step_by(LEVELS)
                            .filter(|&&n| n == level)
                            .count(),
                        SAMPLES / LEVELS
                    );
                }
            }
        }
    }
}
