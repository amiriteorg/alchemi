//! Compiler evidence for pinned Cargo test targets, independent of libtest.
pub mod read;
use super::{Backend, Runner, RustBuild, fixture_pins, sources_at};
use alchemi_core::{
    fingerprint,
    rust_check::{Attempt, evaluate},
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{io, path::PathBuf, process::ExitCode};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full local commit ID. Uncommitted files are ignored.
    #[arg(long)]
    head: String,
    /// Exact Cargo package to check with the frozen root lockfile.
    #[arg(long)]
    package: String,
    /// Additional pinned text fixture in the selected commit.
    #[arg(long, value_name = "PATH=SHA256")]
    fixture: Vec<String>,
    /// Immutable local Linux image containing Rust and preloaded dependencies.
    #[arg(long)]
    sandbox_image: String,
    /// Inspect the source selection without compiling anything.
    #[arg(long, conflicts_with = "docker_socket")]
    plan: bool,
    /// Snapshot from the reviewed rust-check plan. Required to execute.
    #[arg(long, required_unless_present = "plan")]
    snapshot: Option<String>,
    /// Run in two fresh 6 GiB Docker guests with the given local socket.
    #[arg(long, required_unless_present = "plan")]
    docker_socket: Option<PathBuf>,
}

fn snapshot(files: &super::Files, package: &str, head: &str, image: &str) -> (String, String) {
    let data = json!({"files":files,"package":package,"standalone":null}).to_string();
    (
        fingerprint(["rust-check/test/v1", head, image, &data]),
        data,
    )
}

pub fn run(args: Args) -> Result<ExitCode> {
    alchemi_sandbox::validate_image(&args.sandbox_image)?;
    let fixtures = fixture_pins(&args.fixture)?;
    let files = sources_at(&args.path, None, Some(&args.package), &args.head, &fixtures)?;
    let (snapshot, data) = snapshot(&files, &args.package, &args.head, &args.sandbox_image);
    ensure!(
        args.snapshot.as_ref().is_none_or(|pin| pin == &snapshot),
        "unexpected Rust check snapshot"
    );
    let mut attempts = Vec::new();
    if !args.plan {
        ensure!(
            args.snapshot.is_some(),
            "execution requires a reviewed snapshot"
        );
        let runner = Runner::new(
            args.sandbox_image.clone(),
            args.docker_socket.unwrap(),
            Backend::Docker,
        )?;
        for _ in 0..2 {
            let result = match runner.rust_tests(&data, RustBuild::Check) {
                Ok(bytes) => serde_json::from_slice::<Attempt>(&bytes).ok(),
                Err(err) if err.is::<alchemi_sandbox::ProcessDeadline>() => Some(Attempt::Deadline),
                Err(_) => None,
            };
            attempts.push(
                result
                    .filter(|a| a.valid(&files))
                    .unwrap_or(Attempt::Unavailable),
            );
        }
    }
    let outcome = evaluate(&attempts, &files);
    let mut doc = json!({
        "version":1,"kind":"cargoTestCheck","headCommit":args.head,"package":args.package,
        "image":args.sandbox_image,"buildProfile":"test","cargoJobs":2,"snapshotId":snapshot,
        "inputs":files.keys().collect::<Vec<_>>(),"fixtures":fixtures,
        "attempts":attempts.iter().map(Attempt::stage).collect::<Vec<_>>(),
        "status":outcome.status,"targets":outcome.targets,"diagnostics":outcome.diagnostics,
        "oomLimitMiB":outcome.oom,"lowSpaceLimitMiB":outcome.space,
        "unreadableRegistrySource":outcome.unreadable,"behavior":"unverified"
    });
    if let Some(candidate) = outcome.candidate {
        doc["largeCompilerCandidate"] = json!(candidate);
    }
    serde_json::to_writer_pretty(io::stdout().lock(), &doc)?;
    println!();
    Ok(ExitCode::from(match outcome.status {
        "notRun" | "checked" => 0,
        "diagnostics" => 1,
        _ => 2,
    }))
}
