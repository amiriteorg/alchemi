//! Deterministic, bounded, one-edit neighbors. Never generate executable expressions.
use super::spec::Contract;
use alchemi_core::{
    audit::Case,
    compare::{Change, Variation},
};
use serde_json::Value;
use std::collections::BTreeSet;

pub struct Input<'a> {
    pub requirement: &'a str,
    pub index: usize,
    pub seed: &'a Case<Value>,
    pub args: Vec<Value>,
    pub variation: Option<Variation>,
}

// Reject magnitudes that could round distinct integers to the same runtime value.
pub fn representable(value: &Value) -> bool {
    match value {
        Value::Array(a) => a.iter().all(representable),
        Value::Object(o) => o.values().all(representable),
        Value::Number(n) => n
            .as_f64()
            .is_some_and(|x| x.abs() < 9_007_199_254_740_992.0),
        _ => true,
    }
}

fn edits(v: &Value) -> Vec<(Change, Value)> {
    use Change::*;
    let mut changes = vec![];
    match v {
        Value::Bool(b) => changes.push((Toggle, Value::Bool(!b))),
        Value::Number(n) => {
            const MAX: i64 = 9_007_199_254_740_991;
            if let Some(i) = n.as_i64().filter(|i| (-MAX..=MAX).contains(i)) {
                if i < MAX {
                    changes.push((Increment, (i + 1).into()));
                }
                if i > -MAX {
                    changes.push((Decrement, (i - 1).into()));
                }
                changes.push((Zero, 0.into()));
            }
        }
        Value::String(s) if !s.is_empty() => {
            let mut short = s.clone();
            if let Some(last) = short.pop() {
                changes.push((Shorten, short.into()));
                changes.push((Extend, format!("{s}{last}").into()));
                changes.push((Empty, "".into()));
            }
        }
        Value::Array(a) if !a.is_empty() => {
            let mut items = a.clone();
            let last = items.pop().unwrap();
            changes.push((Shorten, items.into()));
            let mut items = a.clone();
            items.push(last);
            changes.push((Extend, items.into()));
            changes.push((Empty, Value::Array(vec![])));
            changes.push((Reverse, Value::Array(a.iter().rev().cloned().collect())));
        }
        _ => {}
    }
    changes
}

// Traverse by position. Pointers stay on the host and never enter report text.
fn visit(v: &Value, path: &str, depth: usize, slots: &mut Vec<(String, usize)>) {
    if depth > 4 || slots.len() >= 16 {
        return;
    }
    slots.push((path.to_owned(), depth));
    match v {
        Value::Array(a) => {
            for (i, child) in a.iter().take(16).enumerate() {
                visit(child, &format!("{path}/{i}"), depth + 1, slots);
            }
        }
        Value::Object(o) => {
            for (key, child) in o.iter().take(16) {
                let key = key.replace('~', "~0").replace('/', "~1");
                visit(child, &format!("{path}/{key}"), depth + 1, slots);
            }
        }
        _ => {}
    }
}

pub fn sample(spec: &Contract, limit: u8) -> Vec<Input<'_>> {
    let mut calls = vec![];
    // A previous output-only sample cannot establish input preservation.
    let mut seen = BTreeSet::new();
    let mut pools = vec![];
    for req in &spec.requirements {
        for (i, seed) in req.cases.iter().enumerate() {
            let args = seed.args.clone();
            seen.insert((
                &seed.module,
                &seed.export,
                seed.preserve_args,
                Value::Array(args.clone()).to_string(),
            ));
            calls.push(Input {
                requirement: &req.id,
                index: i + 1,
                seed,
                args,
                variation: None,
            });
        }
    }
    if limit == 0 {
        return calls;
    }
    for call in &calls {
        // A rejection is an explicit invalid input. It cannot supply a JSON
        // answer for exporting neighboring examples.
        if call.seed.expect_error.is_some() {
            continue;
        }
        let mut pool = vec![];
        let mut local = BTreeSet::new();
        let seed = call.seed;
        let mut slots = vec![];
        for (i, v) in seed.args.iter().take(16).enumerate() {
            visit(v, &format!("/{i}"), 0, &mut slots);
        }
        let base = Value::Array(seed.args.clone());
        'slots: for (path, depth) in slots {
            let argument = path.split('/').nth(1).unwrap().parse::<usize>().unwrap() + 1;
            for (change, replacement) in edits(base.pointer(&path).unwrap()) {
                let mut next = base.clone();
                *next.pointer_mut(&path).unwrap() = replacement;
                let key = next.to_string();
                if key.len() > 16384
                    || seen.contains(&(&seed.module, &seed.export, seed.preserve_args, key.clone()))
                    || !local.insert(key)
                {
                    continue;
                }
                let Value::Array(args) = next else {
                    unreachable!()
                };
                pool.push(Input {
                    requirement: call.requirement,
                    index: call.index,
                    seed,
                    args,
                    variation: Some(Variation {
                        argument,
                        depth,
                        change,
                    }),
                });
                if pool.len() == usize::from(limit) {
                    break 'slots;
                }
            }
        }
        pools.push(pool.into_iter());
    }
    // Cycle through all examples before spending the budget on a second variation.
    let stop = calls.len() + usize::from(limit);
    while calls.len() < stop {
        let start = calls.len();
        for pool in &mut pools {
            if let Some(probe) = pool.find(|p| {
                seen.insert((
                    &p.seed.module,
                    &p.seed.export,
                    p.seed.preserve_args,
                    Value::Array(p.args.clone()).to_string(),
                ))
            }) {
                calls.push(probe);
            }
            if calls.len() == stop {
                break;
            }
        }
        if calls.len() == start {
            break;
        }
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn avoid_rounded_numbers_in_nested_json() {
        assert!(representable(
            &json!({"n": [9_007_199_254_740_991i64, null, 0.125]})
        ));
        assert!(!representable(&json!([{"n": -9_007_199_254_740_992i64}])));
    }

    #[test]
    fn output_only_seeds_cannot_consume_guarded_comparisons() {
        let spec: Contract = serde_json::from_value(json!({
            "version":1,"requirements":[{"id":"R","title":"Queue","cases":[
                {"module":"a.js","export":"f","args":[[1]],"expect":1},
                {"module":"a.js","export":"f","args":[[1,2]],"expect":1,"preserveArgs":true}
            ]}]
        }))
        .unwrap();
        assert!(
            sample(&spec, 2)
                .iter()
                .any(|c| c.seed.preserve_args && c.args == vec![json!([1])])
        );
    }

    #[test]
    fn bounded_neighbors_preserve_seeds_and_edit_one_value() {
        let spec: Contract = serde_json::from_value(json!({
            "version":1,"requirements":[{"id":"R","title":"Edge","cases":[
                {"module":"a.js","export":"f","args":[{"k/~":9}],"expect":null},
                {"module":"a.js","export":"f","args":[{"k/~":11}],"expect":null},
                {"module":"a.js","export":"g","args":[true,"Æ🪶",[2,3]],"expect":null}
            ]}]
        }))
        .unwrap();
        assert_eq!(sample(&spec, 0).len(), 3);
        let all = sample(&spec, 16);
        assert!(all[..3].iter().all(|c| c.variation.is_none()));
        assert_eq!(all[3].args[0], json!({"k/~":10}));
        assert_eq!(all[3].variation.unwrap().depth, 1);
        assert_eq!(all[4].args[0], json!({"k/~":12}));
        assert_eq!(all[5].args[0], false);
        assert!(
            all.iter()
                .any(|c| c.args == vec![json!(true), json!("Æ"), json!([2, 3])])
        );
        assert!(
            all.iter()
                .any(|c| c.args == vec![json!(true), json!("Æ🪶"), json!([3, 2])])
        );
        let keys: BTreeSet<_> = all
            .iter()
            .map(|c| serde_json::to_string(&c.args).unwrap())
            .collect();
        assert_eq!(keys.len(), all.len());
        for n in 1..=16 {
            let subset = sample(&spec, n);
            assert!(subset.len() <= 3 + n as usize);
            assert!(subset.iter().zip(&all).all(|(a, b)| a.args == b.args));
        }
    }
}
