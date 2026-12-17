mod dependency;
mod imports;
mod local;
use crate::sources;
use alchemi_adapters::reports::Reports;
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use local::Tool;
pub(crate) use local::{encode, swift_sources, validate_swift};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Args)]
pub struct Analyzers {
    #[command(flatten)]
    local: local::Local,
    /// Run Node with this trusted TypeScript lib/typescript.js and the root tsconfig.json.
    #[arg(long, value_name = "COMPILER_JS")]
    typescript: Option<PathBuf>,
    /// Merge a previously generated Gitleaks JSON report.
    #[arg(long, value_name = "JSON")]
    gitleaks_report: Option<PathBuf>,
    /// Merge a previously generated Semgrep JSON report.
    #[arg(long, value_name = "JSON")]
    semgrep_report: Option<PathBuf>,
    /// Import a local Periphery JSON report, without running a build.
    #[arg(long, value_name = "JSON", conflicts_with = "with_periphery")]
    periphery_report: Option<PathBuf>,
    /// Import SwiftLint JSON for local Swift sources.
    #[arg(long, value_name = "JSON")]
    swiftlint_report: Option<PathBuf>,
    /// Merge a previously generated OSV-Scanner JSON report.
    #[arg(long, value_name = "JSON")]
    osv_report: Option<PathBuf>,
    /// Import an offline Snyk Open Source JSON export for npm lockfiles.
    #[arg(long, value_name = "JSON")]
    snyk_report: Option<PathBuf>,
    /// Require the listed lockfiles (default) or all npm lockfiles in the inventory.
    #[arg(long, value_enum, requires = "snyk_report")]
    snyk_scope: Option<dependency::Scope>,
    /// Require a previous audit's snykInputs.id with the same report, files and scope.
    #[arg(long, value_name = "ID", requires = "snyk_report")]
    snyk_id: Option<String>,
    #[command(flatten)]
    pub reviews: Reviews,
}

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
enum Integrity {
    /// Match all artifacts in every supplied run, including files without findings.
    Listed,
    /// Also require every run to list every web source in the current inventory.
    Web,
}

#[derive(Args)]
pub struct Reviews {
    /// Require SHA-256 hashes and check them against the local checkout.
    #[arg(long, value_enum, requires = "sarif_report")]
    sarif_integrity: Option<Integrity>,
    /// Merge up to eight SARIF 2.1.0 exports, one path per option.
    #[arg(long, value_name = "SARIF")]
    sarif_report: Vec<PathBuf>,
    /// Import current GitHub PR inline comments from JSON. Requires a trusted Git root.
    #[arg(long, value_name = "JSON")]
    github_reviews: Option<PathBuf>,
    /// Require the reviewInputs.id from an audit with the same SARIF and GitHub inputs.
    #[arg(long, value_name = "ID")]
    review_id: Option<String>,
}

pub struct Loaded {
    pub local: local::Inputs,
    pub reports: Reports,
    pub reviews: Option<alchemi_core::audit::ReviewInputs>,
    pub dependencies: Option<alchemi_core::dependency::SnykInputs>,
}

impl Analyzers {
    pub fn selected(&self) -> Vec<&'static str> {
        [
            ("typescript", self.typescript.is_some()),
            ("apple", self.local.has(Tool::Apple)),
            ("swift-build", self.local.has(Tool::SwiftBuild)),
            (
                "periphery",
                self.periphery_report.is_some() || self.local.with_periphery,
            ),
            (
                "gitleaks",
                self.gitleaks_report.is_some() || self.local.has(Tool::Gitleaks),
            ),
            (
                "semgrep",
                self.semgrep_report.is_some() || self.local.has(Tool::Semgrep),
            ),
            (
                "swiftlint",
                self.swiftlint_report.is_some() || self.local.has(Tool::Swiftlint),
            ),
            (
                "osv",
                self.osv_report.is_some() || self.local.has(Tool::Osv),
            ),
            ("snyk", self.snyk_report.is_some()),
            ("sarif", !self.reviews.sarif_report.is_empty()),
            ("github", self.reviews.github_reviews.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, selected)| selected.then_some(name))
        .collect()
    }

    pub fn load(&self, root: &Path, suggestions: bool) -> Result<Loaded> {
        let mut reports = Reports::default();
        reports.suggestions = suggestions.then(Vec::new);
        let normalize = |path: &str| relative(root, path);
        if let Some(path) = &self.gitleaks_report {
            reports
                .gitleaks(
                    &sources::read(path).context("cannot read Gitleaks report")?,
                    normalize,
                )
                .context("invalid Gitleaks report")?;
        }
        if let Some(path) = &self.semgrep_report {
            reports
                .semgrep(
                    &sources::read(path).context("cannot read Semgrep report")?,
                    normalize,
                )
                .context("invalid Semgrep report")?;
        }
        if let Some(path) = &self.periphery_report {
            reports
                .periphery(
                    &sources::read(path).context("cannot read Periphery report")?,
                    normalize,
                )
                .context("invalid Periphery report")?;
        }
        if let Some(path) = &self.swiftlint_report {
            reports
                .swiftlint(
                    &sources::read(path).context("cannot read SwiftLint report")?,
                    normalize,
                )
                .context("invalid SwiftLint report")?;
        }
        if let Some(path) = &self.osv_report {
            reports
                .osv(
                    &sources::read(path).context("cannot read OSV report")?,
                    normalize,
                )
                .context("invalid OSV report")?;
        }
        if let Some(path) = &self.typescript {
            let output = typecheck(root, path)?;
            reports
                .typescript(&output, normalize)
                .context("invalid TypeScript diagnostics")?;
        }
        let dependencies = self.dependencies(root, &mut reports)?;
        let reviews = self.reviews.load(root, &mut reports)?;
        let local = self.local.run(root, self, &mut reports)?;
        Ok(Loaded {
            local,
            reports,
            reviews,
            dependencies,
        })
    }
}

impl Reviews {
    pub fn selected(&self) -> bool {
        !self.sarif_report.is_empty() || self.github_reviews.is_some() || self.review_id.is_some()
    }

    pub fn load(
        &self,
        root: &Path,
        reports: &mut Reports,
    ) -> Result<Option<alchemi_core::audit::ReviewInputs>> {
        let inputs = self.imports(root, reports)?;
        if let Some(expected) = &self.review_id {
            let actual = inputs
                .as_ref()
                .context("--review-id requires --sarif-report or --github-reviews")?;
            ensure!(
                &actual.id == expected,
                "review inputs changed since the previous audit"
            );
        }
        Ok(inputs)
    }
}

pub(crate) fn relative(root: &Path, raw: &str) -> Result<String> {
    ensure!(
        raw.len() <= 4096 && !raw.chars().any(char::is_control),
        "invalid diagnostic path"
    );
    let path = Path::new(raw);
    let rel = if path.is_absolute() {
        path.strip_prefix(root)
            .context("diagnostic outside scan root")?
    } else {
        path
    };
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::CurDir => (),
            Component::Normal(name) => {
                parts.push(name.to_str().context("invalid diagnostic path")?)
            }
            _ => bail!("diagnostic path must be inside scan root"),
        }
    }
    ensure!(!parts.is_empty(), "empty diagnostic path");
    Ok(parts.join("/"))
}

fn typecheck(root: &Path, compiler: &Path) -> Result<String> {
    let compiler = compiler
        .canonicalize()
        .context("cannot locate TypeScript compiler")?;
    ensure!(
        compiler.is_file() && compiler.extension().is_some_and(|ext| ext == "js"),
        "expected a TypeScript compiler file ending in .js"
    );
    sources::read(&root.join("tsconfig.json")).context("cannot read tsconfig.json")?;
    let mut child = Command::new("node")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "--max-old-space-size=1024",
            "--input-type=commonjs",
            "-e",
            include_str!("typecheck.cjs"),
            "--",
        ])
        .arg(compiler)
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start Node for TypeScript checking")?;
    const LIMIT: u64 = 2 * 1024 * 1024;
    let stdout = child.stdout.take().expect("piped stdout");
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.take(LIMIT + 1).read_to_end(&mut buf).map(|_| buf)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("TypeScript check exceeded 30 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("could not read compiler output"))??;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "TypeScript report exceeds 2 MiB limit"
    );
    let output = String::from_utf8(bytes).context("invalid compiler output")?;
    if !status.success() {
        if output == "references" {
            bail!("TypeScript project references are unsupported, scan a leaf project");
        }
        if let Ok(code) = output.parse::<u32>() {
            bail!(
                "TypeScript project error TS{code}, check tsconfig.json and installed dependencies"
            );
        }
        bail!("TypeScript compiler failed, check the compiler file and Node installation");
    }
    Ok(output)
}
