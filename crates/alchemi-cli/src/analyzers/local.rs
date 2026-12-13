//! Optional scanner stages share the existing Docker boundary and report adapters.
use super::{Analyzers, relative};
use crate::{sandbox::Runner, sources};
use alchemi_adapters::reports::Reports;
use alchemi_core::source_sha256;
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use std::{
    collections::BTreeMap,
    fmt::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(super) enum Tool {
    Apple,
    Semgrep,
    Gitleaks,
    Swiftlint,
    Osv,
}

impl Tool {
    fn stage(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::Semgrep => "semgrep",
            Self::Gitleaks => "gitleaks",
            Self::Swiftlint => "swiftlint",
            Self::Osv => "osv",
        }
    }

    fn accepts(self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap();
        match self {
            Self::Apple => alchemi_adapters::reports::apple::supported(path),
            Self::Semgrep => !matches!(name, ".semgrepignore" | ".gitignore" | ".semgrepconfig"),
            Self::Gitleaks => true,
            Self::Swiftlint => name.ends_with(".swift"),
            Self::Osv => matches!(
                name,
                "Package.resolved"
                    | "package-lock.json"
                    | "yarn.lock"
                    | "pnpm-lock.yaml"
                    | "Cargo.lock"
                    | "requirements.txt"
                    | "go.mod"
                    | "Gemfile.lock"
                    | "composer.lock"
                    | "poetry.lock"
                    | "Pipfile.lock"
                    | "uv.lock"
            ),
        }
    }
}

#[derive(Args)]
pub(super) struct Local {
    /// Run one local analyzer in an isolated container. Repeat for different tools.
    #[arg(long, value_enum, requires_all = ["analyzer_image", "analyzer_socket"])]
    run_analyzer: Vec<Tool>,
    /// Trusted local scanner image ID (sha256:...). No pull.
    #[arg(long, requires = "run_analyzer")]
    analyzer_image: Option<String>,
    /// Absolute path to a local Docker socket for scanner stages.
    #[arg(long, requires = "run_analyzer")]
    analyzer_socket: Option<PathBuf>,
    /// Isolate the analyzer in Docker, rootless Docker or a Kata VM.
    #[arg(long, value_enum, requires = "run_analyzer")]
    analyzer_backend: Option<crate::sandbox::Backend>,
}

pub struct Inputs {
    tools: Vec<Tool>,
    hashes: BTreeMap<String, String>,
}

impl Inputs {
    pub fn active(&self) -> bool {
        !self.hashes.is_empty()
    }

    pub fn check(&self, root: &Path) -> Result<()> {
        if !self.active() {
            return Ok(());
        }
        let current = snapshot(root, &self.tools, |name| self.hashes.contains_key(name))?;
        ensure!(
            current.len() == self.hashes.len()
                && current
                    .iter()
                    .all(|(name, data)| self.hashes.get(name) == Some(&source_sha256(data))),
            "analyzer inputs changed during verification"
        );
        Ok(())
    }
}

fn snapshot(
    root: &Path,
    tools: &[Tool],
    include: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let mut size = 0;
    for name in sources::inventory(root)? {
        ensure!(
            !tools.contains(&Tool::Osv) || name.rsplit('/').next() != Some("Podfile.lock"),
            "local OSV scanning cannot cover Podfile.lock. Supply an offline report or select a SwiftPM-only root"
        );
        if !include(&name) && !tools.iter().any(|tool| tool.accepts(&name)) {
            continue;
        }
        ensure!(sources::valid_relative_path(&name), "invalid analyzer path");
        let body = sources::read_bytes(&root.join(&name)).context("cannot read analyzer input")?;
        size += name.len() + body.len();
        ensure!(
            files.len() < 4096 && size <= 16 * 1024 * 1024,
            "analyzer snapshot exceeds 4096 files or 16 MiB"
        );
        files.insert(name, body);
    }
    Ok(files)
}

impl Local {
    pub(super) fn has(&self, tool: Tool) -> bool {
        self.run_analyzer.contains(&tool)
    }

    pub(super) fn run(
        &self,
        root: &Path,
        args: &Analyzers,
        reports: &mut Reports,
    ) -> Result<Inputs> {
        let tools = &self.run_analyzer;
        if tools.is_empty() && reports.swift_targets().next().is_none() {
            return Ok(Inputs {
                tools: vec![],
                hashes: BTreeMap::new(),
            });
        }
        for (index, tool) in tools.iter().enumerate() {
            let imported = match tool {
                Tool::Apple => false,
                Tool::Gitleaks => args.gitleaks_report.is_some(),
                Tool::Semgrep => args.semgrep_report.is_some(),
                Tool::Swiftlint => args.swiftlint_report.is_some(),
                Tool::Osv => args.osv_report.is_some(),
            };
            ensure!(
                !imported && !tools[..index].contains(tool),
                "choose one source for each analyzer"
            );
        }
        let extra: std::collections::BTreeSet<_> = reports.swift_targets().collect();
        let files = snapshot(root, tools, |name| extra.contains(name))?;
        ensure!(
            !matches!(
                self.analyzer_backend,
                Some(crate::sandbox::Backend::MacosVm)
            ),
            "analyzers require a Linux guest"
        );
        for tool in tools {
            let runner = Runner::new(
                self.analyzer_image
                    .clone()
                    .context("missing analyzer image")?,
                self.analyzer_socket
                    .clone()
                    .context("missing analyzer socket")?,
                self.analyzer_backend.unwrap_or_default(),
            )?;
            let mut selected = BTreeMap::new();
            for (file, bytes) in &files {
                if tool.accepts(file) {
                    let mut hex = String::with_capacity(bytes.len() * 2);
                    for b in bytes {
                        write!(hex, "{b:02x}")?;
                    }
                    selected.insert(file.as_str(), hex);
                }
            }
            ensure!(!selected.is_empty(), "no eligible {} inputs", tool.stage());
            let data = runner
                .analyze(&serde_json::to_string(&selected)?, tool.stage())
                .with_context(|| format!(
                    "{} incomplete. Check image, local policies, offline databases and file limits",
                    tool.stage()
                ))?;
            let normalize = |raw: &str| {
                let name = relative(Path::new("/work"), raw)?;
                ensure!(
                    selected.contains_key(name.as_str()),
                    "diagnostic outside the analyzer snapshot"
                );
                Ok(name)
            };
            match tool {
                Tool::Apple => reports.apple(&data, &files),
                Tool::Gitleaks => reports.gitleaks(&data, normalize),
                Tool::Semgrep => reports.semgrep(&data, normalize),
                Tool::Swiftlint => reports.swiftlint(&data, normalize),
                Tool::Osv => reports.osv(&data, normalize),
            }
            .with_context(|| format!("invalid {} output", tool.stage()))?;
        }
        reports.check_swift(&files, self.has(Tool::Osv))?;
        Ok(Inputs {
            tools: tools.clone(),
            hashes: files
                .into_iter()
                .map(|(name, data)| (name, source_sha256(&data)))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn changed_and_added_files_invalidate_clean_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("file.ts");
        fs::write(&path, "original").unwrap();
        let input = Inputs {
            tools: vec![Tool::Semgrep],
            hashes: BTreeMap::from([("file.ts".into(), source_sha256(b"original"))]),
        };
        input.check(root).unwrap();
        fs::write(&path, "changed").unwrap();
        assert!(input.check(root).is_err());
        fs::write(&path, "original").unwrap();
        fs::write(root.join("new.js"), "").unwrap();
        assert!(input.check(root).is_err());
    }
}
