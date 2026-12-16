//! Read a stable source tree or local commit. Never open a cache or run project code.
mod comparison;
pub mod inventory;
use super::{Selection, base};
use crate::{index, inspect, sources};
use alchemi_adapters::index::Indexer;
use alchemi_core::{
    audit::Status,
    trace::{EmbeddedPython, EmbeddedSite, Plan, Report},
};
use alchemi_graph::{Files, build, imports, link_with_build, trace};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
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
    /// Also locate possible imports in Python subprocess scripts. Never selects tests.
    #[arg(long)]
    embedded_python: bool,
    /// Read a local Git revision, excluding working tree edits.
    #[arg(long)]
    head: Option<String>,
}

#[derive(clap::Args)]
pub struct PlanArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Relative implementation or test path. Repeat for up to 256 distinct files.
    #[arg(long, required_unless_present = "target", conflicts_with = "target")]
    focus: Vec<String>,
    /// Plan changed inputs on both sides of the merge-base diff with --head.
    #[arg(long, requires = "head")]
    target: Option<String>,
    /// Read a local Git revision, excluding working tree edits.
    #[arg(long)]
    head: Option<String>,
}

enum Query<'a> {
    Trace {
        focus: &'a str,
        test: Option<&'a str>,
        embedded_python: bool,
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
            embedded_python: args.embedded_python,
        },
    )
}

pub fn plan(args: PlanArgs) -> Result<ExitCode> {
    if let Some(target) = args.target {
        return comparison::run(&args.path, &target, &args.head.context("expected --head")?);
    }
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

fn links(input: &super::Files) -> Result<(Files, build::Build)> {
    let mut files = Files::new();
    let mut parser = Indexer::default();
    let mut count = 0;
    for (path, text) in input {
        let facts = parser
            .test_links(path, text)
            .with_context(|| format!("cannot trace {path:?}"))?;
        count += facts.len();
        ensure!(count <= 500_000, "too many graph sites");
        files.insert(path.clone(), facts);
    }
    let build = build::Build::from_sources(input).map_err(anyhow::Error::msg)?;
    link_with_build(&mut files, &build).map_err(anyhow::Error::msg)?;
    Ok((files, build))
}

fn group<'a>(
    files: &'a Files,
    paths: &BTreeSet<&'a str>,
    snapshot_id: String,
    head_commit: Option<String>,
) -> Result<Plan<'a>> {
    let selection = trace::plan(files, paths).map_err(anyhow::Error::msg)?;
    Ok(Plan {
        version: 1,
        snapshot_id,
        head_commit,
        behavior: Status::Unverified,
        tests: selection.tests,
        unlinked: selection.unlinked,
    })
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
        Query::Trace {
            focus,
            test,
            embedded_python,
        } => {
            ensure!(
                !embedded_python
                    || focus.ends_with(".py") && test.is_none_or(|t| t.ends_with(".py")),
                "embedded hints require Python files"
            );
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
    let (files, build) = links(&input)?;
    let snapshot_id = inspect::identity(&input);
    // Bound serialization before emitting anything, even for long shared paths.
    let mut json = io::Cursor::new(vec![0u8; 1024 * 1024 - 1].into_boxed_slice());
    match query {
        Query::Trace {
            focus,
            test,
            embedded_python,
        } => {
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
                    embedded_python: embedded_python
                        .then(|| embedded(&input, &build, focus, test))
                        .transpose()?,
                },
            )
        }
        Query::Plan(paths) => serde_json::to_writer(
            &mut json,
            &group(&files, &paths, snapshot_id, head_commit.clone())?,
        ),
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

fn embedded<'a>(
    input: &'a super::Files,
    build: &build::Build,
    focus: &str,
    selected: Option<&str>,
) -> Result<EmbeddedPython<'a>> {
    let mut modules = embedded_many(input, build, BTreeSet::from([focus]), selected)?;
    modules.remove(focus).context("missing trace focus")
}

// Resolve each script once, including imports that name several requested files.
pub(super) fn embedded_many<'a, 'f>(
    input: &'a super::Files,
    build: &build::Build,
    focuses: BTreeSet<&'f str>,
    selected: Option<&str>,
) -> Result<BTreeMap<&'f str, EmbeddedPython<'a>>> {
    let mut modules: BTreeMap<_, _> = focuses.into_iter().map(|f| (f, BTreeSet::new())).collect();
    if modules.is_empty() {
        return Ok(BTreeMap::new());
    }
    let known = input.keys().cloned().collect();
    let mut count = 0;
    for (test, text) in input {
        if (modules.len() == 1 && modules.contains_key(test.as_str()))
            || !test.ends_with(".py")
            || !trace::candidate(test)
            || selected.is_some_and(|p| p != test)
        {
            continue;
        }
        for hint in alchemi_adapters::python::embedded::extract(text)? {
            count += 1;
            ensure!(count <= 500_000, "too many embedded imports");
            if let Some(target) =
                trace::embedded_target(build, &known, test, &hint.directory, &hint.module)
                && target != *test
                && let Some(sites) = modules.get_mut(target.as_str())
            {
                sites.insert(EmbeddedSite {
                    test,
                    call_line: hint.call_line,
                    launch_line: hint.launch_line,
                    import_line: hint.import_line,
                });
            }
        }
    }
    Ok(modules
        .into_iter()
        .map(|(focus, sites)| {
            (
                focus,
                EmbeddedPython {
                    total: sites.len(),
                    truncated: sites.len() > 50,
                    sites: sites.into_iter().take(50).collect(),
                },
            )
        })
        .collect())
}

pub(super) fn inventory(input: &super::Files, report: &super::Report) -> Result<Vec<u8>> {
    ensure!(report.unparsed.is_empty(), "incomplete inventory");
    let focuses: BTreeSet<_> = report
        .findings
        .iter()
        .filter(|f| f.rule == "testing.no-import" && f.file.ends_with(".py"))
        .map(|f| f.file.as_str())
        .collect();
    ensure!(focuses.len() <= 10_000, "too many trace targets");
    let build = build::Build::for_contract(input, None);
    let modules = embedded_many(input, &build, focuses, None)?;
    let data = alchemi_core::trace::EmbeddedInventory {
        version: 1,
        head_commit: report
            .head_commit
            .as_deref()
            .context("missing nightly commit")?,
        snapshot_id: &report.snapshot_id,
        behavior: Status::Unverified,
        modules,
    };
    let mut out = io::Cursor::new(vec![0u8; 2 * 1024 * 1024].into_boxed_slice());
    serde_json::to_writer(&mut out, &data)?;
    Ok(out.get_ref()[..out.position() as usize].to_vec())
}
