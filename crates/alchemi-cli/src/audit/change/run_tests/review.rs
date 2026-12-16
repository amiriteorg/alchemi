//! Static comparison of the non-Python inputs from an operator-pinned report.
use super::{
    Manifest, base, check_input, fixture_limit, fixtures, inspect, python, sources, trace,
    valid_mode,
};
use alchemi_core::strengthen::digest;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full local commit ID to compare with the approved inputs.
    #[arg(long)]
    head: String,
    /// Absolute path to a run-tests --diagnose report outside the checkout.
    #[arg(long)]
    report: PathBuf,
    /// Trusted SHA-256 of the exact approved report bytes.
    #[arg(long)]
    report_sha256: String,
    /// Include private relative paths for differences. Never used by MCP.
    #[arg(long)]
    show_paths: bool,
    /// Reconstruct the two selections of a pythonRegression report without running tests.
    #[arg(long, conflicts_with = "show_paths")]
    regression: bool,
}

pub(super) fn commit(root: &Path, id: &str) -> Result<()> {
    ensure!(
        matches!(id.len(), 40 | 64)
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && base::resolve(root, id)? == id,
        "expected a full local commit ID"
    );
    Ok(())
}

// Only the input scope is evidence here. No trial, verdict or diagnosis
// from this report can establish behavior or authorize execution.
pub(super) fn scope(report: &Value) -> Result<(Vec<String>, Option<Manifest>)> {
    ensure!(
        report["version"] == 1
            && report["backend"] == "docker"
            && report["diagnose"] == true
            && report.get("testReplay").is_none()
            && report.get("fixtureProbe").is_none()
            && report["tests"]
                .as_array()
                .is_some_and(|a| (1..=64).contains(&a.len())),
        "expected an ordinary Docker diagnostic report"
    );
    alchemi_sandbox::validate_image(report["image"].as_str().context("missing image")?)?;
    if let Some(paths) = report.get("pythonPaths") {
        let mut manifest = json!({"version":1,"fixtures":report["fixtures"]});
        manifest["pythonPaths"] = paths.clone();
        for group in ["shellSources", "imageTools", "packageFiles"] {
            if let Some(pins) = report.get(group) {
                manifest[group] = pins.clone();
            }
        }
        return Ok((
            vec![],
            Some(Manifest::read(serde_json::to_vec(&manifest)?.as_slice())?),
        ));
    }
    ensure!(
        report.get("shellSources").is_none()
            && report.get("imageTools").is_none()
            && report.get("packageFiles").is_none(),
        "scripts require a manifest"
    );
    let pins: BTreeMap<String, String> =
        serde_json::from_value(report["fixtures"].clone()).context("invalid fixtures")?;
    ensure!(
        pins.values().all(|v| !v.contains('=')),
        "invalid fixture hash"
    );
    Ok((
        pins.into_iter().map(|(p, h)| format!("{p}={h}")).collect(),
        None,
    ))
}

// Reconstruct runner options from an external report. Callers must also
// reproduce the full report on its approved commit before comparing runs.
pub(super) fn selection(
    report: &Value,
    input: &super::super::Files,
    root: &Path,
    head: &str,
    image: &str,
    socket: &Path,
    require_pass: bool,
) -> Result<(super::Args, Option<Manifest>)> {
    ensure!(
        report.get("generatedHelpers").is_none() && report.get("packageFiles").is_none(),
        "generated helper or package reports cannot authorize execution"
    );
    let (fixture, manifest) = scope(report)?;
    let snapshot_id = inspect::identity(input);
    ensure!(
        report["headCommit"] == head
            && report["snapshotId"] == snapshot_id
            && report["image"] == image
            && (!require_pass || report["status"] == "passed"),
        "expected a {} approval for this commit, snapshot and image",
        if require_pass { "passing" } else { "matching" }
    );
    let min_tests: u32 = serde_json::from_value(report["minTests"].clone())?;
    let framework: String = serde_json::from_value(report["framework"].clone())?;
    let flag = |name: &str| {
        report.get(name).map_or(Ok(false), |v| {
            v.as_bool().context("invalid diagnostic flag")
        })
    };
    let pytest_asyncio = flag("pytestAsyncio")?;
    ensure!(
        (1..=1_000_000).contains(&min_tests) && (!pytest_asyncio || framework == "pytest"),
        "invalid approved test options"
    );
    let test = report["tests"]
        .as_array()
        .context("missing tests")?
        .iter()
        .map(|t| serde_json::from_value(t["test"].clone()))
        .collect::<Result<_, _>>()?;
    Ok((
        super::Args {
            path: root.to_owned(),
            head: Some(head.to_owned()),
            snapshot_id,
            test,
            framework,
            pytest_asyncio,
            python_root: serde_json::from_value(report["pythonRoot"].clone())?,
            fixture,
            input_manifest: manifest.is_some(),
            generated_helpers: false,
            compare_generated_helpers: false,
            profile_unittest: false,
            probe_fixture: vec![],
            prior_input: None,
            input_from: None,
            diagnose: true,
            diagnose_inputs: flag("diagnoseInputs")?,
            failure_lines: flag("failureLines")?,
            replay_from: None,
            compare_cases: false,
            compare_image: None,
            compare_memory: None,
            regression_against: None,
            regression_snapshot_id: None,
            memory_limit: None,
            extended_image_check: false,
            pytest_range: None,
            pytest_suite_id: None,
            replay_snapshot_id: None,
            min_tests,
            sandbox_image: image.to_owned(),
            docker_socket: socket.to_owned(),
            sandbox_backend: super::Backend::Docker,
        },
        manifest,
    ))
}

#[derive(Default, Serialize)]
struct Counts {
    matched: usize,
    changed: usize,
    missing: usize,
    invalid: usize,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    commit(&root, &args.head)?;
    ensure!(
        args.report.is_absolute() && !args.report.canonicalize()?.starts_with(&root),
        "use an absolute report outside the checkout"
    );
    let text = sources::read(&args.report)?;
    ensure!(
        digest(&text) == args.report_sha256,
        "report digest mismatch"
    );
    let report = alchemi_adapters::openapi::unique_json(&text)
        .map_err(|_| anyhow::anyhow!("invalid diagnostic report"))?;
    if args.regression {
        return super::regression::review_inputs(&root, &args.head, &args.report_sha256, &report);
    }
    let base_id = report["headCommit"]
        .as_str()
        .context("missing approved commit")?;
    commit(&root, base_id)?;
    let (requested, manifest) = scope(&report)?;
    let manifest = manifest.as_ref();
    // Use the runner's role, path, digest and source selection checks.
    let approved = fixtures(&root, Some(base_id), &requested, manifest)?;
    ensure!(!approved.is_empty(), "no pinned inputs to review");
    {
        let input = trace::snapshot(&root, Some(base_id))?;
        ensure!(
            report["snapshotId"] == inspect::identity(&input),
            "approved snapshot mismatch"
        );
        let mut files = python(&input, manifest)?;
        let tests = report["tests"]
            .as_array()
            .context("missing tests")?
            .iter()
            .map(|t| t["test"].as_str().context("invalid test path"))
            .collect::<Result<Vec<_>>>()?;
        let python_root = report
            .get("pythonRoot")
            .map(|v| v.as_str().context("invalid Python root"))
            .transpose()?;
        super::select_tests(&files, &tests, python_root)?;
        ensure!(
            manifest.is_none_or(|m| m.image_tools.is_empty()) || tests.len() <= 4,
            "too many tests with image tools"
        );
        files.extend(approved.iter().map(|(p, s)| (p.as_str(), s.as_str())));
        super::execute::bounded_inputs(&files)?;
    }

    let tree = base::listing(&root, &["ls-tree", "-rz", &args.head])?;
    let mut blobs = Vec::new();
    let mut present = std::collections::BTreeSet::new();
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid tree")?;
        if approved.contains_key(path) {
            ensure!(present.insert(path), "ambiguous input");
            if let Some((mode, oid)) = header.split_once(" blob ")
                && valid_mode(manifest, path, mode)
            {
                blobs.push((path, oid));
            }
        }
    }
    // NUL is forbidden for every input kind. Use it to represent undecodable
    // text without losing the comparison of other pins.
    let current = base::read_blobs_with(&root, blobs, fixture_limit(manifest), |data, _| {
        Ok(String::from_utf8(data).unwrap_or_else(|_| "\0".to_owned()))
    })?;
    let (mut data, mut shell, mut tools) =
        (Counts::default(), Counts::default(), Counts::default());
    let mut packages = Counts::default();
    let mut differences = vec![];
    for (path, original) in &approved {
        let (group, counts) = if manifest.is_some_and(|m| m.image_tools.contains_key(path)) {
            ("imageTools", &mut tools)
        } else if manifest.is_some_and(|m| m.shell_sources.contains_key(path)) {
            ("shellSources", &mut shell)
        } else if manifest.is_some_and(|m| m.package_files.contains_key(path)) {
            ("packageFiles", &mut packages)
        } else {
            ("fixtures", &mut data)
        };
        let change = match current.get(path) {
            None if !present.contains(path.as_str()) => {
                counts.missing += 1;
                "missing"
            }
            Some(text) if text == original => {
                counts.matched += 1;
                continue;
            }
            Some(text) if !text.contains('\0') && check_input(manifest, path, text).is_ok() => {
                counts.changed += 1;
                "changed"
            }
            _ => {
                counts.invalid += 1;
                "invalid"
            }
        };
        differences.push(json!({"group":group,"path":path,"change":change}));
    }
    let matches = differences.is_empty();
    let mut result = json!({"version":1,"headCommit":args.head,"baseCommit":base_id,"reportSha256":args.report_sha256,
        "fixtures":data,"shellSources":shell,"imageTools":tools,"matches":matches,"behavior":"unverified","verifiedPatch":false});
    if manifest.is_some_and(|m| !m.package_files.is_empty()) {
        result["packageFiles"] = json!(packages);
    }
    if args.show_paths {
        result["paths"] = Value::Array(differences);
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(ExitCode::from(u8::from(!matches)))
}
