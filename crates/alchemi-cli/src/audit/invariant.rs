//! Derive concrete examples on the host from independent answers. No project
//! output, rule metadata or generated source is needed to prepare a call.
use super::{spec::Contract, table::literal};
use alchemi_core::{
    audit::Case,
    invariant::{Coverage, Invariant, Rule},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

// Enumerate distinct arrangements in original position order. At each depth
// only the first unused copy of a value can be selected. Stop at the budget.
fn permutations(
    pattern: &[usize],
    prefix: &mut Vec<usize>,
    orders: &mut Vec<Vec<usize>>,
    limit: usize,
) -> Result<()> {
    if prefix.len() == pattern.len() {
        if !prefix.iter().copied().eq(1..=pattern.len()) {
            ensure!(
                orders.len() < limit,
                "permutations exceed the remaining audit slots"
            );
            orders.push(prefix.clone());
        }
        return Ok(());
    }
    let mut seen = Vec::new();
    for (i, &group) in pattern.iter().enumerate() {
        if prefix.contains(&(i + 1)) || seen.contains(&group) {
            continue;
        }
        seen.push(group);
        prefix.push(i + 1);
        permutations(pattern, prefix, orders, limit)?;
        prefix.pop();
    }
    Ok(())
}

fn derive(
    seed: &Case<Value>,
    invariant: Invariant,
    first_case: usize,
    limit: usize,
) -> Result<Coverage> {
    use Rule::*;
    ensure!(seed.scaling.is_none(), "select an unscaled case");
    ensure!(seed.args.len() <= 16, "at most 16 arguments per invariant");
    seed.args.iter().try_for_each(literal)?;
    literal(
        seed.expect
            .as_ref()
            .context("invariants require a return value")?,
    )?;
    let items = match invariant.rule {
        Swap(_) => &seed.args,
        Permutations(n) | DuplicateEach(n) | Reverse(n) => n
            .checked_sub(1)
            .and_then(|i| seed.args.get(i))
            .and_then(Value::as_array)
            .context("expected an array argument")?,
    };
    let len = items.len();
    ensure!((1..=16).contains(&len), "expected 1–16 entries");
    let pattern: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, x)| items[..i].iter().position(|v| v == x).unwrap_or(i) + 1)
        .collect();
    let mut order: Vec<_> = (1..=len).collect();
    let mut orders = vec![];
    match invariant.rule {
        Permutations(_) => permutations(&pattern, &mut vec![], &mut orders, limit)?,
        DuplicateEach(_) => {
            for i in 0..len {
                if i > 0 && pattern[i] == pattern[i - 1] {
                    continue;
                }
                let mut next = order.clone();
                next.insert(i + 1, i + 1);
                orders.push(next);
            }
        }
        Reverse(_) => {
            if !pattern.iter().eq(pattern.iter().rev()) {
                order.reverse();
                orders.push(order);
            }
        }
        Swap([a, b]) => {
            ensure!(
                a > 0 && a < b && b <= len,
                "expected two increasing argument positions"
            );
            if pattern[a - 1] != pattern[b - 1] {
                order.swap(a - 1, b - 1);
                orders.push(order);
            }
        }
    }
    ensure!(!orders.is_empty(), "invariant produces no different input");
    ensure!(
        orders.len() <= limit,
        "invariants exceed the remaining audit slots"
    );
    Ok(Coverage {
        invariant,
        first_case,
        pattern,
        orders,
    })
}

fn transformed(seed: &Case<Value>, rule: Rule, order: &[usize]) -> Vec<Value> {
    let arrange = |items: &[Value]| order.iter().map(|&i| items[i - 1].clone()).collect();
    match rule {
        Rule::Swap(_) => arrange(&seed.args),
        Rule::Permutations(n) | Rule::Reverse(n) | Rule::DuplicateEach(n) => {
            let mut args = seed.args.clone();
            if let Value::Array(values) = &mut args[n - 1] {
                *values = arrange(values);
            }
            args
        }
    }
}

pub(super) fn expand(contract: &mut Contract) -> Result<()> {
    let mut left =
        32usize.saturating_sub(contract.requirements.iter().map(|r| r.cases.len()).sum());
    for r in &mut contract.requirements {
        // An independent example can legitimately cover the same input.
        // Comparison exports fold checklist rows into the explicit cases.
        let first_generated = r.cases.len();
        let explicit = r
            .table
            .as_ref()
            .map_or(r.cases.len(), |t| t.coverage.first_case - 1);
        for (i, &invariant) in r.invariants.iter().enumerate() {
            ensure!(
                (1..=explicit).contains(&invariant.case),
                "{} invariant {} requires an explicit case",
                r.id,
                i + 1
            );
            let seed = &r.cases[invariant.case - 1];
            let coverage = derive(seed, invariant, r.cases.len() + 1, left)
                .with_context(|| format!("invalid invariant {} for {}", i + 1, r.id))?;
            left -= coverage.orders.len();
            for order in &coverage.orders {
                let seed = &r.cases[invariant.case - 1];
                let args = transformed(seed, invariant.rule, order);
                ensure!(
                    !r.cases[first_generated..]
                        .iter()
                        .any(|c| c.module == seed.module
                            && c.export == seed.export
                            && c.args == args),
                    "{} invariant {} repeats a generated variation",
                    r.id,
                    i + 1
                );
                r.cases.push(Case {
                    module: seed.module.clone(),
                    export: seed.export.clone(),
                    args,
                    expect: seed.expect.clone(),
                    expect_error: None,
                    preserve_args: seed.preserve_args,
                    max_median_ms: seed.max_median_ms,
                    scaling: None,
                });
            }
            r.generated.push(coverage);
        }
    }
    Ok(())
}
