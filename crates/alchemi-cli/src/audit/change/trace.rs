//! Read a stable source tree or local commit. Never open a cache or run project code.
use super::{Selection, base};
use crate::{index, inspect, sources};
use alchemi_adapters::index::Indexer;
use alchemi_core::{audit::Status, trace::Report};
use alchemi_graph::{Files, build, imports, link_with_build, trace};
use anyhow::{Context, Result, ensure};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Relative implementation file to trace.
    #[arg(long)]
    focus: String,
    /// Return only paths from this relative test candidate.
    #[arg(long)]
    test: Option<String>,
    /// Read a local Git revision, excluding working tree edits.
    #[arg(long)]
    head: Option<String>,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(root.is_dir(), "expected a project directory");
    let resolve = || {
        args.head
            .as_deref()
            .map(|rev| base::resolve(&root, rev))
            .transpose()
    };
    let head_commit = resolve()?;
    let input = match &head_commit {
        Some(id) => base::load(
            &root,
            id,
            Selection {
                build: true,
                swift: true,
                ..Default::default()
            },
        )?,
        None => index::snapshot(&root)?,
    };
    let focus = &args.focus;
    ensure!(
        sources::valid_relative_path(focus)
            && input.contains_key(focus)
            && !build::metadata(focus)
            && !imports::declaration(focus),
        "focus must name an implementation file"
    );
    if let Some(test) = &args.test {
        ensure!(
            test != focus
                && sources::valid_relative_path(test)
                && input.contains_key(test)
                && trace::candidate(test),
            "expected another indexed test file"
        );
    }
    let mut files = Files::new();
    let mut parser = Indexer::default();
    let mut count = 0;
    for (path, text) in &input {
        let facts = parser
            .test_links(path, text)
            .with_context(|| format!("cannot trace {path:?}"))?;
        count += facts.len();
        ensure!(count <= 500_000, "too many graph sites");
        files.insert(path.clone(), facts);
    }
    let build = build::Build::from_sources(&input).map_err(anyhow::Error::msg)?;
    link_with_build(&mut files, &build).map_err(anyhow::Error::msg)?;
    let (total, tests) =
        trace::paths(&files, focus, args.test.as_deref()).map_err(anyhow::Error::msg)?;
    if head_commit.is_some() {
        ensure!(head_commit == resolve()?, "revision changed during trace");
    } else {
        ensure!(
            input == index::snapshot(&root)?,
            "inputs changed during trace"
        );
    }
    let report = Report {
        version: 1,
        snapshot_id: inspect::identity(&input),
        head_commit,
        focus,
        behavior: Status::Unverified,
        total,
        truncated: tests.len() < total,
        tests,
    };
    let json = serde_json::to_vec(&report)?;
    ensure!(
        json.len() < 1024 * 1024,
        "trace exceeds 1 MiB, select one test"
    );
    let mut output = io::stdout().lock();
    output.write_all(&json)?;
    writeln!(output)?;
    Ok(ExitCode::SUCCESS)
}
