mod report;
mod sources;

use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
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
    about = "Local, deterministic code quality and accessibility checks"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check JavaScript, TypeScript and JSX. Exit 0 clean, 1 findings, 2 incomplete.
    Scan {
        /// Directory to scan. In diff mode use the repository root.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Scan whole changed files relative to a Git commit, including untracked files.
        #[arg(long)]
        diff: Option<String>,
        #[arg(long, value_enum, default_value = "json")]
        format: Format,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Json,
    Sarif,
}

fn run() -> Result<ExitCode> {
    let Command::Scan { path, diff, format } = Cli::parse().command;
    let root = path
        .canonicalize()
        .with_context(|| format!("cannot open {}", path.display()))?;
    anyhow::ensure!(root.is_dir(), "the scan path must be a directory");
    let config = sources::config(&root)?;
    let mut adapter = WebSyntax::default();
    let mut findings = Vec::new();
    let files = sources::files(&root, diff.as_deref(), &adapter)?;
    if files.is_empty() {
        eprintln!("alchemi: no supported files selected");
    }
    for file in files {
        let source =
            sources::read(&root.join(&file)).with_context(|| format!("cannot read {file:?}"))?;
        findings.extend(
            adapter
                .analyze(&file, &source, &config)
                .with_context(|| format!("cannot analyze {file:?}"))?,
        );
    }
    let mut stdout = io::stdout().lock();
    match format {
        Format::Json => serde_json::to_writer_pretty(&mut stdout, &findings)?,
        Format::Sarif => serde_json::to_writer_pretty(&mut stdout, &report::sarif(&findings))?,
    }
    writeln!(stdout)?;
    Ok(if findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("alchemi: {error:#}");
        ExitCode::from(2)
    })
}
