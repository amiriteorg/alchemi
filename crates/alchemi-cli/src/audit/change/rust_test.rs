//! Select immutable Git inputs before starting either offline Rust guest.
pub mod check;
use super::{Files, base};
use crate::{
    sandbox::{Backend, Runner, RustBuild},
    sources,
};
use alchemi_core::{
    audit::Status,
    fingerprint,
    rust_test::{Attempt, GuardComparison, IgnoredReplay, Report, ReturnProbe, verdict},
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
    /// Use a 6 GiB guest with one Cargo job and reduced optimization. Requires its own snapshot.
    #[arg(long, requires = "package", conflicts_with_all = ["standalone", "large_build"])]
    lean_build: bool,
    /// Use Cargo's release profile in a 6 GiB guest. Requires its own snapshot.
    #[arg(long, requires = "package", conflicts_with_all = ["standalone", "large_build", "lean_build"])]
    release_build: bool,
    /// Replay the full suite including ignored tests twice. Requires its own snapshot.
    #[arg(long, conflicts_with = "probe_returns")]
    check_ignored: bool,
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
    /// Plan a different commit only when every staged file matches the pinned selection.
    #[arg(long, requires_all = ["plan", "snapshot"], conflicts_with = "docker_socket")]
    follow_head: Option<String>,
    /// Full local image ID with Python 3.11+, Rust and any offline dependencies.
    #[arg(long)]
    sandbox_image: String,
    /// Repeat this return probe in a second pinned image and compare private test identities.
    #[arg(long, requires = "probe_returns")]
    compare_image: Option<String>,
    /// Independently reviewed snapshot for --compare-image. Required to execute a comparison.
    #[arg(long, requires_all = ["compare_image", "snapshot"])]
    compare_snapshot: Option<String>,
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

fn sources_at(
    path: &std::path::Path,
    standalone: Option<&str>,
    package: Option<&str>,
    head: &str,
    pins: &BTreeMap<String, String>,
) -> Result<Files> {
    let root = path.canonicalize()?;
    ensure!(
        matches!(head.len(), 40 | 64)
            && head.bytes().all(|c| c.is_ascii_hexdigit())
            && base::resolve(&root, head)? == head,
        "expected a full local commit ID"
    );
    if let Some(name) = package {
        ensure!(
            (1..=64).contains(&name.len())
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "expected an exact Cargo package name"
        );
    }
    let tree = base::listing(&root, &["ls-tree", "-rz", head])?;
    let mut blobs = Vec::new();
    for row in tree.split_terminator('\0') {
        let (header, path) = row.split_once('\t').context("invalid Rust tree")?;
        let include = match standalone {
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
    if package.is_some() {
        ensure!(
            files.contains_key("Cargo.lock") && files.contains_key("Cargo.toml"),
            "expected root Cargo.toml and Cargo.lock"
        );
    }
    Ok(files)
}

pub fn run(args: Args) -> Result<ExitCode> {
    ensure!(
        args.follow_head.is_none()
            || (args.plan && args.docker_socket.is_none() && args.snapshot.is_some()),
        "--follow-head requires --plan and --snapshot"
    );
    alchemi_sandbox::validate_image(&args.sandbox_image)?;
    if let Some(image) = &args.compare_image {
        alchemi_sandbox::validate_image(image)?;
        ensure!(
            image != &args.sandbox_image,
            "comparison requires two different image IDs"
        );
        ensure!(
            args.plan || args.compare_snapshot.is_some(),
            "execution requires a reviewed --compare-snapshot"
        );
    }
    ensure!(
        !args.check_ignored || args.plan || args.snapshot.is_some(),
        "--check-ignored execution requires a reviewed --snapshot"
    );
    let (profile, build_profile, domain) = if args.release_build {
        (RustBuild::Release, Some("release"), "rust-tests/release/v1")
    } else if args.lean_build {
        (RustBuild::Lean, Some("lean"), "rust-tests/lean/v1")
    } else if args.large_build {
        (RustBuild::Large, Some("large"), "rust-tests/large/v1")
    } else {
        (RustBuild::Standard, None, "rust-tests/v1")
    };
    if let Some(name) = build_profile {
        ensure!(
            args.plan || args.snapshot.is_some(),
            "--{name}-build execution requires a reviewed --snapshot"
        );
    }
    ensure!(
        args.probe_returns.is_none() || args.plan || args.snapshot.is_some(),
        "--probe-returns execution requires a reviewed --snapshot"
    );
    let fixtures = fixture_pins(&args.fixture)?;
    let select = |head| {
        sources_at(
            &args.path,
            args.standalone.as_deref(),
            args.package.as_deref(),
            head,
            &fixtures,
        )
    };
    let mut files = select(&args.head)?;
    if let Some(target) = &args.follow_head {
        ensure!(target != &args.head, "expected a different Rust commit");
        ensure!(
            args.compare_image.is_none() || args.compare_snapshot.is_some(),
            "following a comparison requires both reviewed snapshots"
        );
        // Compare the entire guest file map, including the lockfile and fixtures.
        // Equal inputs produce the same instrumented payload in this process.
        ensure!(files == select(target)?, "Rust inputs changed");
    }
    let data =
        json!({"files":files,"package":args.package,"standalone":args.standalone}).to_string();
    let replay_data = args.check_ignored.then(|| {
        json!({
            "files":files,
            "package":args.package,
            "standalone":args.standalone,
            "checkIgnored":true
        })
        .to_string()
    });
    let probe = if let Some(file) = &args.probe_returns {
        let source = files
            .get(file)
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
        Some((file, lines, payload))
    } else {
        None
    };
    // Both pins cover the same bytes. Validate both before starting the first guest.
    let plan = |image: &str, head: &str| {
        let mut snapshot_id =
            fingerprint([domain, head, image, &args.min_tests.to_string(), &data]);
        if args.check_ignored {
            snapshot_id = fingerprint(["rust-ignored-replay/v1", &snapshot_id]);
        }
        let return_probe = probe.as_ref().map(|(file, lines, payload)| {
            snapshot_id = fingerprint(["rust-return-probe/v1", &snapshot_id, file, payload]);
            ReturnProbe {
                file: (*file).clone(),
                lines: lines.clone(),
                attempts: vec![],
                returned_early: vec![],
            }
        });
        Report {
            version: 1,
            head_commit: head.to_owned(),
            snapshot_id,
            image: image.to_owned(),
            package: args.package.clone(),
            standalone: args.standalone.clone(),
            min_tests: args.min_tests,
            build_profile,
            inputs: files.keys().cloned().collect(),
            fixtures: fixtures.clone(),
            return_probe,
            ignored_replay: args.check_ignored.then(|| IgnoredReplay {
                status: "notRun",
                attempts: vec![],
            }),
            attempts: vec![],
            behavior: Status::Unverified,
            reason: "notRun",
        }
    };
    let plans = |head: &str| {
        (
            plan(&args.sandbox_image, head),
            args.compare_image.as_deref().map(|image| plan(image, head)),
        )
    };
    let (mut original, mut alternative) = plans(&args.head);
    ensure!(
        args.snapshot
            .as_ref()
            .is_none_or(|pin| pin == &original.snapshot_id),
        "unexpected Rust snapshot"
    );
    if let Some(pin) = &args.compare_snapshot {
        ensure!(
            alternative.as_ref().is_some_and(|r| r.snapshot_id == *pin),
            "unexpected comparison snapshot"
        );
    }
    if let Some(target) = &args.follow_head {
        (original, alternative) = plans(target);
    }
    let execute = |report: &mut Report| -> Result<()> {
        let Some(socket) = &args.docker_socket else {
            return Ok(());
        };
        let runner = Runner::new(report.image.clone(), socket.clone(), Backend::Docker)?;
        enum Phase {
            Original,
            Probe,
            Replay,
        }
        let pair = |input: &str, phase: Phase| {
            (0..2)
                .map(|_| {
                    let result = match runner.rust_tests(input, profile) {
                        Ok(bytes) => serde_json::from_slice::<Attempt>(&bytes).ok(),
                        Err(error) => error
                            .downcast_ref::<alchemi_sandbox::ProcessDeadline>()
                            .map(|deadline| Attempt::RunnerDeadline {
                                limit_seconds: deadline.seconds(),
                            }),
                    };
                    result
                        .filter(Attempt::valid)
                        .filter(|a| a.matches_budget(build_profile.is_some()))
                        .filter(|a| match a {
                            Attempt::Complete {
                                control, returns, ..
                            } => {
                                control.is_some() == matches!(phase, Phase::Replay)
                                    && (matches!(phase, Phase::Probe) || returns.is_none())
                            }
                            _ => true,
                        })
                        .unwrap_or(Attempt::RunnerUnavailable)
                })
                .collect::<Vec<_>>()
        };
        report.attempts = pair(&data, Phase::Original);
        if let (Some(probe), Some((_, _, input))) = (&mut report.return_probe, &probe)
            && verdict(&report.attempts, args.min_tests).0 == Status::Passed
        {
            probe.attempts = pair(input, Phase::Probe);
        }
        if let (Some(replay), Some(input)) = (&mut report.ignored_replay, &replay_data)
            && verdict(&report.attempts, args.min_tests).1 == "ignoredTests"
        {
            replay.attempts = pair(input, Phase::Replay);
        }
        (report.behavior, report.reason) =
            match (&mut report.return_probe, &mut report.ignored_replay) {
                (Some(probe), _) => probe.evaluate(&report.attempts, args.min_tests),
                (_, Some(replay)) => replay.evaluate(&report.attempts, args.min_tests),
                _ => verdict(&report.attempts, args.min_tests),
            };
        Ok(())
    };
    execute(&mut original)?;
    let behavior = if let Some(mut alternative) = alternative {
        execute(&mut alternative)?;
        let comparison = GuardComparison::compare(&original, &alternative);
        let status = match (original.behavior, alternative.behavior) {
            (Status::Failed, _) | (_, Status::Failed) => Status::Failed,
            (Status::Passed, Status::Passed)
                if matches!(comparison, GuardComparison::Matched { .. }) =>
            {
                Status::Passed
            }
            _ => Status::Unverified,
        };
        serde_json::to_writer_pretty(
            io::stdout().lock(),
            &json!({
                "version":1,"kind":"rustGuardComparison","original":original,"alternative":alternative,
                "comparison":comparison,"behavior":status,"verifiedPatch":false
            }),
        )?;
        status
    } else {
        serde_json::to_writer_pretty(io::stdout().lock(), &original)?;
        original.behavior
    };
    println!();
    Ok(ExitCode::from(match behavior {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified if args.plan => 0,
        Status::Unverified => 2,
    }))
}
