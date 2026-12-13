use super::{Analyzers, relative};
use crate::sources;
use alchemi_adapters::reports::Reports;
use alchemi_core::{dependency::SnykInputs, fingerprint, source_sha256};
use anyhow::{Context, Result, ensure};
use std::path::Path;

#[derive(Clone, Copy, clap::ValueEnum)]
pub(super) enum Scope {
    /// Require the lockfiles named in the export.
    Listed,
    /// Also require an export for every package-lock.json in the inventory.
    All,
}

impl Analyzers {
    pub(super) fn dependencies(
        &self,
        root: &Path,
        reports: &mut Reports,
    ) -> Result<Option<SnykInputs>> {
        let Some(path) = &self.snyk_report else {
            return Ok(None);
        };
        let report = sources::read(path).context("cannot read Snyk report")?;
        let scope = match self.snyk_scope.unwrap_or(Scope::Listed) {
            Scope::All => "all",
            Scope::Listed => "listed",
        };
        let paths = sources::inventory(root)?;
        let lockfiles = paths
            .iter()
            .filter(|p| p.as_str() == "package-lock.json" || p.ends_with("/package-lock.json"))
            .collect::<Vec<_>>();
        let mut parts = vec![
            "snyk-v1".to_owned(),
            scope.to_owned(),
            source_sha256(report.as_bytes()),
            lockfiles.len().to_string(),
        ];
        for file in &lockfiles {
            ensure!(
                sources::valid_relative_path(file),
                "unsupported npm lockfile path"
            );
            parts.push((*file).clone());
        }
        let read = |path: &str| -> Result<String> {
            ensure!(
                sources::valid_relative_path(path)
                    && paths.binary_search_by(|s| s.as_str().cmp(path)).is_ok(),
                "missing, ignored or symlinked npm input"
            );
            sources::read(&root.join(path)).context("cannot read npm input")
        };
        let projects = reports
            .snyk(&report, |raw| {
                let path = relative(root, raw)?;
                ensure!(
                    matches!(
                        path.rsplit('/').next(),
                        Some("package.json" | "package-lock.json")
                    ),
                    "expected an npm manifest or lockfile target"
                );
                let parent = path
                    .rsplit_once('/')
                    .map_or(String::new(), |(dir, _)| format!("{dir}/"));
                let lockfile = format!("{parent}package-lock.json");
                let manifest = read(&format!("{parent}package.json"))?;
                let lock = read(&lockfile)?;
                parts.extend([
                    lockfile.clone(),
                    source_sha256(manifest.as_bytes()),
                    source_sha256(lock.as_bytes()),
                ]);
                Ok((lockfile, manifest, lock))
            })
            .context("invalid Snyk dependency report")?;
        ensure!(
            scope != "all" || projects.len() == lockfiles.len(),
            "Snyk report omits one or more local npm lockfiles"
        );
        let id = fingerprint(parts.iter().map(String::as_str));
        ensure!(
            self.snyk_id.as_ref().is_none_or(|v| v == &id),
            "Snyk inputs changed since the previous audit"
        );
        Ok(Some(SnykInputs {
            id,
            scope,
            lockfiles: lockfiles.len(),
            unlisted: lockfiles
                .into_iter()
                .filter(|file| !projects.iter().any(|p| &p.lockfile == *file))
                .take(16)
                .cloned()
                .collect(),
            projects,
        }))
    }

    pub fn check_dependencies(&self, root: &Path, inputs: &Option<SnykInputs>) -> Result<()> {
        if let Some(previous) = inputs {
            let current = self
                .dependencies(root, &mut Reports::default())?
                .context("missing Snyk inputs")?;
            ensure!(
                current.id == previous.id,
                "Snyk inputs changed during verification"
            );
        }
        Ok(())
    }
}
