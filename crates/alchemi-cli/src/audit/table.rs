//! Compile bounded, total decision tables on the host. The sandbox only sees
//! ordinary positional arguments, never the rule or its expected answer.
use super::{execute::matches_value, spec::Contract};
use alchemi_core::{
    audit::Case,
    table::{Answer, Cell, Condition, Coverage, Domain, Table},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::process::ExitCode;

const MAX: usize = 32;
const SAFE: i64 = 9_007_199_254_740_991;

fn safe(n: i64) -> Result<i64> {
    ensure!(
        (-SAFE..=SAFE).contains(&n),
        "integer outside the exact range"
    );
    Ok(n)
}

fn integer(v: &Value) -> Result<i64> {
    safe(v.as_i64().context("expected an exact integer")?)
}

pub(super) fn literal(v: &Value) -> Result<()> {
    match v {
        Value::Number(_) => {
            integer(v)?;
        }
        Value::Object(o) => o.values().try_for_each(literal)?,
        Value::Array(a) => a.iter().try_for_each(literal)?,
        _ => {}
    }
    Ok(())
}

fn domain(input: &Domain<Value>) -> Result<Vec<Value>> {
    match input {
        Domain::Values(items) => {
            ensure!(
                (1..=MAX).contains(&items.len()),
                "expected 1–32 values per input"
            );
            for (i, v) in items.iter().enumerate() {
                literal(v)?;
                ensure!(!items[..i].contains(v), "duplicate input value");
            }
            Ok(items.clone())
        }
        Domain::Range([lo, hi]) => {
            ensure!(
                (0..MAX as i64).contains(&(safe(*hi)? - safe(*lo)?)),
                "expected an ascending inclusive range of 1–32 integers"
            );
            Ok((*lo..=*hi).map(Value::from).collect())
        }
    }
}

fn accepts(test: &Condition<Value>, v: &Value) -> Result<bool> {
    use Condition::*;
    Ok(match test {
        Any => true,
        Eq(other) => {
            literal(other)?;
            matches_value(other, v)
        }
        Lt(n) => integer(v)? < safe(*n)?,
        Lte(n) => integer(v)? <= safe(*n)?,
        Gt(n) => integer(v)? > safe(*n)?,
        Gte(n) => integer(v)? >= safe(*n)?,
        Between([lo, hi]) => {
            ensure!(lo <= hi, "reversed interval");
            (safe(*lo)?..=safe(*hi)?).contains(&integer(v)?)
        }
    })
}

fn answer(rule: &Answer<Value>, args: &[Value]) -> Result<Value> {
    match rule {
        Answer::Value(v) => {
            literal(v)?;
            Ok(v.clone())
        }
        Answer::Linear { arg, multiply, add } => {
            let input = arg
                .checked_sub(1)
                .and_then(|i| args.get(i))
                .context("invalid linear argument position")?;
            let product = integer(input)?
                .checked_mul(safe(*multiply)?)
                .context("linear product overflow")?;
            let sum = safe(product)? + safe(*add)?;
            Ok(Value::from(safe(sum)?))
        }
    }
}

fn compile(table: &mut Table<Value>, cases: &mut Vec<Case<Value>>, left: &mut usize) -> Result<()> {
    ensure!(
        serde_json::to_vec(table)?.len() <= 16_384,
        "table exceeds 16 KiB"
    );
    let width = table.inputs.len();
    ensure!((1..=8).contains(&width), "expected 1–8 inputs");
    ensure!((1..=MAX).contains(&table.rows.len()), "expected 1–32 rows");
    ensure!(
        table.rows.iter().all(|r| r.when.len() == width),
        "each row needs one condition per input"
    );
    let domains = table
        .inputs
        .iter()
        .map(domain)
        .collect::<Result<Vec<_>>>()?;
    let mut total = 1;
    for d in &domains {
        total *= d.len();
        ensure!(
            total <= *left,
            "table combinations exceed the audit limit of 32 cases"
        );
    }
    *left -= total;
    let mut coverage = Coverage {
        first_case: cases.len() + 1,
        shape: domains.iter().map(Vec::len).collect(),
        row_count: table.rows.len(),
        cells: Vec::with_capacity(total),
    };
    let mut used = vec![false; table.rows.len()];
    for ordinal in 0..total {
        let mut next = ordinal;
        let mut positions = vec![0; width];
        for i in (0..width).rev() {
            positions[i] = next % domains[i].len() + 1;
            next /= domains[i].len();
        }
        let args: Vec<_> = domains
            .iter()
            .zip(&positions)
            .map(|(d, p)| d[p - 1].clone())
            .collect();
        let mut matched = None;
        for (i, row) in table.rows.iter().enumerate() {
            let mut ok = true;
            for (test, v) in row.when.iter().zip(&args) {
                ok &= accepts(test, v)
                    .with_context(|| format!("invalid condition in row {}", i + 1))?;
            }
            if ok {
                ensure!(
                    matched.is_none(),
                    "overlapping rows at input positions {positions:?}"
                );
                matched = Some(i);
            }
        }
        let i = matched.with_context(|| format!("no row covers input positions {positions:?}"))?;
        used[i] = true;
        let expect = answer(&table.rows[i].then, &args)
            .with_context(|| format!("invalid answer for row {}", i + 1))?;
        cases.push(Case {
            module: table.module.clone(),
            export: table.export.clone(),
            args,
            expect: Some(expect),
            expect_error: None,
            preserve_args: false,
            max_median_ms: None,
            scaling: None,
        });
        coverage.cells.push(Cell {
            row: i + 1,
            positions,
        });
    }
    if let Some(i) = used.iter().position(|v| !v) {
        anyhow::bail!("row {} covers no declared input", i + 1);
    }
    table.coverage = coverage;
    Ok(())
}

pub(super) fn expand(contract: &mut Contract) -> Result<()> {
    let count = contract
        .requirements
        .iter()
        .map(|r| r.cases.len())
        .sum::<usize>();
    let mut left = MAX.saturating_sub(count);
    for req in &mut contract.requirements {
        if let Some(table) = &mut req.table {
            compile(table, &mut req.cases, &mut left)
                .with_context(|| format!("invalid decision table for {}", req.id))?;
        }
    }
    Ok(())
}

// The same call cannot have incompatible answers, including in an added checklist.
pub(super) fn check_conflicts(contract: &Contract) -> Result<()> {
    let calls = || contract.requirements.iter().flat_map(|r| &r.cases);
    for r in &contract.requirements {
        for (i, c) in r.cases.iter().enumerate() {
            let kind = if r
                .table
                .as_ref()
                .is_some_and(|t| t.coverage.cell(i + 1).is_some())
            {
                "table"
            } else if r
                .generated
                .iter()
                .any(|g| g.order(i + 1).is_some() || g.invariant.case == i + 1)
            {
                "invariant"
            } else if c.expect_error.is_some() {
                "rejection"
            } else {
                continue;
            };
            for other in calls() {
                if c.module == other.module
                    && c.export == other.export
                    && c.args.len() == other.args.len()
                    && c.args
                        .iter()
                        .zip(&other.args)
                        .all(|(a, b)| matches_value(a, b))
                {
                    ensure!(
                        c.expect_error == other.expect_error
                            && match (&c.expect, &other.expect) {
                                (Some(a), Some(b)) => matches_value(a, b),
                                (None, None) => true,
                                _ => false,
                            },
                        "conflicting answer for {} {kind} case {}",
                        r.id,
                        i + 1
                    );
                }
            }
        }
    }
    Ok(())
}

// Comparison exports keep the original rules. Remove the derived calls so the
// next load generates each case exactly once.
pub(super) fn restore(contract: &mut Contract) {
    for req in &mut contract.requirements {
        for group in req.generated.drain(..).rev() {
            let start = group.first_case - 1;
            req.cases.drain(start..start + group.orders.len());
        }
        if let Some(table) = &req.table {
            let start = table.coverage.first_case - 1;
            req.cases.drain(start..start + table.coverage.cells.len());
        }
    }
}

pub(super) fn export(mut contract: Contract) -> Result<ExitCode> {
    ensure!(
        contract
            .requirements
            .iter()
            .any(|r| r.table.is_some() || !r.invariants.is_empty()),
        "contract has no decision tables or invariants"
    );
    for req in &mut contract.requirements {
        req.table = None;
        req.invariants.clear();
    }
    let text = serde_json::to_string_pretty(&contract)?;
    ensure!(
        text.len() < 2 * 1024 * 1024,
        "expanded contract exceeds 2 MiB"
    );
    println!("{text}");
    Ok(ExitCode::SUCCESS)
}
