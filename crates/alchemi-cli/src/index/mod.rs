mod store;

use crate::{reading::reading, sources};
use alchemi_adapters::index::Indexer;
use alchemi_core::{fingerprint, source_sha256};
use alchemi_graph::{impact, link_with_build};
use anyhow::{Context, Result, ensure};
use rusqlite::TransactionBehavior;
use serde::Serialize;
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
    /// Existing private cache directory outside the project.
    #[arg(long)]
    cache: PathBuf,
    /// Limit output to this relative source, its dependents and affected tests.
    #[arg(long)]
    focus: Option<String>,
    /// Return counts and impact without individual syntax sites.
    #[arg(long)]
    summary: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    version: u8,
    snapshot_id: String,
    indexed: usize,
    parsed: usize,
    reused: usize,
    removed: usize,
    symbols: usize,
    imports: usize,
    calls: usize,
    routes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    focus: Option<String>,
    impact: alchemi_core::audit::Impact,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<alchemi_graph::Files>,
}

pub(crate) fn snapshot(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    let mut bytes = 0;
    for (i, item) in
        sources::walk(root, &[".build", "Pods", "vendor", ".venv", "DerivedData"]).enumerate()
    {
        ensure!(i < 100_000, "index exceeds entry limit");
        let entry = item?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry
            .path()
            .strip_prefix(root)?
            .to_str()
            .context("non-UTF8 source path")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !Indexer::supports(&path) {
            continue;
        }
        ensure!(sources::valid_relative_path(&path), "invalid source path");
        let source = sources::read(entry.path())?;
        bytes += path.len() + source.len();
        ensure!(
            files.len() < 20_000 && bytes <= 64 * 1024 * 1024,
            "index exceeds project size limit"
        );
        files.insert(path, source);
    }
    Ok(files)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(root.is_dir(), "expected a project directory");
    let mut db = store::open(&root, &args.cache)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let input = snapshot(&root)?;
    if let Some(path) = &args.focus {
        ensure!(
            input.contains_key(path),
            "focus must name an indexed source"
        );
    }
    let mut cache = store::Cache::load(&tx)?;
    let mut changed: BTreeSet<_> = cache
        .files
        .keys()
        .filter(|p| !input.contains_key(*p))
        .cloned()
        .collect();
    let removed = changed.len();
    cache.files.retain(|p, _| input.contains_key(p));
    cache.digests.retain(|p, _| input.contains_key(p));
    let mut parser = Indexer::default();
    let mut sites = 0;
    for (path, source) in &input {
        let digest = source_sha256(source.as_bytes());
        if cache.digests.get(path) != Some(&digest) {
            let facts = reading(path, || parser.extract(path, source))
                .with_context(|| format!("cannot index {path:?}"))?;
            cache.files.insert(path.clone(), facts);
            cache.digests.insert(path.clone(), digest);
            changed.insert(path.clone());
        }
        sites += cache.files[path].len();
        ensure!(sites <= 500_000, "project has too many graph sites");
    }
    let parsed = changed.len() - removed;
    let snapshot_id = fingerprint(
        cache
            .digests
            .iter()
            .flat_map(|(p, h)| [p.as_str(), h.as_str()]),
    );
    let build = alchemi_graph::build::Build::from_sources(&input).map_err(anyhow::Error::msg)?;
    link_with_build(&mut cache.files, &build).map_err(anyhow::Error::msg)?;
    let mut updated = cache.save(&tx)?;
    let focus = args.focus.is_some();
    let seeds = args
        .focus
        .clone()
        .map(|p| BTreeSet::from([p]))
        .unwrap_or(changed);
    if focus {
        updated.clear();
    }
    let impact = impact(&cache.files, updated, seeds);
    let mut report = Report {
        version: 1,
        snapshot_id,
        indexed: input.len(),
        parsed,
        reused: input.len() - parsed,
        removed,
        symbols: cache.files.values().map(|f| f.symbols.len()).sum(),
        imports: cache.files.values().map(|f| f.imports.len()).sum(),
        calls: cache.files.values().map(|f| f.calls.len()).sum(),
        routes: cache.files.values().map(|f| f.routes.len()).sum(),
        focus: args.focus,
        impact,
        files: None,
    };
    if !args.summary {
        if focus {
            let slice: BTreeSet<_> = report
                .impact
                .changed
                .iter()
                .chain(&report.impact.dependents)
                .chain(&report.impact.tests)
                .collect();
            cache.files.retain(|p, _| slice.contains(p));
        }
        report.files = Some(cache.files);
    }
    // Never commit a partial update if parsing, linking or the checkout changed.
    ensure!(input == snapshot(&root)?, "inputs changed while indexing");
    tx.commit()?;
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &report)?;
    writeln!(output)?;
    Ok(ExitCode::SUCCESS)
}
