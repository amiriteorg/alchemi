//! Check the exact proposed test against default collection, before or after adoption.
mod suite;
use super::{Files, Proof, base};
use crate::sources;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Project<'a> {
    files: Files,
    executable: Vec<String>,
    python_root: Option<&'a str>,
    asyncio: bool,
    test_file: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    failure_lines: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    skip_sites: bool,
}

fn encode(bytes: &[u8]) -> Result<String> {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(encoded, "{b:02x}")?;
    }
    Ok(encoded)
}

#[derive(Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Observation {
    collected: u32,
    suite_id: String,
    retained_id: String,
    executed: u8,
    assertion_line: usize,
}

pub(super) struct Discovery {
    pub(super) proof: Value,
    before: Observation,
    after: Observation,
}

fn digest(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate(
    before: &Observation,
    after: &Observation,
    changed: &Observation,
    line: usize,
) -> Result<Value> {
    ensure!(
        (1..=1_000_000).contains(&before.collected)
            && digest(&before.suite_id)
            && before.suite_id == before.retained_id
            && before.executed == 0
            && before.assertion_line == 0,
        "missing pytest discovery baseline"
    );
    ensure!(
        after.collected == before.collected + 1
            && after.retained_id == before.suite_id
            && digest(&after.suite_id)
            && after.suite_id != before.suite_id
            && after.executed == 1
            && after.assertion_line == 0,
        "pytest did not preserve the collection and pass the new case"
    );
    ensure!(
        changed.collected == after.collected
            && changed.retained_id == after.retained_id
            && changed.suite_id == after.suite_id
            && changed.executed == 1
            && line > 0
            && changed.assertion_line == line,
        "pytest did not detect the mutation at the generated assertion"
    );
    Ok(json!({
        "attemptsPerSnapshot":2, "beforeCollected":before.collected,
        "afterCollected":after.collected, "beforeSuiteId":before.suite_id,
        "afterSuiteId":after.suite_id, "originalCollectionPreserved":true,
        "original":"passed", "mutation":"detected", "otherTestsExecuted":false
    }))
}

impl Proof<'_> {
    // The operator explicitly approves collection across the pinned Git tree,
    // including project configuration and conftest hooks. Never use a checkout.
    fn project<'a>(&'a self, file: &'a str) -> Result<Project<'a>> {
        let listing = base::listing(self.root, &["ls-tree", "-rz", &self.args.head])?;
        let mut blobs = Vec::new();
        let mut executable = Vec::new();
        for entry in listing.split_terminator('\0') {
            let (header, path) = entry.split_once('\t').context("invalid discovery entry")?;
            let (mode, oid) = header
                .split_once(" blob ")
                .context("discovery needs regular files")?;
            ensure!(
                matches!(mode, "100644" | "100755")
                    && sources::valid_relative_path(path)
                    && !path.split('/').any(|p| p.eq_ignore_ascii_case(".git"))
                    && blobs.len() < 9999,
                "discovery requires at most 10000 regular files"
            );
            if mode == "100755" {
                executable.push(path.to_owned());
            }
            blobs.push((path, oid));
        }
        let count = blobs.len();
        let files =
            base::read_blobs_with(self.root, blobs, 4 * 1024 * 1024, |bytes, _| encode(&bytes))?;
        ensure!(
            files.len() == count && !files.contains_key(file),
            "invalid discovery tree"
        );
        Ok(Project {
            files,
            executable,
            python_root: self.selection.python_root.as_deref(),
            asyncio: self.selection.pytest_asyncio,
            test_file: file,
            failure_lines: false,
            skip_sites: false,
        })
    }

    fn observe<T: serde::de::DeserializeOwned + PartialEq>(
        &self,
        project: &Project<'_>,
        full: bool,
    ) -> Result<T> {
        let data = serde_json::to_string(project)?;
        ensure!(
            data.len() <= 64 * 1024 * 1024,
            "pytest discovery request exceeds 64 MiB"
        );
        let attempt = || -> Result<T> {
            let raw = self.runner.pytest_default(&data, full)?;
            serde_json::from_slice(&raw)
                .ok()
                .context("invalid default pytest observation")
        };
        let first = attempt()?;
        ensure!(
            first == attempt()?,
            "default pytest observations did not repeat"
        );
        Ok(first)
    }

    pub(super) fn discover(
        &self,
        clean: &Files,
        mutant: &Files,
        file: &str,
        source: &str,
    ) -> Result<Discovery> {
        let mut project = self.project(file)?;
        let before = self.observe(&project, false)?;
        project
            .files
            .insert(file.to_owned(), encode(source.as_bytes())?);
        let after: Observation = self.observe(&project, false)?;
        ensure!(
            after.executed == 1,
            "pytest did not discover the generated test. Review testpaths and python_files, then regenerate with --test-directory in a selected folder"
        );
        let mut changes = mutant.iter().filter(|(p, s)| clean.get(*p) != Some(*s));
        let (module, body) = changes.next().context("missing mutation")?;
        ensure!(
            changes.next().is_none() && clean.len() == mutant.len(),
            "expected a single mutation"
        );
        let content = project
            .files
            .get_mut(module)
            .context("missing discovery module")?;
        ensure!(
            *content == encode(clean.get(module).context("missing module")?.as_bytes())?,
            "discovery module changed"
        );
        *content = encode(body.as_bytes())?;
        let changed = self.observe(&project, false)?;
        let proof = validate(&before, &after, &changed, source.lines().count())?;
        Ok(Discovery {
            proof,
            before,
            after,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_changed_identities_empty_controls_and_wrong_failure_lines() {
        let make = |n, suite: &str, retained: &str, executed, line| Observation {
            collected: n,
            suite_id: suite.repeat(64),
            retained_id: retained.repeat(64),
            executed,
            assertion_line: line,
        };
        let before = make(5, "a", "a", 0, 0);
        let after = make(6, "b", "a", 1, 0);
        let changed = make(6, "b", "a", 1, 32);
        assert!(validate(&before, &after, &changed, 32).is_ok());
        assert!(validate(&make(0, "a", "a", 0, 0), &after, &changed, 32).is_err());
        for bad in [
            make(6, "b", "c", 1, 0),
            make(6, "b", "a", 0, 0),
            make(6, "b", "a", 1, 32),
            make(6, "z", "a", 1, 0),
        ] {
            assert!(validate(&before, &bad, &changed, 32).is_err());
        }
        for bad in [
            make(6, "c", "a", 1, 32),
            make(6, "b", "a", 1, 31),
            make(6, "b", "a", 0, 32),
            make(6, "b", "c", 1, 32),
        ] {
            assert!(validate(&before, &after, &bad, 32).is_err());
        }
    }
}
