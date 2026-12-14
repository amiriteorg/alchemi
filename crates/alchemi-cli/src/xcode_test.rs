//! Only the pinned companion can launch Xcode. No fallback to a local build.
mod journeys;

use crate::analyzers::{encode, swift_sources, validate_swift};
use alchemi_core::{
    source_sha256,
    xcode::{Observation, Policy, Report, Simulator, Status, Verdict},
};
use alchemi_sandbox::{MacVm, Runner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, process::ExitCode};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Shared scheme for the selected project or root Swift package.
    #[arg(long)]
    scheme: String,
    /// Relative .xcodeproj path. Defaults to the root Swift package.
    #[arg(long)]
    xcode_project: Option<String>,
    /// Absolute path to a stopped macOS VM bundle.
    #[arg(long)]
    sandbox_endpoint: PathBuf,
    /// Full sha256: pin for the macOS VM.
    #[arg(long)]
    sandbox_image: String,
    /// Full CoreSimulator device type ID. Repeat for up to three devices.
    #[arg(long, requires = "ios_runtime")]
    simulator: Vec<String>,
    /// Full CoreSimulator iOS runtime ID installed in the guest.
    #[arg(long, requires = "simulator")]
    ios_runtime: Option<String>,
    /// Use dark appearance on every selected simulator.
    #[arg(long, requires = "simulator")]
    dark: bool,
    /// Select the largest accessibility text size on every simulator.
    #[arg(long, requires = "simulator")]
    large_text: bool,
    /// Minimum number of cases required on every run.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=10000))]
    min_tests: u32,
    /// Per-test ceiling, rounded up to whole milliseconds.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=300000))]
    max_test_ms: Option<u32>,
    /// Require at least one test from a UI test bundle on each run.
    #[arg(long)]
    require_ui: bool,
    /// External JSON contract for generated UI tests and accessibility audits.
    #[arg(long, requires_all = ["xcode_project", "simulator"])]
    journeys: Option<PathBuf>,
}

fn identifier(value: &str, prefix: &str) -> bool {
    value.len() <= 128
        && value.len() > prefix.len()
        && value.starts_with(prefix)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
}

impl Args {
    fn destinations(&self) -> Result<Vec<Option<Simulator>>> {
        let Some(runtime) = &self.ios_runtime else {
            return Ok(vec![None]);
        };
        ensure!(
            identifier(runtime, "com.apple.CoreSimulator.SimRuntime.iOS-"),
            "invalid iOS runtime ID"
        );
        ensure!(
            (1..=3).contains(&self.simulator.len()),
            "choose one to three simulator types"
        );
        self.simulator
            .iter()
            .enumerate()
            .map(|(i, device)| {
                ensure!(
                    identifier(device, "com.apple.CoreSimulator.SimDeviceType.")
                        && !self.simulator[..i].contains(device),
                    "expected distinct simulator device type IDs"
                );
                Ok(Some(Simulator {
                    device: device.clone(),
                    runtime: runtime.clone(),
                    appearance: if self.dark { "dark" } else { "light" },
                    content_size: if self.large_text {
                        "accessibility-extra-extra-extra-large"
                    } else {
                        "large"
                    },
                }))
            })
            .collect()
    }
}

#[derive(Serialize)]
struct Request<'a> {
    files: &'a BTreeMap<&'a str, String>,
    project: Option<&'a str>,
    scheme: &'a str,
    simulator: Option<&'a Simulator>,
    attempt: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u8,
    digest: String,
    tests: Vec<Observation>,
}

fn validate(data: &[u8], digest: &str, lines: &BTreeMap<&str, usize>) -> Result<Vec<Observation>> {
    // Don't forward parser errors that can contain guest-controlled strings.
    let reply: Reply =
        serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("malformed Xcode evidence"))?;
    ensure!(
        reply.version == 1 && reply.digest == digest && (1..=10000).contains(&reply.tests.len()),
        "empty or stale Xcode evidence"
    );
    let mut previous = "";
    for test in &reply.tests {
        ensure!(
            test.id.len() == 64
                && test
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
                && test.id.as_str() > previous
                && test.duration_ms <= 300000,
            "invalid or repeated Xcode observation"
        );
        if let Some(loc) = &test.location {
            ensure!(
                test.status == Status::Failed
                    && loc.line > 0
                    && lines
                        .get(loc.file.as_str())
                        .is_some_and(|count| loc.line <= *count),
                "invalid Xcode failure location"
            );
        }
        previous = &test.id;
    }
    Ok(reply.tests)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let targets = args.destinations()?;
    let worker = MacVm::new(args.sandbox_image.clone(), args.sandbox_endpoint)?;
    let root = args
        .path
        .canonicalize()
        .context("missing Xcode project root")?;
    ensure!(root.is_dir(), "expected a project directory");
    let sources = swift_sources(&root)?;
    let plan = args
        .journeys
        .as_deref()
        .map(|path| {
            journeys::Plan::load(
                path,
                &root,
                args.xcode_project
                    .as_deref()
                    .context("missing Xcode project")?,
                &sources,
            )
        })
        .transpose()?;
    let mut files = BTreeMap::new();
    let mut lines = BTreeMap::new();
    for (name, data) in &sources {
        let data = match &plan {
            Some(plan) if *name == plan.source => plan.swift.as_bytes(),
            _ => data.as_slice(),
        };
        if name.ends_with(".swift") {
            lines.insert(
                name.as_str(),
                std::str::from_utf8(data)
                    .context("Swift input must be UTF-8")?
                    .lines()
                    .count(),
            );
        }
        files.insert(name.as_str(), encode(data)?);
    }
    let project = args.xcode_project.as_deref();
    validate_swift(&files, project, Some(&args.scheme))?;
    let policy = Policy {
        min_tests: args.min_tests,
        max_test_ms: args.max_test_ms,
        require_ui: args.require_ui || plan.is_some(),
    };
    let mut digests = Vec::new();
    let mut destinations = Vec::new();
    for simulator in targets {
        let mut execute = |attempt| {
            let input = serde_json::to_string(&Request {
                files: &files,
                project,
                scheme: &args.scheme,
                simulator: simulator.as_ref(),
                attempt,
            })?;
            let digest = source_sha256(input.as_bytes());
            let (status, data) = worker.execute(&tempfile::tempdir()?, &input, "xcode-test")?;
            ensure!(
                status.success(),
                "Xcode tests incomplete. Check VM pin, scheme, destination and worker limits"
            );
            let mut tests = validate(&data, &digest, &lines)?;
            if let Some(plan) = &plan {
                plan.recheck(&root)?;
                // Generated line numbers do not refer to lines in the checked-in placeholder.
                for test in &mut tests {
                    if test
                        .location
                        .as_ref()
                        .is_some_and(|loc| loc.file == plan.source)
                    {
                        test.location = None;
                    }
                }
            }
            digests.push(digest);
            Ok::<_, anyhow::Error>(tests)
        };
        let attempts = [execute(1)?, execute(2)?];
        let mut destination = policy.assess(simulator, attempts);
        if let Some(plan) = &plan {
            destination.require_probes(&plan.probes);
        }
        destinations.push(destination);
    }
    ensure!(
        sources == swift_sources(&root)?,
        "Xcode inputs changed during verification"
    );
    let snapshot = source_sha256(&serde_json::to_vec(&(
        "xcode-test-v1",
        &args.sandbox_image,
        &policy,
        digests,
    ))?);
    let report = Report::new(snapshot, args.sandbox_image, policy, destinations);
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(ExitCode::from(match report.verdict {
        Verdict::Passed => 0,
        Verdict::Failed => 1,
        Verdict::Unverified => 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reject_unknown_or_unbound_guest_data_without_echoing_it() {
        let lines = BTreeMap::from([("A.swift", 2)]);
        let digest = "b".repeat(64);
        let mut row = json!({"status":"Failed","id":"a".repeat(64),"ui":false,
            "durationMs":10,"location":{"file":"A.swift","line":2}});
        let check = |test: &serde_json::Value| {
            let bytes =
                serde_json::to_vec(&json!({"version":1,"digest":digest,"tests":[test]})).unwrap();
            validate(&bytes, &digest, &lines)
        };
        assert!(check(&row).is_ok());
        for (field, invalid) in [
            ("id", json!("A".repeat(64))),
            ("ui", json!(0)),
            ("durationMs", json!(300001)),
            ("location", json!({"file":"PRIVATE.swift","line":1})),
            ("status", json!("Passed")),
            ("status", json!("PRIVATE")),
            ("unknown", json!("PRIVATE")),
        ] {
            let mut bad = row.clone();
            bad[field] = invalid;
            let error = check(&bad).err().expect("invalid reply accepted");
            assert!(!format!("{error:#}").contains("PRIVATE"));
        }
        row["location"]["line"] = json!(0);
        assert!(check(&row).is_err());
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod simulator;
