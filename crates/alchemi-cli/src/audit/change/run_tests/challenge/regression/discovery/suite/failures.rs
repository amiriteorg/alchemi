//! Resolve private ordinals against the committed tree. Never export ranks or node IDs.
use super::super::Project;
use super::{Added, Suite, digest};
use alchemi_core::review::FailureKind;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: u32 = 32;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Observed {
    rows: Vec<Row>,
    assignment_id: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Setup,
    Call,
    Teardown,
    Multiple,
}

// Compact positional records keep even the largest reply below 4 KiB.
#[derive(Deserialize, PartialEq)]
struct Row(
    u32,
    Option<usize>,
    Option<usize>,
    Option<usize>,
    Phase,
    FailureKind,
);

impl std::fmt::Debug for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("private pytest location")
    }
}

fn lines(encoded: &str) -> usize {
    // Project files are hex-encoded Git blobs. Python accepts CR, LF and CRLF.
    let mut total = 0;
    let mut previous_cr = false;
    for pair in encoded.as_bytes().as_chunks::<2>().0 {
        if pair == b"0d" || (pair == b"0a" && !previous_cr) {
            total += 1;
        }
        previous_cr = pair == b"0d";
    }
    total + usize::from(!encoded.is_empty() && !encoded.ends_with("0d") && !encoded.ends_with("0a"))
}

struct Failures {
    sites: BTreeMap<u32, Value>,
    total: u32,
    through: u32,
}

fn resolve(suite: &Suite, files: &[(&str, &str)]) -> Result<Failures> {
    let observed = suite
        .failures
        .as_ref()
        .context("missing pytest failure diagnostics")?;
    let added = suite.added == Added::Failed;
    let total = suite
        .retained
        .failed
        .checked_add(u32::from(added))
        .context("invalid failure count")?;
    ensure!(
        digest(&observed.assignment_id)
            && observed.rows.len() == total.min(LIMIT) as usize
            && observed.rows.windows(2).all(|p| p[0].0 < p[1].0)
            && observed.rows.first().is_some_and(|r| r.0 == 0) == added,
        "invalid pytest failure list"
    );
    let mut sites = BTreeMap::new();
    let mut lengths = BTreeMap::new();
    for Row(rank, slot, test, line, phase, kind) in &observed.rows {
        let multiple = *phase == Phase::Multiple;
        ensure!(
            u64::from(*rank) <= suite.retained.total()
                && multiple == (*kind == FailureKind::Multiple)
                && (!multiple || slot.is_none()),
            "invalid pytest failure assignment"
        );
        let mut site = json!({"phase":phase, "kind":kind});
        if let Some(slot) = slot {
            let (path, body) = files.get(*slot).context("unknown pytest file")?;
            let length = *lengths.entry(*slot).or_insert_with(|| lines(body));
            ensure!(
                (*slot == 0) == (*rank == 0)
                    && [*test, *line]
                        .into_iter()
                        .flatten()
                        .all(|n| (1..=length).contains(&n)),
                "invalid pytest failure location"
            );
            site["file"] = json!(path);
            if let Some(n) = test {
                site["testLine"] = json!(n);
            }
            if let Some(n) = line {
                site["failureLine"] = json!(n);
            }
        } else {
            ensure!(test.is_none() && line.is_none(), "missing pytest file");
        }
        sites.insert(*rank, site);
    }
    let through = if total > LIMIT {
        let last = *sites
            .last_key_value()
            .context("missing pytest failure list")?
            .0;
        ensure!(
            u64::from(last) + u64::from(total - LIMIT) <= suite.retained.total(),
            "impossible pytest failure prefix"
        );
        last
    } else {
        u32::MAX
    };
    Ok(Failures {
        sites,
        total,
        through,
    })
}

pub(super) fn changes(
    project: &Project<'_>,
    parent: &Suite,
    child: &Suite,
) -> Result<Option<Value>> {
    if !project.failure_lines {
        ensure!(
            parent.failures.is_none() && child.failures.is_none(),
            "unexpected pytest locations"
        );
        return Ok(None);
    }
    // Both guests use the sorted original Python paths. Slot zero is the added file.
    let files: Vec<_> =
        std::iter::once((project.test_file, project.files[project.test_file].as_str()))
            .chain(
                project
                    .files
                    .iter()
                    .filter(|(p, _)| p.as_str() != project.test_file && p.ends_with(".py"))
                    .map(|(p, b)| (p.as_str(), b.as_str())),
            )
            .collect();
    let before = resolve(parent, &files)?;
    let after = resolve(child, &files)?;
    // A missing entry beyond a truncated list is unknown, never a new or cleared failure.
    let end = before.through.min(after.through);
    let ranks: BTreeSet<_> = before
        .sites
        .keys()
        .chain(after.sites.keys())
        .copied()
        .filter(|n| (1..=end).contains(n))
        .collect();
    let (mut new, mut both, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    for rank in ranks {
        match (before.sites.get(&rank), after.sites.get(&rank)) {
            (Some(a), Some(b)) => both.push(json!({"before":a,"after":b})),
            (Some(a), None) => gone.push(a),
            (None, Some(b)) => new.push(b),
            _ => unreachable!(),
        }
    }
    ensure!(
        parent.outcomes_id != child.outcomes_id || (new.is_empty() && gone.is_empty()),
        "pytest failure assignments disagree with outcomes"
    );
    let added = after.sites.get(&0);
    Ok(Some(json!({
        "newlyFailing":new, "stillFailing":both, "noLongerFailing":gone, "addedFailure":added,
        "omittedBefore":before.total as usize - both.len() - gone.len(),
        "omittedAfter":after.total as usize - both.len() - new.len() - usize::from(added.is_some())
    })))
}

#[cfg(test)]
mod tests {
    use super::super::Counts;
    use super::*;

    fn project() -> Project<'static> {
        Project {
            files: [
                ("test_a.py".into(), "610a".into()),
                ("tests/test_z.py".into(), "610d0a620d63".into()),
            ]
            .into(),
            executable: vec![],
            python_root: None,
            asyncio: false,
            test_file: "test_a.py",
            failure_lines: true,
        }
    }

    fn suite(indices: &[u32], added: Added) -> Suite {
        let rows = indices
            .iter()
            .take(32)
            .map(|&i| {
                Row(
                    i,
                    Some(1),
                    Some(1),
                    Some(3),
                    Phase::Call,
                    FailureKind::Assertion,
                )
            })
            .collect();
        let failed = indices.len() as u32;
        Suite {
            suite_id: "a".repeat(64),
            retained_id: "a".repeat(64),
            outcomes_id: if added == Added::Absent { "b" } else { "c" }.repeat(64),
            all_outcomes_id: "d".repeat(64),
            retained: Counts {
                passed: 40 - failed,
                failed,
                skipped: 0,
                xpassed: 0,
                xfailed: 0,
            },
            added,
            failures: Some(Observed {
                rows,
                assignment_id: "e".repeat(64),
            }),
        }
    }

    #[test]
    fn rejects_damaged_or_unrequested_assignments() {
        let mut p = project();
        let parent = suite(&[1], Added::Absent);
        for row in [
            json!([0, 0, 1, 1, "call", "assertion"]),
            json!([41, 1, 1, 1, "call", "assertion"]),
            json!([1, 0, 1, 1, "call", "assertion"]),
            json!([1, 2, 1, 1, "call", "assertion"]),
            json!([1, null, 1, null, "call", "assertion"]),
            json!([1, 1, 0, 1, "call", "assertion"]),
            json!([1, 1, 1, 4, "call", "assertion"]),
            json!([1, 1, 1, 1, "multiple", "assertion"]),
        ] {
            let mut child = suite(&[1], Added::Passed);
            child.failures.as_mut().unwrap().rows[0] = serde_json::from_value(row).unwrap();
            assert!(changes(&p, &parent, &child).is_err());
        }
        for ranks in [&[1, 1], &[2, 1]] {
            assert!(changes(&p, &parent, &suite(ranks, Added::Passed)).is_err());
        }
        let mut child = suite(&[2], Added::Passed);
        child.outcomes_id = parent.outcomes_id.clone();
        assert!(changes(&p, &parent, &child).is_err());
        child.failures = None;
        assert!(changes(&p, &parent, &child).is_err());
        p.failure_lines = false;
        assert!(changes(&p, &parent, &child).is_err());
    }

    #[test]
    fn truncation_never_turns_a_hidden_failure_into_a_change() {
        let parent = suite(&(1..=34).collect::<Vec<_>>(), Added::Absent);
        let child = suite(&[1, 32, 33, 38], Added::Passed);
        for (a, b) in [(&parent, &child), (&child, &parent)] {
            let result = changes(&project(), a, b).unwrap().unwrap();
            assert_eq!(result["omittedBefore"], 2);
            assert_eq!(result["omittedAfter"], 2);
            assert_eq!(result["stillFailing"].as_array().unwrap().len(), 2);
            assert_eq!(
                result["newlyFailing"].as_array().unwrap().len(),
                if b.retained.failed == 34 { 30 } else { 0 }
            );
            assert_eq!(
                result["noLongerFailing"].as_array().unwrap().len(),
                if a.retained.failed == 34 { 30 } else { 0 }
            );
        }
    }

    #[test]
    fn isolate_added_case_and_keep_a_failure_even_without_a_location() {
        let parent = suite(&[], Added::Absent);
        let mut child = suite(&[2], Added::Failed);
        child.failures.as_mut().unwrap().rows = vec![
            Row(
                0,
                Some(0),
                Some(1),
                None,
                Phase::Setup,
                FailureKind::Permission,
            ),
            Row(2, None, None, None, Phase::Multiple, FailureKind::Multiple),
        ];
        let result = changes(&project(), &parent, &child).unwrap().unwrap();
        assert_eq!(result["addedFailure"]["file"], "test_a.py");
        assert_eq!(
            result["newlyFailing"],
            json!([{"phase":"multiple","kind":"multiple"}])
        );
        assert_eq!(result["omittedAfter"], 0);
    }
}
