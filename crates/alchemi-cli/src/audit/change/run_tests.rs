//! Repeat an explicit selection. This cannot satisfy a full-suite or repair gate.
pub mod challenge;
mod diagnostics;
mod images;
pub mod impact;
mod inventory;
mod manifest;
mod memory;
mod originals;
mod package;
mod prior;
mod probe;
mod regression;
pub mod review;
mod timing;
use super::super::{execute, suite};
use super::{base, trace};
use crate::{
    inspect,
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::{PythonTests, Runtime, Status},
    fingerprint,
    review::{FileRun, SelectedRuns},
    strengthen::digest,
};
use anyhow::{Context, Result, ensure};
use diagnostics::{Observation, Profile};
use manifest::Manifest;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Clone, clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Snapshot ID from test-plan or trace-tests.
    #[arg(long)]
    snapshot_id: String,
    /// Local revision used to prepare the plan. Defaults to working files.
    #[arg(long)]
    head: Option<String>,
    /// Run one file per fresh guest. Repeat for up to 64 distinct Python test files.
    #[arg(long, required = true)]
    test: Vec<String>,
    #[arg(long, value_parser = ["unittest", "pytest"])]
    framework: String,
    /// Use the image's pytest-asyncio plugin in auto mode for selected pytest files.
    #[arg(long)]
    pytest_asyncio: bool,
    /// Optional relative Python import directory in the guest, such as src.
    #[arg(long)]
    python_root: Option<String>,
    /// Include a committed data file as PATH=SHA256. Requires --head.
    #[arg(long, requires = "head")]
    fixture: Vec<String>,
    /// Read a v1 JSON manifest of Python paths and fixture hashes from stdin.
    #[arg(long, requires = "head", conflicts_with = "fixture")]
    input_manifest: bool,
    /// Give one committed test file a disposable executable TMPDIR in Docker.
    #[arg(long, requires_all = ["head", "input_manifest", "diagnose"], conflicts_with = "replay_from")]
    generated_helpers: bool,
    /// Compare one committed file twice per TMPDIR mount mode. Allows disposable executables in Docker.
    #[arg(long, requires_all = ["head", "input_manifest", "diagnose"],
        conflicts_with_all = ["generated_helpers", "compare_image", "compare_memory", "probe_fixture",
                              "prior_input", "replay_from", "regression_against"])]
    compare_generated_helpers: bool,
    /// Repeat one unittest file at its normal deadline and profile twice at 120 seconds.
    #[arg(long, requires_all = ["head", "input_manifest", "diagnose"],
        conflicts_with_all = ["compare_generated_helpers", "compare_image", "compare_memory",
            "probe_fixture", "prior_input", "replay_from", "regression_against", "pytest_range"])]
    profile_unittest: bool,
    /// Compare the manifest against an additional pinned data file (PATH=SHA256). Repeat up to 32 times.
    #[arg(long, requires_all = ["input_manifest","head","diagnose"], conflicts_with = "replay_from")]
    probe_fixture: Vec<String>,
    /// Compare one existing shell or fixture pin with a reviewed version from another commit.
    #[arg(long, value_name="PATH=SHA256", requires_all=["input_from","input_manifest","failure_lines"], conflicts_with_all=["replay_from","probe_fixture"])]
    prior_input: Option<String>,
    /// Full commit ID supplying exactly one prior input. Python and all other inputs stay at head.
    #[arg(long, requires = "prior_input")]
    input_from: Option<String>,
    /// Report repeated failure categories with local guidance, without raw test output.
    #[arg(long)]
    diagnose: bool,
    /// Match missing-file errors against committed files omitted from the guest.
    #[arg(long, requires_all = ["head", "diagnose"])]
    diagnose_inputs: bool,
    /// Include repeated failure locations in the selected committed test file.
    #[arg(long, requires_all = ["head", "diagnose"])]
    failure_lines: bool,
    /// Compare changed test inputs with those in this approved revision.
    #[arg(long, requires_all = ["head", "diagnose", "replay_snapshot_id"])]
    replay_from: Option<String>,
    /// Reproduce the baseline and count case transitions against the original assertions.
    #[arg(long, requires = "replay_from")]
    compare_cases: bool,
    /// Source snapshot of the approved revision from test-plan.
    #[arg(long, requires = "replay_from")]
    replay_snapshot_id: Option<String>,
    /// Run newly added Python tests on both implementations. Supply a full baseline commit ID.
    #[arg(long, requires_all = ["head", "failure_lines", "regression_snapshot_id"],
        conflicts_with_all = ["replay_from", "probe_fixture", "prior_input", "compare_image", "compare_memory", "generated_helpers", "diagnose_inputs"])]
    regression_against: Option<String>,
    /// Source snapshot ID from test-plan at the regression baseline.
    #[arg(long, requires = "regression_against")]
    regression_snapshot_id: Option<String>,
    /// Minimum number of collected tests in each file.
    #[arg(long, default_value_t=1, value_parser=clap::value_parser!(u32).range(1..=1_000_000))]
    min_tests: u32,
    #[arg(long)]
    sandbox_image: String,
    /// Compare the same committed tests in a second pinned local Docker image.
    #[arg(long, requires_all = ["head", "diagnose"], conflicts_with_all = ["generated_helpers", "probe_fixture", "prior_input", "replay_from"])]
    compare_image: Option<String>,
    /// Compare one manifest-selected file at 512 MiB and the selected limit, 120 seconds per guest.
    #[arg(long, value_name="MIB", value_parser=memory::limit, requires_all = ["head", "diagnose", "input_manifest"], conflicts_with_all = ["compare_image", "extended_image_check", "generated_helpers", "probe_fixture", "prior_input", "replay_from"])]
    compare_memory: Option<u32>,
    #[arg(skip)]
    memory_limit: Option<u32>,
    /// Allow 120 seconds per guest on both images for one manifest-selected test file.
    #[arg(long, requires_all = ["compare_image","input_manifest"])]
    extended_image_check: bool,
    /// Limit a memory or extended image comparison to one-based pytest locations in FIRST-LAST.
    #[arg(long, value_name="FIRST-LAST", value_parser=images::range, requires_all = ["pytest_suite_id", "input_manifest", "head", "diagnose"])]
    pytest_range: Option<(u32, u32)>,
    /// Original full-file pytest suite ID. Checked before narrowing each collection.
    #[arg(long, requires = "pytest_range")]
    pytest_suite_id: Option<String>,
    #[arg(long, alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    #[arg(long, value_enum, default_value_t=Backend::Docker)]
    sandbox_backend: Backend,
}

// Never read data files from the checkout or allow Git pathspec expansion.
fn fixtures(
    root: &Path,
    head: Option<&str>,
    requested: &[String],
    manifest: Option<&Manifest>,
) -> Result<super::Files> {
    ensure!(requested.len() <= 32, "too many test fixtures");
    let mut pins = BTreeMap::new();
    for pair in requested {
        let (path, hash) = pair
            .rsplit_once('=')
            .context("expected fixture PATH=SHA256")?;
        ensure!(pins.insert(path, hash).is_none(), "repeated fixture pin");
    }
    if let Some(m) = manifest {
        pins.extend(m.fixtures.iter().map(|(p, h)| (p.as_str(), h.as_str())));
    }
    for (&path, &hash) in &pins {
        ensure!(
            manifest::data_path(path, manifest.is_some())
                && hash.len() == 64
                && hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid or repeated fixture pin"
        );
    }
    if let Some(m) = manifest {
        pins.extend(
            m.package_files
                .iter()
                .map(|(p, h)| (p.as_str(), h.as_str())),
        );
        pins.extend(m.image_tools.iter().map(|(p, h)| (p.as_str(), h.as_str())));
        for (path, hash) in &m.shell_sources {
            ensure!(
                manifest::shell_source(path)
                    && hash.len() == 64
                    && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid shell source pin"
            );
            pins.insert(path, hash);
        }
    }
    if pins.is_empty() {
        return Ok(super::Files::new());
    }
    let tree = base::listing(
        root,
        &["ls-tree", "-rz", head.context("fixtures require a commit")?],
    )?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid tree")?;
        if pins.contains_key(path) {
            let (mode, oid) = header
                .split_once(" blob ")
                .context("expected fixture blob")?;
            ensure!(
                valid_mode(manifest, path, mode),
                "expected regular file with approved mode"
            );
            blobs.push((path, oid));
        }
    }
    let files = base::read_blobs(root, blobs, fixture_limit(manifest))?;
    ensure!(
        files.len() == pins.len()
            && files
                .iter()
                .all(|(p, text)| !text.contains('\0') && digest(text) == pins[p.as_str()]),
        "fixture missing or digest mismatch"
    );
    for (name, text) in &files {
        check_input(manifest, name, text)?;
    }
    Ok(files)
}

fn fixture_limit(manifest: Option<&Manifest>) -> usize {
    if manifest.is_some() {
        2 * 1024 * 1024
    } else {
        256 * 1024
    }
}

// Git permissions do not pass through to the guest. Directly invoked
// tools require a separately provisioned immutable image copy.
fn valid_mode(manifest: Option<&Manifest>, path: &str, mode: &str) -> bool {
    if path == "skills" && manifest.is_some_and(|m| m.package_files.contains_key(path)) {
        mode == "120000"
    } else if manifest.is_some_and(|m| m.image_tools.contains_key(path)) {
        mode == "100755"
    } else {
        mode == "100644"
            || (mode == "100755" && manifest.is_some_and(|m| m.shell_sources.contains_key(path)))
    }
}

fn check_input(manifest: Option<&Manifest>, name: &str, text: &str) -> Result<()> {
    if let Some(m) = manifest {
        if m.package_files.contains_key(name) {
            package::check(m, name, text)?;
        }
        if manifest::version_file(name) {
            ensure!(manifest::version_data(text), "invalid version data");
        }
        if m.shell_sources.contains_key(name) && manifest::packaged_hook(name) {
            ensure!(
                manifest::shell_header(text),
                "expected a packaged shell hook"
            );
        }
        if m.image_tools.contains_key(name) {
            ensure!(
                text.len() <= 65536 && manifest::shell_header(text),
                "invalid image tool script"
            );
        }
    }
    Ok(())
}

fn observed(
    bytes: &[u8],
    selection: &str,
    framework: PythonTests,
    diagnose: bool,
    inventory_size: Option<usize>,
    line_count: Option<usize>,
    probe: bool,
) -> Option<Observation> {
    let mut json = alchemi_adapters::openapi::unique_json(std::str::from_utf8(bytes).ok()?).ok()?;
    if json.as_object_mut()?.remove("selection")? != selection {
        return None;
    }
    let profile = if diagnose {
        let raw = json.as_object_mut()?.remove("profile")?;
        if !raw.is_object() {
            return None;
        }
        Some(serde_json::from_value::<Profile>(raw).ok()?)
    } else {
        None
    };
    let trial = suite::trial(&serde_json::to_vec(&json).ok()?, framework.label(), None)?;
    if profile
        .as_ref()
        .is_some_and(|p| !p.valid(trial.failed, inventory_size, line_count))
    {
        return None;
    }
    match (probe, profile.as_ref().and_then(|p| p.cases.as_ref())) {
        (false, None) => {}
        (true, Some(cases)) if cases.valid(&trial) => {}
        _ => return None,
    }
    Some(Observation { trial, profile })
}

fn verdict(first: Option<&Observation>, second: Option<&Observation>, min: u32) -> Status {
    let Some(a) = first else {
        return Status::Unverified;
    };
    if first != second || a.trial.collected < min || a.trial.skipped != 0 {
        Status::Unverified
    } else if a.trial.failed > 0 {
        Status::Failed
    } else {
        Status::Passed
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    ensure!(
        !args.profile_unittest || (args.framework == "unittest" && args.test.len() == 1),
        "profiling requires one unittest file"
    );
    ensure!(
        !args.pytest_asyncio || args.framework == "pytest",
        "--pytest-asyncio requires --framework pytest"
    );
    if let Some(id) = &args.pytest_suite_id {
        ensure!(
            args.compare_memory.is_some()
                || (args.extended_image_check && args.compare_image.is_some()),
            "--pytest-range requires --compare-memory or --compare-image with --extended-image-check"
        );
        ensure!(
            args.framework == "pytest",
            "--pytest-range requires --framework pytest"
        );
        ensure!(
            id.len() == 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "expected lowercase SHA-256 suite ID"
        );
    }
    let root = args.path.canonicalize()?;
    ensure!(root.is_dir(), "expected a project directory");
    let resolve = || {
        args.head
            .as_deref()
            .map(|rev| base::resolve(&root, rev))
            .transpose()
    };
    let head_commit = resolve()?;
    if args.generated_helpers || args.compare_generated_helpers {
        ensure!(
            matches!(args.sandbox_backend, Backend::Docker),
            "generated helpers require Docker"
        );
        ensure!(
            args.test.len() == 1,
            "generated helpers require one test file"
        );
        ensure!(
            head_commit.is_some() && args.head == head_commit,
            "generated helpers require a full commit ID"
        );
    }
    let input = trace::snapshot(&root, head_commit.as_deref())?;
    ensure!(
        args.snapshot_id == inspect::identity(&input),
        "snapshot changed, plan tests again"
    );
    let manifest = args
        .input_manifest
        .then(|| Manifest::read(io::stdin().lock()))
        .transpose()?;
    if manifest
        .as_ref()
        .is_some_and(|m| !m.package_files.is_empty())
    {
        ensure!(
            matches!(args.sandbox_backend, Backend::Docker)
                && args.diagnose
                && head_commit.is_some()
                && args.head == head_commit
                && args.replay_from.is_none(),
            "package files require Docker, --diagnose and a full commit ID without replay"
        );
    }
    if let Some(base) = &args.regression_against {
        return regression::compare(&args, &root, &input, manifest.as_ref(), base);
    }
    if args.compare_image.is_some()
        || args.compare_memory.is_some()
        || args.compare_generated_helpers
        || args.profile_unittest
    {
        return images::compare(&args, &root, &input, manifest.as_ref());
    }
    if let Some(pin) = &args.prior_input {
        return prior::compare(
            &args,
            &root,
            &input,
            manifest.as_ref().context("missing manifest")?,
            pin,
        );
    }
    let original = args
        .replay_from
        .as_deref()
        .map(|rev| {
            originals::load(
                &root,
                rev,
                args.replay_snapshot_id.as_deref().unwrap_or_default(),
            )
        })
        .transpose()?;
    // Validate the entire expanded manifest before running either selection.
    let expanded = if args.probe_fixture.is_empty() {
        None
    } else {
        let baseline = manifest.as_ref().context("missing probe manifest")?;
        let extra = probe::expand(baseline, &args.probe_fixture)?;
        Some(evaluate(
            &args,
            Some(&extra),
            &root,
            head_commit.clone(),
            &input,
            false,
        )?)
    };
    let mut baseline = evaluate(
        &args,
        manifest.as_ref(),
        &root,
        head_commit.clone(),
        &input,
        false,
    )?;
    if let Some((commit, before)) = original {
        originals::compare(
            &args,
            manifest.as_ref(),
            &root,
            &before,
            &input,
            commit,
            &mut baseline,
        )?;
    }
    let report = match expanded {
        Some(extra) => probe::compare(baseline, extra),
        None => baseline.report,
    };
    ensure!(
        head_commit == resolve()?
            && (head_commit.is_some() || input == trace::snapshot(&root, None)?),
        "inputs changed during execution, plan tests again"
    );
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &report)?;
    writeln!(out)?;
    Ok(ExitCode::from(match report.status {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified => 2,
    }))
}

fn python<'a>(
    input: &'a super::Files,
    manifest: Option<&Manifest>,
) -> Result<BTreeMap<&'a str, &'a str>> {
    let files = execute::select_runtime(Runtime::Python, input, manifest.is_none())?;
    match manifest {
        Some(m) => m.select(&files),
        None => Ok(files),
    }
}

fn select_tests<'a>(
    files: &BTreeMap<&str, &str>,
    tests: &[&'a str],
    python_root: Option<&str>,
) -> Result<BTreeSet<&'a str>> {
    let selected: BTreeSet<_> = tests.iter().copied().collect();
    ensure!(
        (1..=64).contains(&selected.len())
            && selected.len() == tests.len()
            && selected
                .iter()
                .all(|test| sources::valid_relative_path(test)
                    && files.contains_key(test)
                    && alchemi_graph::trace::candidate(test)),
        "expected 1 to 64 distinct visible Python test files"
    );
    if let Some(dir) = python_root {
        let prefix = format!("{dir}/");
        ensure!(
            sources::valid_relative_path(dir) && files.keys().any(|name| name.starts_with(&prefix)),
            "expected a relative directory containing Python sources"
        );
    }
    Ok(selected)
}

fn evaluate(
    args: &Args,
    manifest: Option<&Manifest>,
    root: &Path,
    head_commit: Option<String>,
    input: &super::Files,
    original: bool,
) -> Result<probe::Evaluation> {
    let data_files = fixtures(root, head_commit.as_deref(), &args.fixture, manifest)?;
    evaluate_staged(
        args,
        manifest,
        root,
        head_commit,
        input,
        original,
        &data_files,
    )
}

// Python accepts LF, CRLF and bare CR as physical line endings.
fn physical_lines(text: &str) -> usize {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .count()
}

// The static input review and the runner must derive the same selection.
// Keep runner construction and any guest access out of preparation.
struct Prepared<'a> {
    files: BTreeMap<&'a str, &'a str>,
    selected: BTreeSet<&'a str>,
    framework: PythonTests,
    package_files: Option<&'a BTreeMap<String, String>>,
    shell_sources: Option<&'a BTreeMap<String, String>>,
    image_tools: Option<&'a BTreeMap<String, String>>,
    inventory: Option<inventory::Inventory>,
    pins: BTreeMap<String, String>,
    binding: String,
    snapshot_id: String,
}

impl Prepared<'_> {
    fn selection_id(&self, args: &Args, identity: &str) -> String {
        fingerprint(
            [
                "selected-python/v1",
                &self.snapshot_id,
                &self.binding,
                identity,
                self.framework.label(),
                args.python_root.as_deref().unwrap_or_default(),
                &args.min_tests.to_string(),
            ]
            .into_iter()
            .chain(self.selected.iter().copied()),
        )
    }
}

fn prepare<'a>(
    args: &'a Args,
    manifest: Option<&'a Manifest>,
    root: &Path,
    head_commit: Option<&str>,
    input: &'a super::Files,
    original: bool,
    data_files: &'a super::Files,
) -> Result<Prepared<'a>> {
    let mut files = python(input, manifest)?;
    let tests: Vec<_> = args.test.iter().map(String::as_str).collect();
    let selected = select_tests(&files, &tests, args.python_root.as_deref())?;
    let framework = match args.framework.as_str() {
        "unittest" => PythonTests::Unittest,
        "pytest" => PythonTests::Pytest,
        _ => anyhow::bail!("unsupported framework"),
    };
    let image_tools = manifest
        .map(|m| &m.image_tools)
        .filter(|pins| !pins.is_empty());
    if image_tools.is_some() {
        ensure!(
            selected.len() <= 4,
            "image tools support at most four test files"
        );
        ensure!(
            matches!(args.sandbox_backend, Backend::Docker),
            "image tools require Docker"
        );
    }
    let mut pins = BTreeMap::new();
    let mut binding = String::new();
    for (name, body) in data_files {
        let hash = digest(body);
        binding.push_str(&format!("\0{name}\0{hash}"));
        if manifest.is_none_or(|m| m.fixtures.contains_key(name)) {
            pins.insert(name.clone(), hash);
        }
        files.insert(name.as_str(), body.as_str());
    }
    // Older guests cannot return the digest for a scoped selection. Bind
    // both the operator's paths and the Python files actually staged.
    if let Some(m) = manifest {
        binding.push_str("\0input-manifest/v1\0");
        binding.push_str(&m.python_paths.join("\0"));
        binding.push('\0');
        for name in files.keys().filter(|name| name.ends_with(".py")) {
            binding.push('\0');
            binding.push_str(name);
        }
    }
    let package_files = manifest
        .map(|m| &m.package_files)
        .filter(|pins| !pins.is_empty());
    if let Some(paths) = package_files {
        binding.push_str("\0package-files/v1");
        for name in paths.keys() {
            binding.push('\0');
            binding.push_str(name);
        }
    }
    let shell_sources = manifest
        .map(|m| &m.shell_sources)
        .filter(|pins| !pins.is_empty());
    if shell_sources.is_some() {
        binding.push_str("\0shell-sources/v1");
    }
    if let Some(tools) = image_tools {
        binding.push_str("\0image-tools/v1");
        for name in tools.keys() {
            binding.push('\0');
            binding.push_str(name);
        }
    }
    if args.generated_helpers {
        binding.push_str("\0generated-helpers/v1");
    }
    if args.pytest_asyncio {
        binding.push_str("\0pytest-asyncio/auto/function/v1");
    }
    if args.diagnose {
        binding.push_str("\0failure-kinds/v1");
    }
    execute::bounded_inputs(&files)?;
    let inventory = if args.diagnose_inputs {
        let head = head_commit.context("missing input checks require a commit")?;
        let index = inventory::Inventory::read(root, head, &files)?;
        binding.push_str("\0missing-inputs/v1\0");
        binding.push_str(head);
        binding.push('\0');
        binding.push_str(&digest(&index.hashes.join("\0")));
        Some(index)
    } else {
        None
    };
    if args.failure_lines {
        binding.push_str("\0failure-lines/v1");
    }
    let probing = !args.probe_fixture.is_empty();
    if probing {
        binding.push_str("\0fixture-probe/v1");
    }
    if original {
        binding.push_str("\0original-python/v1\0");
        binding.push_str(&originals::binding(&files));
    }
    if args.profile_unittest {
        binding.push_str("\0unittest-timing/120/v1");
    } else if let Some(limit) = args.memory_limit {
        binding.push_str(&format!("\0memory-comparison/{limit}/120/v1"));
    } else if args.compare_generated_helpers {
        binding.push_str("\0helper-comparison/60/v1");
    } else if args.extended_image_check {
        binding.push_str("\0image-comparison/120/v1");
    }
    if let Some(scope) = args.pytest_scope() {
        ensure!(
            selected.len() == 1
                && selected
                    .iter()
                    .all(|name| scope.last_line as usize <= physical_lines(files[name])),
            "pytest range outside committed test file"
        );
        binding.push('\0');
        binding.push_str(&scope.binding());
    }
    let snapshot_id = inspect::identity(input);
    Ok(Prepared {
        files,
        selected,
        framework,
        package_files,
        shell_sources,
        image_tools,
        inventory,
        pins,
        binding,
        snapshot_id,
    })
}

// The input comparison supplies two independently validated sets of Git
// blobs. Both groups must use the same head for Python and inventory.
fn evaluate_staged(
    args: &Args,
    manifest: Option<&Manifest>,
    root: &Path,
    head_commit: Option<String>,
    input: &super::Files,
    original: bool,
    data_files: &super::Files,
) -> Result<probe::Evaluation> {
    let prepared = prepare(
        args,
        manifest,
        root,
        head_commit.as_deref(),
        input,
        original,
        data_files,
    )?;
    let runner = Runner::new(
        args.sandbox_image.clone(),
        args.docker_socket.clone(),
        args.sandbox_backend,
    )?;
    let selection_id = prepared.selection_id(args, &runner.identity);
    let Prepared {
        files,
        selected,
        framework,
        package_files,
        shell_sources,
        image_tools,
        inventory,
        pins,
        mut binding,
        snapshot_id,
    } = prepared;
    let probing = !args.probe_fixture.is_empty();
    let import_root = args.python_root.as_deref().unwrap_or_default();
    // Keep the control selection ID comparable to the ordinary approval.
    // Bind private case observations in the guest and the combined replay ID.
    if args.compare_cases {
        binding.push_str("\0replay-cases/v1");
    }
    let mut tests = Vec::new();
    let mut cases = Vec::new();
    let mut events = [memory::Event::Unavailable; 2];
    let mut samples = [None, None];
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Request<'a> {
        files: &'a std::collections::BTreeMap<&'a str, &'a str>,
        framework: PythonTests,
        target: &'a str,
        python_root: &'a str,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        generated_helpers: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        pytest_asyncio: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pytest_range: Option<images::Scope<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        python_paths: Option<&'a [String]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        package_files: Option<&'a BTreeMap<String, String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        shell_sources: Option<&'a BTreeMap<String, String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        image_tools: Option<&'a BTreeMap<String, String>>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        diagnose: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_hashes: Option<&'a [String]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_commit: Option<&'a str>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        failure_lines: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        original: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        probe: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        compare_cases: bool,
        replay: bool,
    }
    for target in selected {
        let data = serde_json::to_string(&Request {
            files: &files,
            framework,
            target,
            python_root: import_root,
            generated_helpers: args.generated_helpers,
            pytest_asyncio: args.pytest_asyncio,
            pytest_range: args.pytest_scope(),
            python_paths: manifest.map(|m| m.python_paths.as_slice()),
            package_files,
            shell_sources,
            image_tools,
            diagnose: args.diagnose,
            input_hashes: inventory.as_ref().map(|i| i.hashes.as_slice()),
            input_commit: head_commit.as_deref().filter(|_| args.diagnose_inputs),
            failure_lines: args.failure_lines,
            original,
            probe: probing,
            compare_cases: args.compare_cases,
            replay: true,
        })?;
        let selection = digest(&format!(
            "{}\0{import_root}\0{target}{binding}",
            framework.label()
        ));
        let line_count = args.failure_lines.then(|| physical_lines(files[target]));
        let attempt = |event: &mut memory::Event, sample: &mut Option<timing::Sample>| {
            let framed;
            let bytes = if args.profile_unittest {
                let start = std::time::Instant::now();
                let reply = runner
                    .python_timing_suite(&data, args.generated_helpers)
                    .ok()?;
                let (payload, measured) =
                    timing::decode(&reply, physical_lines(files[target]), start.elapsed())?;
                *sample = Some(measured);
                framed = payload;
                &framed[..]
            } else if let Some(limit) = args.memory_limit {
                framed = runner.python_memory_suite(&data, limit).ok()?;
                memory::decode(&framed, limit, event)?
            } else {
                framed = if args.extended_image_check {
                    runner.python_image_suite(&data)
                } else if args.compare_generated_helpers {
                    runner.python_helper_comparison(&data, args.generated_helpers)
                } else if args.generated_helpers {
                    runner.python_helper_suite(&data)
                } else if image_tools.is_some() {
                    runner.python_tool_suite(&data)
                } else {
                    runner.python_suite(&data)
                }
                .ok()?;
                &framed
            };
            let result = observed(
                bytes,
                &selection,
                framework,
                args.diagnose,
                inventory.as_ref().map(|i| i.hashes.len()),
                line_count,
                probing || args.compare_cases,
            )?;
            if sample
                .as_ref()
                .is_some_and(|s| s.len() != result.trial.collected as usize)
            {
                return None;
            }
            Some(result)
        };
        let mut first = attempt(&mut events[0], &mut samples[0]);
        let second = attempt(&mut events[1], &mut samples[1]);
        let diagnostics = args.diagnose.then(|| {
            diagnostics::explain(
                first.as_ref(),
                second.as_ref(),
                args.min_tests,
                inventory.as_ref(),
            )
        });
        let status = verdict(first.as_ref(), second.as_ref(), args.min_tests);
        if probing || args.compare_cases {
            let repeated = first == second;
            cases.push(if repeated {
                first
                    .as_mut()
                    .and_then(|a| a.profile.as_mut()?.cases.take())
            } else {
                None
            });
        }
        tests.push(FileRun {
            test: target.to_owned(),
            status,
            first: first.map(|o| o.trial),
            second: second.map(|o| o.trial),
            diagnostics,
        });
    }
    let status = if tests.iter().any(|t| t.status == Status::Unverified) {
        Status::Unverified
    } else {
        Status::combine(tests.iter().map(|t| t.status))
    };
    Ok(probe::Evaluation {
        events,
        samples,
        cases,
        report: SelectedRuns {
            fixture_probe: None,
            test_replay: None,
            version: 1,
            snapshot_id,
            selection_id,
            fixtures: pins,
            package_files: package_files.cloned().unwrap_or_default(),
            shell_sources: shell_sources.cloned().unwrap_or_default(),
            image_tools: image_tools.cloned().unwrap_or_default(),
            python_paths: manifest.map(|m| m.python_paths.clone()),
            backend: match args.sandbox_backend {
                Backend::Docker => "docker",
                Backend::Rootless => "rootless",
                Backend::Microvm => "microvm",
                Backend::MacosVm => "macos-vm",
                Backend::EnclosingVm => "enclosing-vm",
            },
            head_commit,
            framework,
            generated_helpers: args.generated_helpers,
            pytest_asyncio: args.pytest_asyncio,
            diagnose: args.diagnose,
            diagnose_inputs: args.diagnose_inputs,
            failure_lines: args.failure_lines,
            python_root: args.python_root.clone(),
            min_tests: args.min_tests,
            image: runner.image,
            tests,
            status,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn diagnostic_evidence_rejects_bad_counts_and_changing_assignments() {
        let selection = digest("diagnostic");
        let read = |reply: &serde_json::Value| {
            observed(
                &serde_json::to_vec(reply).unwrap(),
                &selection,
                PythonTests::Pytest,
                true,
                None,
                None,
                false,
            )
        };
        let mut reply = json!({"id":digest("cases"),"collected":3,"skipped":0,"failed":2,"failureId":digest("failures"),"selection":selection});
        assert!(read(&reply).is_none());
        let profile = json!({"id":digest("assignment"),"counts":{"assertion":1,"missingFile":1}});
        reply["profile"] = profile.clone();
        let a = read(&reply).unwrap();
        assert_eq!(verdict(Some(&a), Some(&a), 1), Status::Failed);
        reply["profile"]["id"] = json!(digest("different assignment"));
        let b = read(&reply).unwrap();
        assert_eq!(verdict(Some(&a), Some(&b), 1), Status::Unverified);
        let changed = diagnostics::explain(Some(&a), Some(&b), 1, None);
        assert_eq!(changed.state, "changed");
        assert!(changed.failures.is_empty());
        for counts in [
            json!({"assertion":1}),
            json!({"other":3}),
            json!({"import":0,"other":2}),
            json!({"missingFile":u32::MAX,"other":3}),
            json!({"PRIVATE_exception":2}),
        ] {
            reply["profile"]["counts"] = counts;
            assert!(read(&reply).is_none());
        }
        reply["profile"] = profile;
        reply["profile"]["message"] = json!("PRIVATE_prose");
        assert!(read(&reply).is_none());
        reply["profile"].as_object_mut().unwrap().remove("message");
        reply["profile"]["id"] = json!("invalid");
        assert!(read(&reply).is_none());
    }

    #[test]
    fn input_matches_require_known_unique_slots_and_consistent_counts() {
        let selection = digest("inputs");
        let read = |reply: &serde_json::Value, size: Option<usize>| {
            observed(
                &serde_json::to_vec(reply).unwrap(),
                &selection,
                PythonTests::Unittest,
                true,
                size,
                None,
                false,
            )
        };
        let mut reply = json!({"id":digest("cases"),"failed":3,"skipped":0,"collected":4,
            "failureId":digest("failed"),"selection":selection,
            "profile":{"id":digest("mapping"),"counts":{"missingFile":2,"other":1}}});
        assert!(read(&reply, Some(3)).is_none());
        for bad in [
            json!([[0, 0]]),
            json!([[3, 1]]),
            json!([[2, 1], [1, 1]]),
            json!([[0, 1], [0, 1]]),
            json!([[0, 1], [1, 2]]),
            json!([["guest_path", 1]]),
        ] {
            reply["profile"]["matches"] = bad;
            assert!(read(&reply, Some(3)).is_none());
        }
        reply["profile"]["matches"] = json!([[1, 2]]);
        assert!(read(&reply, None).is_none());
        let a = read(&reply, Some(3)).unwrap();
        reply["profile"]["matches"] = json!([[0, 1], [1, 1]]);
        let b = read(&reply, Some(3)).unwrap();
        assert_eq!(verdict(Some(&a), Some(&b), 1), Status::Unverified);
        let changed = diagnostics::explain(Some(&a), Some(&b), 1, None);
        assert!(changed.missing_inputs.is_none());
        reply["profile"]["matches"] = json!((0..17).map(|i| [i, 1]).collect::<Vec<_>>());
        reply["collected"] = json!(20);
        reply["failed"] = json!(18);
        reply["profile"]["counts"]["missingFile"] = json!(17);
        assert!(read(&reply, Some(20)).is_none());
    }

    #[test]
    fn failure_lines_require_stable_bounded_rows() {
        let selection = digest("lines");
        let row = json!({"line":3,"kind":"assertion","count":1});
        let read = |lines: serde_json::Value, limit: Option<usize>| {
            let r = json!({"id":digest("cases"),"failed":2,"collected":3,"skipped":0,
                "failureId":digest("failed"),"selection":selection,
                "profile":{"id":digest("assigned"),"counts":{"assertion":2},"lines":lines}});
            observed(
                &serde_json::to_vec(&r).unwrap(),
                &selection,
                PythonTests::Pytest,
                true,
                None,
                limit,
                false,
            )
        };
        let entry = |line: u32, n: u32| json!({"line":line,"kind":"assertion","count":n});
        for bad in [
            json!(null),
            json!([entry(0, 1)]),
            json!([entry(4, 1)]),
            json!([entry(3, 0)]),
            json!([entry(1, 2), row]),
            json!([row, row]),
            json!([row, entry(1, 1)]),
            json!([{"kind":"timeout","line":2,"count":1}]),
            json!([{"kind":"assertion","line":1,"count":1,"path":"PRIVATE_path"}]),
        ] {
            assert!(read(bad, Some(3)).is_none());
        }
        assert!(read(json!([row]), None).is_none());
        let a = read(json!([row]), Some(3)).unwrap();
        let b = read(json!([entry(2, 1)]), Some(3)).unwrap();
        assert_eq!(verdict(Some(&a), Some(&b), 1), Status::Unverified);
        assert!(
            diagnostics::explain(Some(&a), Some(&b), 1, None)
                .lines
                .is_none()
        );
    }

    #[test]
    fn missing_or_inconsistent_evidence_never_passes() {
        let framework = PythonTests::Unittest;
        let id = "c".repeat(64);
        let selection = digest("selection");
        let reply = json!({"id":id,"collected":2,"failed":0,"skipped":0,"selection":selection});
        let read = |r: &serde_json::Value| {
            observed(
                &serde_json::to_vec(r).unwrap(),
                &selection,
                framework,
                false,
                None,
                None,
                false,
            )
        };
        let first = read(&reply).unwrap();
        assert_eq!(verdict(Some(&first), None, 1), Status::Unverified);
        assert_eq!(verdict(None, None, 1), Status::Unverified);
        assert_eq!(verdict(Some(&first), Some(&first), 1), Status::Passed);
        let mut changed = reply.clone();
        changed["id"] = json!("d".repeat(64));
        assert_eq!(
            verdict(Some(&first), read(&changed).as_ref(), 1),
            Status::Unverified
        );
        changed["selection"] = json!(digest("other"));
        assert!(read(&changed).is_none());
        changed.as_object_mut().unwrap().remove("selection");
        assert!(read(&changed).is_none());
        let mut failing = reply;
        failing["failed"] = json!(1);
        assert!(read(&failing).is_none());
        failing["failureId"] = json!("a".repeat(64));
        let one = read(&failing).unwrap();
        failing["failureId"] = json!("b".repeat(64));
        assert_eq!(
            verdict(Some(&one), read(&failing).as_ref(), 1),
            Status::Unverified
        );
        assert_eq!(verdict(Some(&one), Some(&one), 1), Status::Failed);
    }
}
