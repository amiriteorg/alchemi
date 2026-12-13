use super::{Integrity, Reviews, relative};
use crate::sources::{self, git};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax, reports::Reports};
use alchemi_core::{
    audit::{ReviewInputs, SarifIntegrity},
    fingerprint, source_sha256,
};
use anyhow::{Context, Result, ensure};
use percent_encoding::percent_decode_str;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn uri(root: &Path, raw: &str) -> Result<String> {
    ensure!(
        !raw.contains(['?', '#', '\\']) && !raw.starts_with("//"),
        "expected a local SARIF file"
    );
    for (i, _) in raw.match_indices('%') {
        ensure!(
            raw.as_bytes()
                .get(i + 1..i + 3)
                .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit)),
            "invalid SARIF URI escape"
        );
    }
    let raw = raw
        .strip_prefix("file://")
        .filter(|p| p.starts_with('/'))
        .unwrap_or(raw);
    let path = percent_decode_str(raw)
        .decode_utf8()
        .context("invalid SARIF URI")?;
    ensure!(
        !path.starts_with("//") && !path.contains([':', '\\']),
        "unsupported SARIF URI"
    );
    relative(root, &path)
}

fn revision(root: &Path) -> Result<String> {
    ensure!(
        git(root, &["rev-parse", "--show-prefix"])? == b"\n",
        "GitHub reviews require a Git checkout root"
    );
    let bytes = git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let head = std::str::from_utf8(&bytes)?.trim();
    ensure!(
        matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid Git revision"
    );
    Ok(head.to_owned())
}

// Compare raw file bytes with the commit, even if Git's index considers a file unchanged.
fn check_blobs(root: &Path, head: &str, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let tree = git(root, &["ls-tree", "-r", "-z", head])?;
    let mut blobs = BTreeMap::new();
    for record in tree.split(|&b| b == 0) {
        let Some(i) = record.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let Ok(file) = std::str::from_utf8(&record[i + 1..]) else {
            continue;
        };
        if let Some((mode, id)) = std::str::from_utf8(&record[..i])?.split_once(" blob ")
            && matches!(mode, "100644" | "100755")
        {
            blobs.insert(file, id);
        }
    }
    for chunk in paths.chunks(16) {
        let mut args = vec!["hash-object", "--no-filters", "--"];
        args.extend_from_slice(chunk);
        let bytes = git(root, &args)?;
        let mut actual = std::str::from_utf8(&bytes)?.lines();
        for path in chunk {
            let expected = blobs
                .get(path)
                .context("review target is not a regular file in HEAD")?;
            ensure!(
                actual.next() == Some(*expected),
                "reviewed file differs from HEAD"
            );
        }
        ensure!(actual.next().is_none(), "unexpected Git output");
    }
    Ok(())
}

// Merge only after every run has independently accounted for all its locations.
fn integrity(
    mode: Integrity,
    manifests: Vec<BTreeMap<String, String>>,
    inventory: &BTreeSet<String>,
) -> Result<(SarifIntegrity, BTreeMap<String, String>)> {
    let adapter = WebSyntax::default();
    let runs = manifests.len();
    let entries = manifests.iter().map(BTreeMap::len).sum::<usize>();
    ensure!(
        runs > 0 && entries <= 4096,
        "expected at most 4096 SARIF artifacts across runs"
    );
    let web = if mode == Integrity::Web {
        let files = inventory
            .iter()
            .filter(|file| adapter.supports(file))
            .collect::<Vec<_>>();
        ensure!(!files.is_empty(), "web integrity requires web sources");
        files
    } else {
        vec![]
    };
    let mut expected = BTreeMap::new();
    for manifest in manifests {
        ensure!(
            manifest.len() >= web.len() && web.iter().all(|p| manifest.contains_key(*p)),
            "SARIF run omits current web sources"
        );
        for (path, hash) in manifest {
            ensure!(
                expected.get(&path).is_none_or(|old| old == &hash),
                "conflicting SARIF artifact hashes"
            );
            expected.insert(path, hash);
        }
    }
    let scope = match mode {
        Integrity::Listed => "listed",
        Integrity::Web => "web",
    };
    Ok((
        SarifIntegrity {
            scope,
            runs,
            files: expected.len(),
            web_files: expected.keys().filter(|p| adapter.supports(p)).count(),
        },
        expected,
    ))
}

impl Reviews {
    pub(super) fn imports(
        &self,
        root: &Path,
        reports: &mut Reports,
    ) -> Result<Option<ReviewInputs>> {
        if self.sarif_report.is_empty() && self.github_reviews.is_none() {
            return Ok(None);
        }
        ensure!(self.sarif_report.len() <= 8, "at most eight SARIF reports");
        let mut hashes = vec![String::from("alchemi/review-inputs/v1")];
        let mut manifests = vec![];
        let mut sarif_findings = 0;
        let mut seen = BTreeSet::new();
        for path in &self.sarif_report {
            let data = sources::read(path).context("cannot read SARIF report")?;
            let digest = fingerprint(["sarif", &data]);
            // Reject re-serialized copies without losing the byte identity used for freshness.
            let value: serde_json::Value =
                serde_json::from_str(&data).map_err(|_| anyhow::anyhow!("invalid SARIF JSON"))?;
            ensure!(
                seen.insert(fingerprint([value.to_string().as_str()])),
                "duplicate SARIF report"
            );
            hashes.push(digest);
            let normalize = |raw: &str| uri(root, raw);
            if self.sarif_integrity.is_some() {
                let (count, runs) = reports
                    .hashed_sarif(&data, normalize)
                    .context("invalid hashed SARIF report")?;
                manifests.extend(runs);
                sarif_findings += count;
            } else {
                sarif_findings += reports
                    .sarif(&data, normalize)
                    .context("invalid SARIF report")?;
            }
        }
        let mut revision_id = None;
        let mut comments = 0;
        if let Some(path) = &self.github_reviews {
            let head = revision(root)?;
            let data = sources::read(path).context("cannot read GitHub reviews")?;
            hashes.push(fingerprint(["github", &head, &data]));
            comments = reports
                .github(&data, &head, |s| {
                    ensure!(
                        sources::valid_relative_path(s),
                        "invalid GitHub review path"
                    );
                    Ok(s.into())
                })
                .context("invalid GitHub reviews")?;
            revision_id = Some(head);
        }
        let inventory: BTreeSet<_> = sources::inventory(root)?.into_iter().collect();
        let (sarif_integrity, expected) = if let Some(mode) = self.sarif_integrity {
            let (summary, expected) = integrity(mode, manifests, &inventory)?;
            hashes.push(fingerprint(["sarif-integrity/v1", summary.scope]));
            (Some(summary), expected)
        } else {
            (None, BTreeMap::new())
        };
        let mut targets: BTreeMap<_, _> = reports
            .imported_targets()
            .map(|(f, end, github)| (f, (end, github)))
            .collect();
        for path in expected.keys() {
            targets.entry(path.as_str()).or_insert((0, false));
        }
        let mut bytes = 0;
        let mut reviewed = vec![];
        for (file, (end, github)) in targets {
            ensure!(
                inventory.contains(file) && sources::valid_relative_path(file),
                "missing or excluded review target"
            );
            let body = sources::read(&root.join(file)).context("cannot read review target")?;
            bytes += body.len();
            ensure!(bytes <= 64 * 1024 * 1024, "review targets exceed 64 MiB");
            ensure!(
                end <= body.lines().count(),
                "review range exceeds current file"
            );
            if let Some(hash) = expected.get(file) {
                ensure!(
                    &source_sha256(body.as_bytes()) == hash,
                    "SARIF artifact differs from checkout. Regenerate the report"
                );
            }
            hashes.push(fingerprint([file, &body]));
            if github {
                reviewed.push(file)
            }
        }
        if let Some(head) = &revision_id {
            check_blobs(root, head, &reviewed)?
        }
        Ok(Some(ReviewInputs {
            suggestions: None,
            id: fingerprint(hashes.iter().map(String::as_str)),
            revision: revision_id,
            sarif_integrity,
            sarif_reports: self.sarif_report.len(),
            sarif_findings,
            comments,
            overlaps: vec![],
        }))
    }

    pub fn check_imports(&self, root: &Path, initial: &Option<ReviewInputs>) -> Result<()> {
        if initial.is_some() {
            ensure!(
                &self.imports(root, &mut Reports::default())? == initial,
                "review evidence changed during verification"
            );
        }
        Ok(())
    }
}
