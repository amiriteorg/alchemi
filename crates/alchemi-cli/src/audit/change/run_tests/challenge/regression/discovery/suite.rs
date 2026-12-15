//! Run the full parent and child only after the independent discovery controls.
mod failures;
mod skips;
use super::{Discovery, Observation, Proof, digest, encode};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::process::ExitCode;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Added {
    Absent,
    Passed,
    Failed,
    Skipped,
    Xfailed,
    Xpassed,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Counts {
    passed: u32,
    failed: u32,
    skipped: u32,
    xfailed: u32,
    xpassed: u32,
}

impl Counts {
    fn total(self) -> u64 {
        [
            self.passed,
            self.failed,
            self.skipped,
            self.xfailed,
            self.xpassed,
        ]
        .into_iter()
        .map(u64::from)
        .sum()
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Suite {
    suite_id: String,
    retained_id: String,
    outcomes_id: String,
    all_outcomes_id: String,
    retained: Counts,
    added: Added,
    failures: Option<failures::Observed>,
    skips: Option<skips::Observed>,
}

impl Suite {
    fn counts(&self, discovery: &Observation) -> Result<Counts> {
        ensure!(
            self.suite_id == discovery.suite_id
                && self.retained_id == discovery.retained_id
                && digest(&self.outcomes_id)
                && digest(&self.all_outcomes_id)
                && (self.outcomes_id == self.all_outcomes_id) == (discovery.executed == 0)
                && (self.added == Added::Absent) == (discovery.executed == 0)
                && self.retained.total() + u64::from(discovery.executed)
                    == u64::from(discovery.collected),
            "pytest suite does not match discovery"
        );
        let mut counts = self.retained;
        match self.added {
            Added::Passed => counts.passed += 1,
            Added::Failed => counts.failed += 1,
            Added::Skipped => counts.skipped += 1,
            Added::Xfailed => counts.xfailed += 1,
            Added::Xpassed => counts.xpassed += 1,
            Added::Absent => (),
        }
        Ok(counts)
    }
}

fn compare(discovered: &Discovery, parent: Suite, child: Suite) -> Result<(Value, ExitCode)> {
    let before = parent.counts(&discovered.before)?;
    let after = child.counts(&discovered.after)?;
    let same = parent.outcomes_id == child.outcomes_id;
    ensure!(
        !same || parent.retained == child.retained,
        "inconsistent pytest outcomes"
    );
    let (verdict, code) = if after.failed > 0 {
        ("failed", 1)
    } else if !same || after.passed != discovered.after.collected {
        ("unverified", 2)
    } else {
        ("passed", 0)
    };
    Ok((
        json!({
            "attemptsPerSnapshot": 2, "before": before, "after": after,
            "addedTest": child.added, "originalOutcomesPreserved": same,
            "verdict": verdict,
        }),
        ExitCode::from(code),
    ))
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

fn python_files<'a>(project: &'a super::Project<'_>) -> Vec<(&'a str, &'a str)> {
    // Both guests use the sorted original Python paths. Slot zero is the added file.
    std::iter::once((project.test_file, project.files[project.test_file].as_str()))
        .chain(
            project
                .files
                .iter()
                .filter(|(p, _)| p.as_str() != project.test_file && p.ends_with(".py"))
                .map(|(p, b)| (p.as_str(), b.as_str())),
        )
        .collect()
}

impl Proof<'_> {
    pub(in super::super) fn compare_suite(
        &self,
        discovery: &Discovery,
        file: &str,
        source: &str,
        locate: bool,
        skip_sites: bool,
    ) -> Result<(Value, ExitCode)> {
        let mut project = self.project(file)?;
        project.failure_lines = locate;
        project.skip_sites = skip_sites;
        let parent = self.observe(&project, true)?;
        project
            .files
            .insert(file.to_owned(), encode(source.as_bytes())?);
        let child = self.observe(&project, true)?;
        let changes = failures::changes(&project, &parent, &child)?;
        let sites = skips::sites(&project, &parent, &child)?;
        let (mut result, code) = compare(discovery, parent, child)?;
        if let Some(changes) = changes {
            result["failureChanges"] = changes;
        }
        if let Some(sites) = sites {
            result["skipSites"] = sites;
        }
        Ok((result, code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Discovery, Suite, Suite) {
        let pair = |n, id: &str, added| {
            let obs = Observation {
                collected: n,
                suite_id: id.repeat(64),
                retained_id: "a".repeat(64),
                executed: (n - 2) as u8,
                assertion_line: 0,
            };
            let suite = Suite {
                suite_id: obs.suite_id.clone(),
                retained_id: obs.retained_id.clone(),
                outcomes_id: "c".repeat(64),
                all_outcomes_id: if n == 2 { "c" } else { "e" }.repeat(64),
                added,
                failures: None,
                skips: None,
                retained: Counts {
                    passed: 2,
                    failed: 0,
                    skipped: 0,
                    xfailed: 0,
                    xpassed: 0,
                },
            };
            (obs, suite)
        };
        let (before, parent) = pair(2, "a", Added::Absent);
        let (after, child) = pair(3, "b", Added::Passed);
        (
            Discovery {
                proof: Value::Null,
                before,
                after,
            },
            parent,
            child,
        )
    }

    #[test]
    fn suite_pass_requires_every_original_case_and_the_new_test() {
        for (added, verdict, exit) in [
            (Added::Passed, "passed", 0),
            (Added::Failed, "failed", 1),
            (Added::Skipped, "unverified", 2),
            (Added::Xfailed, "unverified", 2),
            (Added::Xpassed, "unverified", 2),
        ] {
            let (proof, parent, mut child) = fixture();
            child.added = added;
            let (result, code) = compare(&proof, parent, child).unwrap();
            assert_eq!(result["verdict"], verdict);
            assert_eq!(code, ExitCode::from(exit));
        }
        let (proof, mut parent, mut child) = fixture();
        parent.retained.passed = 1;
        parent.retained.skipped = 1;
        child.retained = parent.retained;
        let (result, code) = compare(&proof, parent, child).unwrap();
        assert_eq!(code, ExitCode::from(2));
        assert_eq!(result["originalOutcomesPreserved"], true);
        let (proof, parent, mut child) = fixture();
        child.outcomes_id = "d".repeat(64);
        let (result, code) = compare(&proof, parent, child).unwrap();
        assert_eq!(result["originalOutcomesPreserved"], false);
        assert_eq!(code, ExitCode::from(2));
    }

    #[test]
    fn suite_rejects_missing_cases_changed_ids_and_inconsistent_totals() {
        let mutations: [fn(&mut Suite); 8] = [
            |r| r.all_outcomes_id = r.outcomes_id.clone(),
            |r| r.retained_id = "d".repeat(64),
            |r| r.suite_id = "d".repeat(64),
            |r| r.outcomes_id = "g".repeat(64),
            |r| r.added = Added::Absent,
            |r| r.retained.passed = 1,
            |r| r.retained.failed = u32::MAX,
            |r| {
                r.retained.passed = 1;
                r.retained.failed = 1;
            },
        ];
        for change in mutations {
            let (proof, parent, mut child) = fixture();
            change(&mut child);
            assert!(compare(&proof, parent, child).is_err());
        }
    }
}
