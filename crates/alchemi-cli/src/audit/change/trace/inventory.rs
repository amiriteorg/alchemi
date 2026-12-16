//! Inventory filename conventions without importing tests or inspecting the checkout.
use super::{base, inspect, snapshot, sources};
use crate::audit::execute;
use alchemi_core::audit::{Runtime, Status};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Local Git revision. Working changes are never included.
    #[arg(long)]
    head: String,
    /// Restrict filenames to a visible relative directory containing Python files.
    #[arg(long)]
    directory: Option<String>,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    let head = base::resolve(&root, &args.head)?;
    let input = snapshot(&root, Some(&head))?;
    let files = execute::select_runtime(Runtime::Python, &input, false)?;
    let prefix = args
        .directory
        .as_ref()
        .map_or_else(String::new, |d| format!("{d}/"));
    if let Some(dir) = &args.directory {
        ensure!(
            sources::valid_relative_path(dir) && files.keys().any(|p| p.starts_with(&prefix)),
            "expected a visible relative directory containing Python files"
        );
    }
    // A tests/ directory can also hold fixtures, helpers and package markers.
    // Include unittest's default test*.py and pytest's additional *_test.py.
    let tests: Vec<_> = files
        .keys()
        .copied()
        .filter(|p| {
            let name = p.rsplit('/').next().unwrap_or_default();
            p.starts_with(&prefix) && (name.starts_with("test") || name.ends_with("_test.py"))
        })
        .collect();
    ensure!(
        tests.iter().map(|p| p.len()).sum::<usize>() <= 512 * 1024,
        "inventory paths exceed 512 KiB, narrow --directory"
    );
    let bytes = serde_json::to_vec(&json!({
        "version":1,"kind":"pythonTestInventory","headCommit":head,
        "snapshotId":inspect::identity(&input),"directory":args.directory,
        "behavior":Status::Unverified,"total":tests.len(),"tests":tests
    }))?;
    ensure!(
        bytes.len() < 1024 * 1024,
        "inventory exceeds 1 MiB, narrow --directory"
    );
    ensure!(
        head == base::resolve(&root, &args.head)?,
        "revision changed during inventory"
    );
    let mut out = io::stdout().lock();
    out.write_all(&bytes)?;
    out.write_all(b"\n")?;
    Ok(ExitCode::SUCCESS)
}
