//! Strict operator-supplied Markdown. Every non-heading line must be accounted for.
mod scenario;
use super::spec::Contract;
use alchemi_core::{
    audit::{Case, Checklist, ChecklistEntry, Link, Requirement, Runtime},
    fingerprint,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};

struct Item {
    id: Option<String>,
    title: String,
    line: usize,
    examples: Vec<(usize, Case<Value>)>,
    scenarios: Vec<scenario::Parsed>,
}

fn bullet(body: &str, line: usize) -> Result<Item> {
    let body = ["[x] ", "[X] ", "[ ] "]
        .iter()
        .find_map(|s| body.strip_prefix(s))
        .unwrap_or(body)
        .trim();
    let (id, title) = if let Some(rest) = body.strip_prefix('`') {
        let (id, title) = rest
            .split_once("` ")
            .context("expected a backtick ID and title")?;
        ensure!(super::spec::valid_id(id), "invalid checklist ID");
        (Some(id.to_owned()), title.trim())
    } else {
        ensure!(!body.starts_with('['), "invalid checkbox");
        (None, body)
    };
    ensure!(
        !title.is_empty() && title.len() <= 1024 && !title.chars().any(char::is_control),
        "invalid checklist title"
    );
    Ok(Item {
        id,
        title: title.into(),
        line,
        examples: vec![],
        scenarios: vec![],
    })
}

fn cells(text: &str) -> Result<[&str; 4]> {
    let inner = text
        .strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .context("expected a four-column table")?;
    let mut parts = inner.split('|').map(str::trim);
    let result = std::array::from_fn(|_| parts.next().unwrap_or_default());
    ensure!(
        parts.next().is_none() && result.iter().all(|v| !v.is_empty()),
        "expected four nonempty cells"
    );
    Ok(result)
}

fn example(row: [&str; 4]) -> Result<Case<Value>> {
    let [module, export, args, expect] = row;
    Ok(Case {
        module: module.to_owned(),
        export: export.to_owned(),
        args: serde_json::from_str(args)
            .map_err(|_| anyhow::anyhow!("expected a JSON argument array"))?,
        expect: Some(
            serde_json::from_str(expect).map_err(|_| anyhow::anyhow!("expected a JSON result"))?,
        ),
        expect_error: None,
        preserve_args: false,
        max_median_ms: None,
        scaling: None,
    })
}

fn parse(text: &str) -> Result<Vec<Item>> {
    let mut items = vec![];
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut examples = 0;
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, s)| (i + 1, s.trim()))
        .filter(|(_, s)| !s.is_empty())
        .peekable();
    while let Some((line, text)) = lines.next() {
        let heading = text.trim_start_matches('#');
        if (1..=6).contains(&(text.len() - heading.len())) && heading.starts_with(' ') {
            continue;
        }
        let Some(body) = ["- ", "+ ", "* "].iter().find_map(|s| text.strip_prefix(s)) else {
            bail!("expected a checklist bullet or heading at line {line}");
        };
        ensure!(items.len() < 100, "limit of 100 checklist items exceeded");
        let mut item = bullet(body.trim(), line)
            .with_context(|| format!("invalid checklist item at line {line}"))?;
        let unique = match &item.id {
            Some(id) => ids.insert(id.clone()),
            None => names.insert(item.title.clone()),
        };
        ensure!(unique, "duplicate checklist item at line {line}");
        if let Some((n, header)) = lines.next_if(|(_, s)| s.starts_with('|')) {
            ensure!(
                cells(header)?.map(str::to_ascii_lowercase)
                    == ["module", "export", "args", "expect"],
                "invalid checklist table header at line {n}"
            );
            let (_, separator) = lines.next().context("missing checklist table separator")?;
            ensure!(
                cells(separator)?
                    .iter()
                    .all(|s| s.len() >= 3 && s.bytes().all(|b| b == b'-')),
                "invalid checklist table separator after line {n}"
            );
            while let Some((n, row)) = lines.next_if(|(_, s)| s.starts_with('|')) {
                examples += 1;
                ensure!(
                    examples <= 32 && row.len() <= 16384,
                    "checklist example limits exceeded at line {n}"
                );
                let case = cells(row)
                    .and_then(example)
                    .with_context(|| format!("invalid example at line {n}"))?;
                item.examples.push((n, case));
            }
            ensure!(
                !item.examples.is_empty(),
                "empty checklist table at line {n}"
            );
        }
        while let Some((n, _)) = lines.next_if(|(_, s)| *s == "```journey") {
            let parsed = scenario::parse(&mut lines, n)?;
            examples += parsed.trace.viewports.len() * (1 + usize::from(parsed.journey.changes()));
            ensure!(
                examples <= 32,
                "checklist example limits exceeded at line {n}"
            );
            item.scenarios.push(parsed);
        }
        items.push(item);
    }
    ensure!(
        !items.is_empty(),
        "checklist must contain at least one item"
    );
    Ok(items)
}

// Only match the original contract. A new item cannot become evidence for a later item.
pub(super) fn merge(contract: &mut Contract, text: &str, standalone: bool) -> Result<Checklist> {
    let items = parse(text)?;
    if standalone
        && items
            .iter()
            .any(|i| i.examples.iter().any(|(_, c)| c.module.ends_with(".py")))
    {
        contract.runtime = Runtime::Python;
    }
    let original = contract.requirements.len();
    let mut reserved: BTreeSet<_> = contract
        .requirements
        .iter()
        .map(|r| r.id.clone())
        .chain(items.iter().filter_map(|i| i.id.clone()))
        .collect();
    let mut serial = 0;
    let mut used = HashSet::new();
    let mut entries = vec![];
    for item in items {
        let reqs = &contract.requirements[..original];
        let (index, kind) = if let Some(id) = &item.id {
            match reqs.iter().position(|r| r.id == *id) {
                Some(i) if reqs[i].title == item.title => (Some(i), Link::Linked),
                Some(_) => (None, Link::Changed),
                None => (None, Link::Added),
            }
        } else {
            let mut matching = reqs
                .iter()
                .enumerate()
                .filter(|(_, r)| r.title == item.title);
            match (matching.next(), matching.next()) {
                (Some((i, _)), None) => (Some(i), Link::Linked),
                (Some(_), Some(_)) => (None, Link::Ambiguous),
                _ => (None, Link::Added),
            }
        };
        let index = index.unwrap_or_else(|| {
            let id = item
                .id
                .clone()
                .filter(|_| kind == Link::Added)
                .unwrap_or_else(|| {
                    loop {
                        serial += 1;
                        let id = format!("BRIEF-{serial:03}");
                        if reserved.insert(id.clone()) {
                            break id;
                        }
                    }
                });
            contract.requirements.push(Requirement {
                id,
                title: item.title,
                cases: vec![],
                table: None,
                invariants: vec![],
                generated: vec![],
                journeys: vec![],
                api: vec![],
            });
            contract.requirements.len() - 1
        });
        ensure!(
            used.insert(index),
            "multiple checklist items target one requirement at line {}",
            item.line
        );
        let req = &mut contract.requirements[index];
        let mut entry = ChecklistEntry {
            line: item.line,
            kind,
            requirement_id: req.id.clone(),
            requested_id: item.id,
            example_lines: vec![],
            scenarios: vec![],
        };
        for (line, case) in item.examples {
            req.cases.push(case);
            entry.example_lines.push(line);
        }
        for mut scenario in item.scenarios {
            scenario.trace.first_journey = req.journeys.len() + 1;
            for &viewport in &scenario.trace.viewports {
                let mut journey = scenario.journey.clone();
                journey.viewport = viewport;
                req.journeys.push(journey);
            }
            entry.scenarios.push(scenario.trace);
        }
        entries.push(entry);
    }
    Ok(Checklist {
        id: fingerprint([text]),
        entries,
    })
}
