//! Group ordinary pytest skips without exporting test names, reasons or frames.
use super::super::Project;
use super::{Added, Suite, digest, lines, python_files};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: usize = 64;

// The ordering matches the guest's lexical tie break.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Call,
    Multiple,
    Setup,
    Teardown,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Origin {
    Frame,
    Test,
    Unknown,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Row(Phase, Origin, Option<usize>, Option<usize>, u32);

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Observed {
    rows: Vec<Row>,
    groups: u32,
    assignment_id: String,
}

fn resolve(observed: &Observed, total: u64, child: bool, files: &[(&str, &str)]) -> Result<Value> {
    let groups = observed.groups;
    ensure!(
        digest(&observed.assignment_id)
            && u64::from(groups) <= total
            && observed.rows.len() == LIMIT.min(groups as usize),
        "invalid pytest skip groups"
    );
    let mut previous = None;
    let mut seen = BTreeSet::new();
    let mut lengths = BTreeMap::new();
    let mut sites = vec![];
    let mut shown = 0u64;
    let mut smallest = 0;
    for Row(phase, origin, slot, line, count) in &observed.rows {
        let key = (phase, origin, slot, line);
        let rank = (std::cmp::Reverse(*count), key);
        ensure!(
            *count > 0 && seen.insert(key) && previous.is_none_or(|p| p < rank),
            "invalid pytest skip ranking"
        );
        previous = Some(rank);
        smallest = u64::from(*count);
        shown += smallest;
        let mut site = json!({"phase":phase,"origin":origin,"count":count});
        match (origin, slot, line) {
            (Origin::Unknown, None, None) => {}
            (Origin::Frame | Origin::Test, Some(slot), Some(line)) => {
                let (path, body) = files.get(*slot).context("unknown pytest skip file")?;
                let length = *lengths.entry(*slot).or_insert_with(|| lines(body));
                ensure!(
                    *phase != Phase::Multiple
                        && (child || *slot != 0)
                        && (1..=length).contains(line),
                    "invalid pytest skip location"
                );
                site["file"] = json!(path);
                site["line"] = json!(line);
            }
            _ => anyhow::bail!("inconsistent pytest skip location"),
        }
        sites.push(site);
    }
    let omitted_groups = u64::from(groups) - sites.len() as u64;
    let omitted = total.checked_sub(shown).context("excess pytest skips")?;
    ensure!(
        (omitted_groups..=omitted_groups * smallest).contains(&omitted),
        "inconsistent pytest skip totals"
    );
    Ok(json!({"sites":sites,"omittedGroups":omitted_groups,"omittedCases":omitted}))
}

pub(super) fn sites(project: &Project<'_>, parent: &Suite, child: &Suite) -> Result<Option<Value>> {
    if !project.skip_sites {
        ensure!(
            parent.skips.is_none() && child.skips.is_none(),
            "unexpected pytest skips"
        );
        return Ok(None);
    }
    let files = python_files(project);
    let read = |suite: &Suite| {
        resolve(
            suite.skips.as_ref().context("missing pytest skip groups")?,
            u64::from(suite.retained.skipped) + u64::from(suite.added == Added::Skipped),
            suite.added != Added::Absent,
            &files,
        )
    };
    Ok(Some(json!({"before":read(parent)?,"after":read(child)?})))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observed(rows: Value, groups: u32) -> Observed {
        serde_json::from_value(json!({"rows":rows,"groups":groups,"assignmentId":"d".repeat(64)}))
            .unwrap()
    }
    #[test]
    fn resolves_only_consistent_skip_groups() {
        let files = [("added.py", "610a"), ("test.py", "610d0a620d63")];
        let unknown = json!(["multiple", "unknown", null, null, 1]);
        let valid = json!(["call", "frame", 1, 3, 2]);
        let result = resolve(&observed(json!([valid, unknown]), 2), 3, false, &files).unwrap();
        assert_eq!(result["sites"][0]["file"], "test.py");
        assert_eq!(
            result["sites"][1],
            json!({"origin":"unknown","phase":"multiple","count":1})
        );
        for bad in [
            json!(["call", "frame", 1, 0, 1]),
            json!(["call", "frame", 1, 4, 1]),
            json!(["setup", "test", 0, 1, 1]),
            json!(["setup", "test", 2, 1, 1]),
            json!(["multiple", "frame", 1, 1, 1]),
            json!(["call", "unknown", 1, 1, 1]),
            json!(["setup", "test", null, 1, 1]),
            json!(["setup", "test", 1, null, 1]),
            json!(["call", "frame", 1, 3, 0]),
        ] {
            assert!(resolve(&observed(json!([bad]), 1), 1, false, &files).is_err());
        }
        for rows in [
            json!([unknown, valid]),
            json!([valid, valid]),
            json!([valid]),
            json!([]),
        ] {
            assert!(resolve(&observed(rows, 2), 3, false, &files).is_err());
        }
        let mut missing = observed(json!([]), 0);
        assert!(resolve(&missing, 0, false, &files).is_ok());
        missing.assignment_id.clear();
        assert!(resolve(&missing, 0, false, &files).is_err());
        let added = observed(json!([["setup", "test", 0, 1, 1]]), 1);
        assert!(resolve(&added, 1, true, &files).is_ok());
    }
    #[test]
    fn bounded_prefix_preserves_all_omitted_cases() {
        let body = "610a".repeat(100);
        let files = [("added.py", ""), ("tests/test.py", body.as_str())];
        let rows: Vec<_> = (1..=64)
            .map(|i| json!(["setup", "frame", 1, i, 3]))
            .collect();
        let data = observed(json!(rows), 66);
        let result = resolve(&data, 196, false, &files).unwrap();
        assert_eq!(result["omittedCases"], 4);
        assert_eq!(result["omittedGroups"], 2);
        for total in [191, 192, 193, 199] {
            assert!(resolve(&data, total, false, &files).is_err());
        }
    }
}
