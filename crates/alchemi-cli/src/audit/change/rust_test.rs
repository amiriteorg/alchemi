//! Select immutable Git inputs before starting either offline Rust guest.
use super::{Files, base};
use crate::{
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::Status,
    fingerprint,
    rust_test::{Attempt, Report, ReturnProbe, verdict},
    strengthen::digest,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{collections::BTreeMap, io, path::PathBuf, process::ExitCode};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full local commit ID. The working tree and index are ignored.
    #[arg(long)]
    head: String,
    /// Compile exactly one self-contained file with rustc --test (edition 2024).
    #[arg(long, required_unless_present = "package", conflicts_with = "package")]
    standalone: Option<String>,
    /// Build this exact Cargo package's native tests from the root lockfile.
    #[arg(long)]
    package: Option<String>,
    /// Allow a larger offline Cargo guest. Execution requires the plan's --snapshot.
    #[arg(long, requires = "package", conflicts_with = "standalone")]
    large_build: bool,
    /// Stage a reviewed text fixture from the same commit (Cargo only, repeatable).
    #[arg(
        long,
        requires = "package",
        conflicts_with = "standalone",
        value_name = "PATH=SHA256"
    )]
    fixture: Vec<String>,
    /// Repeat with markers on opening test guards in this Rust input. Requires a snapshot to run.
    #[arg(long, value_name = "FILE")]
    probe_returns: Option<String>,
    /// Minimum number of passing tests required in each guest.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=10000))]
    min_tests: u32,
    /// Inspect input paths and snapshot identity without executing any code.
    #[arg(long, conflicts_with = "docker_socket")]
    plan: bool,
    /// Require the snapshot ID from a reviewed plan.
    #[arg(long)]
    snapshot: Option<String>,
    /// Full local image ID with Python 3.11+, Rust and any offline dependencies.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute path to a trusted local Docker socket. Enables isolated execution.
    #[arg(long, required_unless_present = "plan")]
    docker_socket: Option<PathBuf>,
}

fn visible(path: &str) -> bool {
    sources::valid_relative_path(path)
        && !path.split('/').any(|p| {
            p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "coverage")
        })
}

fn fixture_pins(values: &[String]) -> Result<BTreeMap<String, String>> {
    ensure!(values.len() <= 32, "expected at most 32 Cargo fixtures");
    let mut pins = BTreeMap::new();
    for value in values {
        let (path, hash) = value
            .rsplit_once('=')
            .context("expected fixture PATH=SHA256")?;
        ensure!(
            visible(path)
                && !alchemi_graph::build::metadata(path)
                && matches!(
                    path.rsplit_once('.').map(|(_, ext)| ext),
                    Some("json" | "txt" | "csv" | "ts")
                )
                && hash.len() == 64
                && hash
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
                && pins.insert(path.to_owned(), hash.to_owned()).is_none(),
            "invalid or repeated Cargo fixture pin"
        );
    }
    Ok(pins)
}

fn check_size(files: &Files) -> Result<()> {
    ensure!(
        files.iter().map(|(p, s)| p.len() + s.len()).sum::<usize>() <= 8 * 1024 * 1024,
        "Rust input exceeds 8 MiB"
    );
    Ok(())
}

fn sources_at(args: &Args, pins: &BTreeMap<String, String>) -> Result<Files> {
    let root = args.path.canonicalize()?;
    ensure!(
        matches!(args.head.len(), 40 | 64)
            && args.head.bytes().all(|c| c.is_ascii_hexdigit())
            && base::resolve(&root, &args.head)? == args.head,
        "expected a full local commit ID"
    );
    if let Some(name) = &args.package {
        ensure!(
            (1..=64).contains(&name.len())
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "expected an exact Cargo package name"
        );
    }
    let tree = base::listing(&root, &["ls-tree", "-rz", &args.head])?;
    let mut blobs = Vec::new();
    for row in tree.split_terminator('\0') {
        let (header, path) = row.split_once('\t').context("invalid Rust tree")?;
        let include = match &args.standalone {
            Some(target) => path == target && path.ends_with(".rs"),
            None => {
                pins.contains_key(path)
                    || path == "Cargo.lock"
                    || path.rsplit('/').next() == Some("Cargo.toml")
                    || path.ends_with(".rs")
                    || path.ends_with(".wgsl")
            }
        };
        if !include || !visible(path) {
            continue;
        }
        let (mode, oid) = header.split_once(" blob ").context("invalid Rust entry")?;
        if pins.contains_key(path) {
            ensure!(mode == "100644", "expected a non-executable Cargo fixture");
        }
        ensure!(
            matches!(mode, "100644" | "100755") && blobs.len() < 1000,
            "expected at most 1000 regular Rust inputs"
        );
        blobs.push((path, oid));
    }
    ensure!(!blobs.is_empty(), "missing Rust inputs");
    let files = base::read_blobs(&root, blobs, 2 * 1024 * 1024)?;
    check_size(&files)?;
    for (path, hash) in pins {
        let text = files.get(path).context("missing Cargo fixture")?;
        ensure!(
            text.len() <= 256 * 1024 && !text.contains('\0') && digest(text) == *hash,
            "invalid Cargo fixture size, content or digest"
        );
    }
    if args.package.is_some() {
        ensure!(
            files.contains_key("Cargo.lock") && files.contains_key("Cargo.toml"),
            "expected root Cargo.toml and Cargo.lock"
        );
    }
    Ok(files)
}

pub fn run(args: Args) -> Result<ExitCode> {
    alchemi_sandbox::validate_image(&args.sandbox_image)?;
    ensure!(
        !args.large_build || args.plan || args.snapshot.is_some(),
        "--large-build execution requires a reviewed --snapshot"
    );
    ensure!(
        args.probe_returns.is_none() || args.plan || args.snapshot.is_some(),
        "--probe-returns execution requires a reviewed --snapshot"
    );
    let fixtures = fixture_pins(&args.fixture)?;
    let mut files = sources_at(&args, &fixtures)?;
    let data =
        json!({"files":files,"package":args.package,"standalone":args.standalone}).to_string();
    let mut snapshot_id = fingerprint([
        if args.large_build {
            "rust-tests/large/v1"
        } else {
            "rust-tests/v1"
        },
        &args.head,
        &args.sandbox_image,
        &args.min_tests.to_string(),
        &data,
    ]);
    let mut probe_data = None;
    let mut return_probe = None;
    if let Some(file) = args.probe_returns {
        let source = files
            .get(&file)
            .filter(|_| file.ends_with(".rs"))
            .context("expected a selected Rust source")?;
        let (instrumented, lines) = alchemi_adapters::rust_returns::instrument(source)?;
        ensure!(
            instrumented.len() <= 2 * 1024 * 1024,
            "instrumented file exceeds 2 MiB"
        );
        files.insert(file.clone(), instrumented);
        check_size(&files)?;
        let payload = json!({
            "files":files,
            "package":args.package,
            "standalone":args.standalone,
            "returnProbe":lines.len()
        })
        .to_string();
        snapshot_id = fingerprint(["rust-return-probe/v1", &snapshot_id, &file, &payload]);
        probe_data = Some(payload);
        return_probe = Some(ReturnProbe {
            file,
            lines,
            attempts: vec![],
            returned_early: vec![],
        });
    }
    ensure!(
        args.snapshot.as_ref().is_none_or(|pin| pin == &snapshot_id),
        "unexpected Rust snapshot"
    );
    let mut attempts = Vec::new();
    if let Some(socket) = args.docker_socket {
        let runner = Runner::new(args.sandbox_image.clone(), socket, Backend::Docker)?;
        let pair = |input: &str, probing: bool| {
            (0..2)
                .map(|_| {
                    runner
                        .rust_tests(input, args.large_build)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Attempt>(&bytes).ok())
                        .filter(Attempt::valid)
                        .filter(|a| a.matches_budget(args.large_build))
                        .filter(|a| {
                            probing
                                || !matches!(
                                    a,
                                    Attempt::Complete {
                                        returns: Some(_),
                                        ..
                                    }
                                )
                        })
                        .unwrap_or(Attempt::RunnerUnavailable)
                })
                .collect::<Vec<_>>()
        };
        attempts = pair(&data, false);
        if let (Some(probe), Some(input)) = (&mut return_probe, probe_data)
            && verdict(&attempts, args.min_tests).0 == Status::Passed
        {
            probe.attempts = pair(&input, true);
        }
    }
    let (behavior, reason) = match &mut return_probe {
        Some(probe) => probe.evaluate(&attempts, args.min_tests),
        None => verdict(&attempts, args.min_tests),
    };
    let report = Report {
        version: 1,
        head_commit: args.head,
        snapshot_id,
        image: args.sandbox_image,
        package: args.package,
        standalone: args.standalone,
        min_tests: args.min_tests,
        build_profile: args.large_build.then_some("large"),
        inputs: files.into_keys().collect(),
        fixtures,
        return_probe,
        attempts,
        behavior,
        reason,
    };
    serde_json::to_writer_pretty(io::stdout().lock(), &report)?;
    println!();
    Ok(ExitCode::from(match behavior {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified if args.plan => 0,
        Status::Unverified => 2,
    }))
}
