//! Optional scanner stages share the configured isolation boundary and report adapters.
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
    SwiftBuild,
    Semgrep,
    Gitleaks,
    Swiftlint,
    Osv,
}

impl Tool {
    fn stage(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::SwiftBuild => "swift-build",
            Self::Semgrep => "semgrep",
            Self::Gitleaks => "gitleaks",
            Self::Swiftlint => "swiftlint",
            Self::Osv => "osv",
        }
    }

    fn accepts(self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap();
        match self {
            Self::SwiftBuild => {
                swift_path(path)
                    && (matches!(
                        name,
                        "Package.resolved" | "project.pbxproj" | "contents.xcworkspacedata"
                    ) || (name == "Contents.json" && path.contains(".xcassets/"))
                        || matches!(
                            name.rsplit_once('.').map(|(_, ext)| ext),
                            Some(
                                "swift"
                                    | "xcscheme"
                                    | "xcconfig"
                                    | "plist"
                                    | "xcprivacy"
                                    | "entitlements"
                                    | "strings"
                                    | "xcstrings"
                                    | "storyboard"
                                    | "xib"
                                    | "metal"
                                    | "h"
                                    | "c"
                                    | "m"
                                    | "mm"
                                    | "cpp"
                                    | "modulemap"
                                    | "png"
                                    | "jpg"
                                    | "pdf"
                                    | "svg"
                            )
                        ))
            }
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
    /// Run one local analyzer in an isolated guest. Repeat for different tools.
    #[arg(long, value_enum, requires_all = ["analyzer_image", "analyzer_socket"])]
    run_analyzer: Vec<Tool>,
    /// Trusted local scanner image ID (sha256:...). No pull.
    #[arg(long, requires = "run_analyzer")]
    analyzer_image: Option<String>,
    /// Absolute local engine socket or macOS VM bundle path.
    #[arg(long, requires = "run_analyzer", visible_alias = "analyzer-endpoint")]
    analyzer_socket: Option<PathBuf>,
    /// Select macos-vm for swift-build. Other analyzers use Linux guests.
    #[arg(long, value_enum, requires = "run_analyzer")]
    analyzer_backend: Option<crate::sandbox::Backend>,
    /// Also run Periphery on the resulting Swift index.
    #[arg(long, requires = "run_analyzer")]
    pub(super) with_periphery: bool,
    /// Relative .xcodeproj for swift-build. Defaults to the root Swift package.
    #[arg(long, requires_all=["xcode_scheme","run_analyzer"])]
    xcode_project: Option<String>,
    /// Shared scheme for the selected Xcode project.
    #[arg(long, requires = "xcode_project")]
    xcode_scheme: Option<String>,
    /// Compile for the generic iOS Simulator instead of macOS.
    #[arg(long, requires = "xcode_project")]
    ios_simulator: bool,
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

fn swift_path(path: &str) -> bool {
    !path.split('/').any(|p| {
        p.starts_with('.')
            || matches!(
                p,
                "DerivedData" | "xcuserdata" | "build" | "Pods" | "Carthage"
            )
    })
}

pub(crate) fn swift_sources(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    snapshot(root, &[Tool::SwiftBuild], |path| {
        swift_path(path) && path.ends_with(".xctestplan")
    })
}

pub(crate) fn encode(bytes: &[u8]) -> Result<String> {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(hex, "{b:02x}")?;
    }
    Ok(hex)
}

pub(crate) fn validate_swift(
    selected: &BTreeMap<&str, String>,
    project: Option<&str>,
    scheme: Option<&str>,
) -> Result<()> {
    if let Some(name) = scheme {
        ensure!(
            !name.trim().is_empty()
                && name.len() <= 128
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" _.-".contains(&c)),
            "expected a shared scheme"
        );
    }
    if let Some(project) = project {
        ensure!(
            sources::valid_relative_path(project)
                && !project.starts_with('-')
                && project.ends_with(".xcodeproj")
                && selected.contains_key(format!("{project}/project.pbxproj").as_str())
                && scheme.is_some(),
            "expected a local Xcode project and shared scheme"
        );
    } else {
        ensure!(
            selected.contains_key("Package.swift"),
            "Swift verification requires a root Package.swift or --xcode-project"
        );
    }
    ensure!(
        selected
            .keys()
            .any(|f| f.ends_with(".swift") && *f != "Package.swift"),
        "no Swift sources"
    );
    Ok(())
}

impl Local {
    pub(super) fn has(&self, tool: Tool) -> bool {
        self.run_analyzer.contains(&tool)
    }

    fn swift_request(&self, selected: &BTreeMap<&str, String>) -> Result<String> {
        validate_swift(
            selected,
            self.xcode_project.as_deref(),
            self.xcode_scheme.as_deref(),
        )?;
        Ok(serde_json::to_string(&serde_json::json!({
            "files": selected,
            "periphery": self.with_periphery,
            "project": self.xcode_project,
            "scheme": self.xcode_scheme,
            "simulator": self.ios_simulator,
        }))?)
    }

    pub(super) fn run(
        &self,
        root: &Path,
        args: &Analyzers,
        reports: &mut Reports,
    ) -> Result<Inputs> {
        let build = self.has(Tool::SwiftBuild);
        let mac = matches!(
            self.analyzer_backend,
            Some(crate::sandbox::Backend::MacosVm)
        );
        ensure!(
            build == mac && (!build || self.run_analyzer.len() == 1),
            "swift-build requires a dedicated --analyzer-backend macos-vm"
        );
        ensure!(
            build || !(self.with_periphery || self.xcode_project.is_some()),
            "build options require swift-build"
        );
        let tools = &self.run_analyzer;
        if tools.is_empty() && reports.swift_targets().next().is_none() {
            return Ok(Inputs {
                tools: vec![],
                hashes: BTreeMap::new(),
            });
        }
        for (index, tool) in tools.iter().enumerate() {
            let imported = match tool {
                Tool::Apple | Tool::SwiftBuild => false,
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
                    if build && file.ends_with(".swift") {
                        std::str::from_utf8(bytes).context("Swift input must be UTF-8")?;
                    }
                    selected.insert(file.as_str(), encode(bytes)?);
                }
            }
            ensure!(!selected.is_empty(), "no eligible {} inputs", tool.stage());
            let request = if build {
                self.swift_request(&selected)?
            } else {
                serde_json::to_string(&selected)?
            };
            let data = runner.analyze(&request, tool.stage()).with_context(|| {
                format!(
                    "{} incomplete. Check image, local policies, offline databases and file limits",
                    tool.stage()
                )
            })?;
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
                Tool::SwiftBuild => reports.swift_build(
                    &data,
                    &source_sha256(request.as_bytes()),
                    |path| selected.contains_key(path),
                    self.with_periphery,
                ),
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
