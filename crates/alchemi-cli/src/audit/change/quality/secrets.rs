//! Submit the selected Git tree to the fixed, isolated Gitleaks stage.
use super::base;
use crate::{analyzers, sandbox::Runner, sources};
use alchemi_adapters::reports::Reports;
use alchemi_core::quality::{SecretGap, SecretSite};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, path::Path};

type Encoded = BTreeMap<String, String>;

fn snapshot(root: &Path, head: &str) -> Result<Encoded> {
    let tree = base::listing(root, &["ls-tree", "-rz", head])?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid entry")?;
        let (mode, oid) = header.split_once(" blob ").context("expected blob")?;
        // A symlink's Git blob contains its target name. Stage only those bytes.
        ensure!(
            matches!(mode, "100644" | "100755" | "120000")
                && sources::valid_relative_path(path)
                && blobs.len() < 4096,
            "unsupported analyzer tree"
        );
        blobs.push((path, oid));
    }
    let count = blobs.len();
    let files = base::read_blobs_with(root, blobs, 2 * 1024 * 1024, |bytes, _| {
        analyzers::encode(&bytes)
    })?;
    let size: usize = files
        .iter()
        .map(|(path, hex)| path.len() + hex.len() / 2)
        .sum();
    ensure!(
        count > 0 && count == files.len() && size <= 16 * 1024 * 1024,
        "invalid analyzer snapshot"
    );
    Ok(files)
}

fn sites(files: &Encoded, output: &str) -> Result<Vec<SecretSite>> {
    let mut reports = Reports::default();
    reports.gitleaks(output, |raw| {
        let name = analyzers::relative(Path::new("/work"), raw)?;
        ensure!(files.contains_key(&name), "unknown scanner path");
        Ok(name)
    })?;
    let mut findings = Vec::new();
    for (name, hex) in files {
        if !reports.contains(name) {
            continue;
        }
        let lines = hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|pair| *pair == b"0a")
            .count()
            + usize::from(!hex.is_empty() && !hex.ends_with("0a"));
        for hit in reports.take(name) {
            ensure!(hit.location.end_line <= lines, "invalid scanner line");
            findings.push(SecretSite {
                file: hit.location.file,
                line: hit.location.start_line,
                end_line: hit.location.end_line,
                rule: hit.rule_id,
            });
        }
    }
    Ok(findings)
}

pub(super) fn run(
    root: &Path,
    head: &str,
    runner: Runner,
) -> Result<(usize, Vec<SecretSite>), SecretGap> {
    let files = snapshot(root, head).map_err(|_| SecretGap::Snapshot)?;
    let input = serde_json::to_string(&files).map_err(|_| SecretGap::Snapshot)?;
    let output = runner
        .analyze(&input, "gitleaks")
        .map_err(|_| SecretGap::Scanner)?;
    let findings = sites(&files, &output).map_err(|_| SecretGap::Report)?;
    Ok((files.len(), findings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_validated_sites_leave_the_scanner() {
        let files = Encoded::from([("config".into(), "610a62".into())]);
        let hit = json!({"RuleID":"marker","File":"/work/config","StartLine":2,"EndLine":2,
                         "Secret":"PRIVATE_VALUE","Match":"PRIVATE_TEXT","Description":"PRIVATE_NOTE"});
        let valid = sites(&files, &json!([hit]).to_string()).unwrap();
        assert_eq!(
            serde_json::to_value(valid).unwrap(),
            json!([{
                "rule":"gitleaks.marker","file":"config","line":2,"endLine":2
            }])
        );
        for (field, invalid) in [
            ("File", json!("../config")),
            ("File", json!("unknown")),
            ("StartLine", json!(0)),
            ("EndLine", json!(3)),
            ("RuleID", json!("invalid id")),
        ] {
            let mut other = hit.clone();
            other[field] = invalid;
            assert!(sites(&files, &json!([hit, other]).to_string()).is_err());
        }
        assert!(sites(&files, "null").is_err());
    }
}
