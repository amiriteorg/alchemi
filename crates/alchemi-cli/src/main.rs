mod agent;
mod analyzers;
mod app_store;
mod arena;
mod audit;
mod autopilot;
mod index;
mod init;
mod inspect;
mod patch;
mod reading;
mod redact;
mod report;
mod rules;
mod sandbox;
mod sources;
mod xcode_test;

use alchemi_adapters::AnalyzerAdapter;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    version,
    about = "Local, deterministic security, quality and accessibility checks"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Review the packaged metadata of a built iOS app or IPA without launching it.
    AppStoreCheck(app_store::Args),
    /// Repeat XCTest and Swift Testing in disposable macOS guests.
    XcodeTest(xcode_test::Args),
    /// Compile or test local Tree-sitter rules from accepted specialist findings.
    #[command(subcommand)]
    Rules(rules::Command),
    /// Review cross-file behavior with exact symbol citations.
    Inspect(inspect::Args),
    /// Update a local SQLite graph of symbols, calls, imports and routes.
    Index(index::Args),
    /// Show static dependency paths from candidate tests to a source file.
    TraceTests(audit::change::trace::Args),
    /// Group requested files by nearest candidate test without running code.
    TestPlan(audit::change::trace::PlanArgs),
    /// List conventional Python test files at a local commit without importing them.
    TestInventory(audit::change::trace::inventory::Args),
    /// Check a committed Node command or Python generator twice per case in fresh offline guests.
    #[command(name = "command-test")]
    CliExamples(audit::change::command_test::Args),
    /// Repeat a locked Cargo package or one standalone Rust test file in Linux guests.
    RustTest(audit::change::rust_test::Args),
    /// Type-check a locked Cargo package's test targets twice in offline guests, without running tests.
    RustCheck(audit::change::rust_test::check::Args),
    /// Validate a pinned rust-check result from stdin against local Git. Never run Cargo.
    RustCheckRead(audit::change::rust_test::check::read::Args),
    /// Compare pinned Python suite inputs at a local commit without running tests.
    TestInputReview(audit::change::run_tests::review::Args),
    /// Compare current Python tests with two reviewed versions of a single input.
    TestInputImpact(audit::change::run_tests::impact::Args),
    /// Challenge a pinned Python test selection against independent contract examples.
    TestChallenge(audit::change::run_tests::challenge::Args),
    /// Prove an additive regression test against a missed Python mutation.
    TestStrengthen(audit::change::run_tests::challenge::regression::StrengthenArgs),
    /// Run selected Python test files twice in fresh isolated guests.
    RunTests(audit::change::run_tests::Args),
    /// Score local checks against versioned fixtures.
    #[command(subcommand)]
    Arena(arena::Command),
    /// Detect project markers and create .alchemi.toml without replacing existing files.
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Print the proposed file without writing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Inspect, pause or resume fix delivery in a trusted operator directory.
    Autopilot(autopilot::Args),
    /// Prove a repair for one failed outcome at an exact commit. No remote writes.
    Fix(audit::change::fix::Args),
    /// Track, list or release an independently reproduced flaky native test.
    #[command(subcommand)]
    Quarantine(audit::change::quarantine::Command),
    /// Reproduce a failed or incomplete committed CI check and classify its evidence.
    Triage(audit::change::triage::Args),
    /// Locate the first reproducible regression in local Git history.
    Bisect(audit::change::bisect::Args),
    /// Review committed changes or a full nightly snapshot and write a CI bundle.
    Ci(audit::change::ci::Args),
    /// Check a committed project against static or product quality requirements.
    Quality(audit::change::quality::Args),
    /// Print static finding locations for one exact local commit as JSON.
    Inventory(audit::change::inventory::Args),
    /// Render a committed Python-generated page twice and verify it in offline browsers.
    Render(audit::change::page::Args),
    /// Print file and image pins for review before enabling nightly npm checks.
    WorkspacePlan(audit::change::workspace::Args),
    /// Compare a pinned workspace plan to a commit without executing code or changing pins.
    WorkspaceReview(audit::change::workspace::ReviewArgs),
    /// Review local changes against a Git commit with built-in checks and optional isolated audits.
    Review(audit::change::Args),
    /// Pass or fail one commit and hand each new finding to its owner. Exit 0 passed, 1 failed, 2 broken.
    Gate(Box<audit::change::gate::Args>),
    /// Keep the bases of many gate runs in memory, for one user and on one local socket.
    #[cfg(unix)]
    Serve(audit::change::gate::serve::Args),
    /// Replace each credential that a change adds in a text from standard input, such as test output.
    Redact(redact::Args),
    /// Compare declared behavior with isolated examples and review the repository.
    Audit(Box<audit::Args>),
    /// Explore local pages and exercise visible controls on mobile and desktop without a contract.
    Explore(audit::explore::Args),
    /// Compare function behavior across two local projects, including nearby inputs.
    Compare(Box<audit::compare::Args>),
    /// Challenge project tests with isolated, repeatable changes to implementation logic.
    Challenge(audit::challenge::Args),
    /// Generate regression tests and prove they catch previously missed changes.
    Strengthen(audit::strengthen::Args),
    /// Generate or verify an in-memory repair against a failing audit. Never edit the checkout.
    Repair(audit::repair::Args),
    /// Internal, single-request bridge for the stdio MCP server.
    #[command(hide = true)]
    McpRequest {
        root: PathBuf,
        #[arg(long, requires = "docker_socket")]
        sandbox_image: Option<String>,
        #[arg(long, requires = "sandbox_image", visible_alias = "sandbox-endpoint")]
        docker_socket: Option<PathBuf>,
        /// Isolation backend chosen by the operator at startup.
        #[arg(long, value_enum, requires = "sandbox_image")]
        sandbox_backend: Option<crate::sandbox::Backend>,
    },
    /// Internal. Runs one sandbox stage in the virtual machine around this command.
    #[cfg(target_os = "linux")]
    #[command(hide = true, name = alchemi_sandbox::enclosure::COMMAND)]
    EnclosedStage {
        stage: String,
        image: String,
        statement: PathBuf,
    },
    /// Check web sources and languages selected by installed rules. Exit 0 clean, 1 findings, 2 incomplete.
    Scan {
        /// Directory to scan. In diff mode use the repository root.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Scan whole changed files relative to a Git commit, including untracked files.
        #[arg(long)]
        diff: Option<String>,
        #[arg(long, value_enum, default_value = "json")]
        format: Format,
        /// Select the scan schema. Version 2 includes platform hints.
        #[arg(long, value_enum, default_value = "1")]
        report_version: ReportVersion,
        /// Include SHA-256 for all selected sources in a built-in SARIF scan.
        #[arg(long)]
        include_source_hashes: bool,
        #[command(flatten)]
        analyzers: analyzers::Analyzers,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ReportVersion {
    #[value(name = "1")]
    V1,
    #[value(name = "2")]
    V2,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Json,
    Sarif,
}

fn run() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::AppStoreCheck(args) => app_store::run(args),
        Command::XcodeTest(args) => xcode_test::run(args),
        Command::Rules(cmd) => rules::run(cmd),
        Command::Arena(command) => arena::run(command),
        Command::Inspect(args) => inspect::run(args),
        Command::Index(args) => index::run(args),
        Command::TraceTests(args) => audit::change::trace::run(args),
        Command::TestPlan(args) => audit::change::trace::plan(args),
        Command::TestInventory(args) => audit::change::trace::inventory::run(args),
        Command::CliExamples(args) => audit::change::command_test::run(args),
        Command::RustCheckRead(args) => audit::change::rust_test::check::read::run(args),
        Command::RustCheck(args) => audit::change::rust_test::check::run(args),
        Command::RustTest(args) => audit::change::rust_test::run(args),
        Command::TestStrengthen(args) => audit::change::run_tests::challenge::regression::run(args),
        Command::TestChallenge(args) => audit::change::run_tests::challenge::run(args),
        Command::TestInputImpact(args) => audit::change::run_tests::impact::run(args),
        Command::TestInputReview(args) => audit::change::run_tests::review::run(args),
        Command::RunTests(args) => audit::change::run_tests::run(args),
        Command::Init { path, dry_run } => {
            init::run(&path, dry_run)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Autopilot(args) => autopilot::run(args),
        Command::Fix(args) => audit::change::fix::run(args),
        Command::Quarantine(cmd) => audit::change::quarantine::run(cmd),
        Command::Triage(args) => audit::change::triage::run(args),
        Command::Bisect(args) => audit::change::bisect::run(args),
        Command::Ci(args) => audit::change::ci::run(args),
        Command::Quality(args) => audit::change::quality::run(args),
        Command::Inventory(args) => audit::change::inventory::run(args),
        Command::Render(args) => audit::change::page::run(args),
        Command::WorkspacePlan(args) => audit::change::workspace::run(args),
        Command::WorkspaceReview(args) => audit::change::workspace::review(args),
        Command::Review(args) => audit::change::run(args),
        Command::Gate(args) => audit::change::gate::run(*args),
        #[cfg(unix)]
        Command::Serve(args) => audit::change::gate::serve::run(args),
        Command::Redact(args) => redact::run(args),
        Command::Audit(args) => audit::run(*args),
        Command::Explore(args) => audit::explore::run(args),
        Command::Compare(args) => audit::compare::run(*args),
        Command::Challenge(args) => audit::challenge::run(args),
        Command::Strengthen(args) => audit::strengthen::run(args),
        Command::Repair(args) => audit::repair::run(args),
        Command::McpRequest {
            root,
            sandbox_image,
            docker_socket,
            sandbox_backend,
        } => {
            let runner = sandbox_image
                .zip(docker_socket)
                .map(|(image, socket)| {
                    sandbox::Runner::new(image, socket, sandbox_backend.unwrap_or_default())
                })
                .transpose()?;
            agent::run(&root, runner.as_ref())
        }
        #[cfg(target_os = "linux")]
        Command::EnclosedStage {
            stage,
            image,
            statement,
        } => alchemi_sandbox::enclosure::supervise(&stage, &image, &statement).map(ExitCode::from),
        Command::Scan {
            path,
            diff,
            format,
            report_version,
            analyzers,
            include_source_hashes,
        } => scan(
            path,
            diff,
            format,
            report_version,
            analyzers,
            include_source_hashes,
        ),
    }
}

fn scan(
    path: PathBuf,
    diff: Option<String>,
    format: Format,
    report_version: ReportVersion,
    analyzers: analyzers::Analyzers,
    include_source_hashes: bool,
) -> Result<ExitCode> {
    anyhow::ensure!(
        !include_source_hashes
            || (matches!(format, Format::Sarif) && analyzers.selected().is_empty()),
        "--include-source-hashes requires a built-in --format sarif scan without external analyzers"
    );
    let mut artifacts = include_source_hashes.then(report::Artifacts::default);
    let root = path
        .canonicalize()
        .with_context(|| format!("cannot open {}", path.display()))?;
    anyhow::ensure!(root.is_dir(), "the scan path must be a directory");
    let config = sources::config(&root)?;
    let mut adapter = rules::scanner(&root)?;
    let mut findings = Vec::new();
    let mut failures = Vec::new();
    let analyzers::Loaded {
        local,
        reports,
        reviews: inputs,
        dependencies,
    } = analyzers.load(&root, false)?;
    let files = sources::files(&root, diff.as_deref(), &adapter, reports)?;
    if files.is_empty() && (!local.active() || diff.is_some()) {
        eprintln!("alchemi: no supported files selected");
    }
    for (file, imported) in files {
        findings.extend(imported);
        if !adapter.supports(&file) {
            continue;
        }
        let source =
            sources::read(&root.join(&file)).with_context(|| format!("cannot read {file:?}"))?;
        if let Some(manifest) = &mut artifacts {
            manifest.add(&file, &source)?;
        }
        match reading::reading(&file, || adapter.analyze(&file, &source, &config)) {
            Ok(list) => findings.extend(list),
            Err(error) => failures.push(format!("cannot analyze {file:?}: {error:#}")),
        }
    }
    // Name every unreadable file at once. A partial scan still has no findings
    // to report, since a caller could mistake them for the whole list.
    let more = failures.len().saturating_sub(20);
    failures.truncate(20);
    if more > 0 {
        failures.push(format!("and {more} more files"));
    }
    anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
    findings.sort_by(|a, b| {
        (&a.location.file, a.location.start_line).cmp(&(&b.location.file, b.location.start_line))
    });
    analyzers.reviews.check_imports(&root, &inputs)?;
    analyzers.check_dependencies(&root, &dependencies)?;
    local.check(&root)?;
    anyhow::ensure!(
        adapter.policy == rules::scanner(&root)?.policy,
        "local rules changed during scan"
    );
    let mut stdout = io::stdout().lock();
    match format {
        Format::Json => match report_version {
            ReportVersion::V1 => serde_json::to_writer_pretty(&mut stdout, &findings)?,
            ReportVersion::V2 => serde_json::to_writer_pretty(
                &mut stdout,
                &alchemi_core::report::ReportV2::new(&findings),
            )?,
        },
        Format::Sarif => {
            let mut output = report::sarif(&findings, report_version);
            if let Some(manifest) = artifacts {
                manifest.attach(&mut output, &root, diff.as_deref(), &adapter)?;
                // Keep the report importable including its trailing newline.
                let data = serde_json::to_vec_pretty(&output)?;
                anyhow::ensure!(
                    data.len() < 2 * 1024 * 1024,
                    "hashed SARIF exceeds the 2 MiB import limit"
                );
                stdout.write_all(&data)?;
            } else {
                serde_json::to_writer_pretty(&mut stdout, &output)?;
            }
        }
    }
    writeln!(stdout)?;
    Ok(if findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn main() -> ExitCode {
    reading::limit_memory();
    run().unwrap_or_else(|error| {
        eprintln!("alchemi: {error:#}");
        ExitCode::from(2)
    })
}
