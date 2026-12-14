//! Read a stable source tree or local commit. Never open a cache or run project code.
use super::{Selection, base};
use crate::{index, inspect, sources};
use alchemi_adapters::index::Indexer;
use alchemi_core::{
    audit::Status,
    trace::{Plan, Report},
};
use alchemi_graph::{Files, build, imports, link_with_build, trace};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::{Path, PathBuf},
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

#[derive(clap::Args)]
pub struct PlanArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Relative implementation or test path. Repeat for up to 256 distinct files.
    #[arg(long, required = true)]
    focus: Vec<String>,
    /// Read a local Git revision, excluding working tree edits.
    #[arg(long)]
    head: Option<String>,
}

enum Query<'a> {
    Trace {
        focus: &'a str,
        test: Option<&'a str>,
    },
    Plan(BTreeSet<&'a str>),
}

pub fn run(args: Args) -> Result<ExitCode> {
    execute(
        args.path,
        args.head,
        Query::Trace {
            focus: &args.focus,
            test: args.test.as_deref(),
        },
    )
}

pub fn plan(args: PlanArgs) -> Result<ExitCode> {
    let paths: BTreeSet<_> = args.focus.iter().map(String::as_str).collect();
    ensure!(
        (1..=256).contains(&paths.len())
            && paths.len() == args.focus.len()
            && paths.iter().map(|p| p.len()).sum::<usize>() <= 65536,
        "expected 1 to 256 unique paths totaling at most 64 KiB"
    );
    execute(args.path, args.head, Query::Plan(paths))
}

pub(super) fn snapshot(root: &Path, head: Option<&str>) -> Result<super::Files> {
    match head {
        Some(id) => base::load(
            root,
            id,
            Selection {
                build: true,
                swift: true,
                ..Default::default()
            },
        ),
        None => index::snapshot(root),
    }
}

fn execute(path: PathBuf, head: Option<String>, query: Query<'_>) -> Result<ExitCode> {
    let root = path.canonicalize()?;
    ensure!(root.is_dir(), "expected a project directory");
    let resolve = || {
        head.as_deref()
            .map(|rev| base::resolve(&root, rev))
            .transpose()
    };
    let head_commit = resolve()?;
    let input = snapshot(&root, head_commit.as_deref())?;
    let supported = |path: &str| {
        sources::valid_relative_path(path)
            && input.contains_key(path)
            && !build::metadata(path)
            && !imports::declaration(path)
    };
    match &query {
        Query::Trace { focus, test } => {
            ensure!(supported(focus), "focus must name an implementation file");
            if let Some(test) = test {
                ensure!(
                    test != focus
                        && sources::valid_relative_path(test)
                        && input.contains_key(*test)
                        && trace::candidate(test),
                    "expected another indexed test file"
                );
            }
        }
        Query::Plan(paths) => ensure!(
            paths.iter().all(|p| supported(p)),
            "expected indexed source or test files"
        ),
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
    let snapshot_id = inspect::identity(&input);
    // Bound serialization before emitting anything, even for long shared paths.
    let mut json = io::Cursor::new(vec![0u8; 1024 * 1024 - 1].into_boxed_slice());
    match query {
        Query::Trace { focus, test } => {
            let (total, tests) = trace::paths(&files, focus, test).map_err(anyhow::Error::msg)?;
            serde_json::to_writer(
                &mut json,
                &Report {
                    version: 1,
                    snapshot_id,
                    head_commit: head_commit.clone(),
                    focus,
                    behavior: Status::Unverified,
                    total,
                    truncated: tests.len() < total,
                    tests,
                },
            )
        }
        Query::Plan(paths) => {
            let selection = trace::plan(&files, &paths).map_err(anyhow::Error::msg)?;
            serde_json::to_writer(
                &mut json,
                &Plan {
                    version: 1,
                    snapshot_id,
                    head_commit: head_commit.clone(),
                    behavior: Status::Unverified,
                    tests: selection.tests,
                    unlinked: selection.unlinked,
                },
            )
        }
    }
    .context("trace exceeds 1 MiB, narrow the selection")?;
    if head_commit.is_some() {
        ensure!(head_commit == resolve()?, "revision changed during trace");
    } else {
        ensure!(
            input == index::snapshot(&root)?,
            "inputs changed during trace"
        );
    }
    let mut output = io::stdout().lock();
    output.write_all(&json.get_ref()[..json.position() as usize])?;
    writeln!(output)?;
    Ok(ExitCode::SUCCESS)
}
