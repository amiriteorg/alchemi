//! Select committed command modules and project one operator case at a time.
use super::{Files, base};
use crate::{
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::Status,
    command_test::{CaseResult, Comparison, Generated, Manifest, Outcome, Report, verdict},
    fingerprint, source_sha256,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full commit ID for the entry point and default modules.
    #[arg(long)]
    head: String,
    /// Compare a second full commit against the original under the same examples.
    #[arg(long)]
    candidate: Option<String>,
    /// Absolute path to a trusted JSON contract outside the checkout.
    #[arg(long)]
    spec: PathBuf,
    /// Full local Node 24 (v1) or Python 3 (v2) image ID.
    #[arg(long)]
    sandbox_image: String,
    /// Compute the snapshot without starting any containers.
    #[arg(long, conflicts_with_all = ["docker_socket", "snapshot"])]
    plan: bool,
    /// Snapshot ID from the reviewed plan.
    #[arg(long, required_unless_present = "plan")]
    snapshot: Option<String>,
    /// Absolute path to a trusted local Docker socket.
    #[arg(long, required_unless_present = "plan")]
    docker_socket: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    version: u8,
    entry: String,
    #[serde(default)]
    modules: Vec<Module>,
    cases: Vec<Case>,
    generated: Option<Reference>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    directory: String,
    #[serde(default)]
    exclude: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Module {
    path: String,
    commit: Option<String>,
    target: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Case {
    id: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    stdin: String,
    #[serde(default)]
    files: Vec<Fixture>,
    exit_code: u8,
    stdout: String,
    #[serde(default)]
    stderr: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    path: String,
    text: String,
}

fn path_ok(path: &str) -> bool {
    sources::valid_relative_path(path)
        && path
            .split('/')
            .all(|part| !part.starts_with('.') && part != "node_modules" && part.len() <= 255)
        && path.len() < 1024
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-.".contains(&c))
}

fn script(path: &str, python: bool) -> bool {
    if python {
        return path_ok(path) && path.ends_with(".py");
    }
    path_ok(path)
        && matches!(
            path.rsplit_once('.'),
            Some((_, "js" | "ts" | "mjs" | "cjs"))
        )
}

fn reserve<'a>(paths: &mut BTreeSet<&'a str>, name: &'a str) -> Result<()> {
    ensure!(
        path_ok(name)
            && !paths.iter().any(|other| {
                let below =
                    |a: &str, b: &str| a.strip_prefix(b).is_some_and(|s| s.starts_with('/'));
                *other == name || below(other, name) || below(name, other)
            }),
        "invalid or overlapping command input"
    );
    paths.insert(name);
    Ok(())
}

// Resolve the entire directory once on the original commit. A candidate
// must preserve every reference blob, including the operator's exclusions.
fn reference(root: &Path, head: &str, scope: &Reference) -> Result<Manifest> {
    let dir = &scope.directory;
    let mut excluded: BTreeSet<_> = scope.exclude.iter().map(String::as_str).collect();
    ensure!(
        excluded.len() == scope.exclude.len()
            && excluded.len() <= 16
            && excluded.iter().all(|s| path_ok(s)),
        "invalid generator exclusions"
    );
    let tree = base::listing(root, &["ls-tree", "-rz", head, "--", dir])?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, name) = record
            .split_once('\t')
            .context("invalid generator reference")?;
        let relative = name
            .strip_prefix(dir)
            .and_then(|s| s.strip_prefix('/'))
            .context("expected a reference directory")?;
        let (mode, oid) = header
            .split_once(" blob ")
            .context("invalid generator reference type")?;
        ensure!(
            matches!(mode, "100644" | "100755") && path_ok(name),
            "expected regular generator references"
        );
        if !excluded.remove(relative) {
            ensure!(blobs.len() < 1024, "too many generated files");
            blobs.push((name, oid));
        }
    }
    ensure!(
        !blobs.is_empty() && excluded.is_empty(),
        "empty generator reference or missing exclusion"
    );
    let hashes = base::read_blobs_with(root, blobs, 2 * 1024 * 1024, |bytes, _| {
        Ok(source_sha256(&bytes))
    })?;
    Ok(hashes
        .into_iter()
        .map(|(name, hash)| (source_sha256(name.as_bytes()), hash))
        .collect())
}

fn committed(root: &Path, head: &str, spec: &Spec) -> Result<Files> {
    let python = spec.generated.is_some();
    ensure!(
        matches!((spec.version, python), (1, false) | (2, true))
            && script(&spec.entry, python)
            && spec.modules.len() <= 16,
        "expected a v1 Node command or v2 Python generator with at most 16 modules"
    );
    let mut files = Files::new();
    let mut paths = BTreeSet::new();
    if let Some(scope) = &spec.generated {
        reserve(&mut paths, &scope.directory)?;
    }
    let modules = spec.modules.iter().map(|m| {
        (
            m.commit.as_deref().unwrap_or(head),
            m.path.as_str(),
            m.target.as_deref().unwrap_or(&m.path),
        )
    });
    for (commit, path, target) in
        std::iter::once((head, spec.entry.as_str(), spec.entry.as_str())).chain(modules)
    {
        ensure!(
            script(path, python) && script(target, python),
            "invalid command module"
        );
        if let Some(scope) = &spec.generated {
            ensure!(
                !Path::new(path).starts_with(&scope.directory),
                "cannot stage generator references"
            );
        }
        reserve(&mut paths, target)?;
        ensure!(
            matches!(commit.len(), 40 | 64)
                && commit.bytes().all(|b| b.is_ascii_hexdigit())
                && base::resolve(root, commit)? == commit,
            "expected a full local commit ID"
        );
        let tree = base::listing(root, &["ls-tree", "-z", commit, "--", path])?;
        let (header, listed) = tree.split_once('\t').context("missing command module")?;
        let (mode, oid) = header
            .split_once(" blob ")
            .context("invalid command module")?;
        ensure!(
            listed.strip_suffix('\0') == Some(path) && matches!(mode, "100644" | "100755"),
            "expected a regular command module"
        );
        let mut blob = base::read_blobs(root, vec![(target, oid)], 256 * 1024)?;
        files.append(&mut blob);
    }

    // Validate every case before the first guest, including input conflicts.
    ensure!(
        (1..=16).contains(&spec.cases.len()),
        "expected 1 to 16 command cases"
    );
    let mut ids = BTreeSet::new();
    for case in &spec.cases {
        ensure!(
            (1..=64).contains(&case.id.len())
                && case
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                && ids.insert(&case.id),
            "invalid or duplicate command case ID"
        );
        ensure!(
            case.args.len() <= 32
                && case
                    .args
                    .iter()
                    .all(|s| s.len() <= 2048 && !s.contains('\0'))
                && case.stdin.len() <= 65536
                && case.stdout.len() + case.stderr.len() <= 65536
                && case.files.len() <= 64,
            "command case exceeds limits or contains invalid arguments"
        );
        let mut used = paths.clone();
        for f in &case.files {
            ensure!(
                matches!(
                    f.path.rsplit_once('.'),
                    Some((_, "txt" | "md" | "json" | "csv"))
                ) && f.path.rsplit('/').next() != Some("package.json"),
                "expected a data fixture"
            );
            reserve(&mut used, &f.path)?;
        }
    }
    Ok(files)
}

fn payload(files: &Files, entry: &str, case: &Case) -> String {
    let mut input = files.clone();
    for f in &case.files {
        input.insert(f.path.clone(), f.text.clone());
    }
    json!({"files":input, "entry":entry, "args":case.args, "stdin":case.stdin}).to_string()
}

fn plan(
    head: &str,
    image: &str,
    raw: &str,
    files: &Files,
    spec: &Spec,
    expected: Option<&Manifest>,
) -> Result<Report> {
    let snapshot_id = if let Some(manifest) = expected {
        fingerprint([
            "python-generator/v2",
            head,
            image,
            raw,
            &serde_json::to_string(files)?,
            &serde_json::to_string(manifest)?,
        ])
    } else {
        fingerprint([
            "node-command/v1",
            head,
            image,
            raw,
            &serde_json::to_string(files)?,
        ])
    };
    Ok(Report {
        version: spec.version,
        generated_files: expected.map(Manifest::len),
        head_commit: head.to_owned(),
        snapshot_id,
        image: image.to_owned(),
        inputs: files.keys().cloned().collect(),
        cases: spec
            .cases
            .iter()
            .map(|case| CaseResult::plan(case.id.clone()))
            .collect(),
        behavior: Status::Unverified,
    })
}

fn execute(
    report: &mut Report,
    files: &Files,
    spec: &Spec,
    runner: &Runner,
    expected: Option<&Manifest>,
) {
    for (result, case) in report.cases.iter_mut().zip(&spec.cases) {
        let input = payload(files, &spec.entry, case);
        let pair = std::array::from_fn(|_| {
            let bytes = runner.command(&input, expected.is_some()).ok()?;
            if expected.is_some() {
                serde_json::from_slice::<Generated>(&bytes).ok()?.checked()
            } else {
                serde_json::from_slice(&bytes).ok()
            }
        });
        *result = CaseResult::evaluate(
            case.id.clone(),
            pair,
            case.exit_code,
            &case.stdout,
            &case.stderr,
            expected,
        );
    }
    report.behavior = verdict(&report.cases);
}

fn runner(args: &Args, pin: &str) -> Result<Option<Runner>> {
    if args.plan {
        return Ok(None);
    }
    ensure!(
        args.snapshot.as_deref() == Some(pin),
        "unexpected command snapshot"
    );
    Ok(Some(Runner::new(
        args.sandbox_image.clone(),
        args.docker_socket
            .clone()
            .context("missing Docker socket")?,
        Backend::Docker,
    )?))
}

pub fn run(args: Args) -> Result<ExitCode> {
    alchemi_sandbox::validate_image(&args.sandbox_image)?;
    let root = args.path.canonicalize()?;
    ensure!(
        args.spec.is_absolute() && !args.spec.canonicalize()?.starts_with(&root),
        "use an absolute command contract outside the checkout"
    );
    let raw = sources::read(&args.spec)?;
    let spec: Spec = serde_json::from_str(&raw).map_err(|e| {
        anyhow::anyhow!(
            "invalid command contract at line {} column {}",
            e.line(),
            e.column()
        )
    })?;
    let files = committed(&root, &args.head, &spec)?;
    let manifest = spec
        .generated
        .as_ref()
        .map(|scope| reference(&root, &args.head, scope))
        .transpose()?;
    let expected = manifest.as_ref();
    let mut original = plan(
        &args.head,
        &args.sandbox_image,
        &raw,
        &files,
        &spec,
        expected,
    )?;
    if let Some(head) = &args.candidate {
        let after = committed(&root, head, &spec)?;
        // Compare source paths, never aliases in the staged guest or frozen modules.
        let allowed = std::iter::once(spec.entry.as_str())
            .chain(
                spec.modules
                    .iter()
                    .filter(|m| m.commit.is_none())
                    .map(|m| m.path.as_str()),
            )
            .collect();
        let changed = base::fix_scope(&root, &args.head, head, allowed)?;
        let mut candidate = plan(head, &args.sandbox_image, &raw, &after, &spec, expected)?;
        if let Some(runner) = runner(&args, &Comparison::pin(&original, &candidate))? {
            execute(&mut original, &files, &spec, &runner, expected);
            execute(&mut candidate, &after, &spec, &runner, expected);
        }
        let pair = Comparison::new(original, candidate, changed);
        serde_json::to_writer_pretty(io::stdout().lock(), &pair)?;
        println!();
        return Ok(ExitCode::from(match pair.outcome {
            Outcome::Plan | Outcome::Resolved => 0,
            Outcome::Regressed | Outcome::StillFailing => 1,
            Outcome::BaselinePassed | Outcome::Incomplete => 2,
        }));
    }
    if let Some(runner) = runner(&args, &original.snapshot_id)? {
        execute(&mut original, &files, &spec, &runner, expected);
    }
    serde_json::to_writer_pretty(io::stdout().lock(), &original)?;
    println!();
    Ok(ExitCode::from(match original.behavior {
        Status::Passed => 0,
        Status::Failed => 1,
        Status::Unverified if args.plan => 0,
        Status::Unverified => 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sends_only_inputs_for_one_case() {
        let case: Case = serde_json::from_value(json!({"id":"private", "args":["hello"],"stdin":"message","exitCode":42,"stdout":"answer","stderr":"diagnostic"})).unwrap();
        let data = payload(&Files::new(), "cli.ts", &case);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&data).unwrap(),
            json!({"files":{},"entry":"cli.ts","args":["hello"],"stdin":"message"})
        );
    }
}
