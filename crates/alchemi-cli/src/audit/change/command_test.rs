//! Select committed Node modules and project one operator case at a time.
use super::{Files, base};
use crate::{
    sandbox::{Backend, Runner},
    sources,
};
use alchemi_core::{
    audit::Status,
    command_test::{CaseResult, Report, verdict},
    fingerprint,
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
    /// Absolute path to a trusted JSON contract outside the checkout.
    #[arg(long)]
    spec: PathBuf,
    /// Full local Node 24 image ID.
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

fn script(path: &str) -> bool {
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

fn committed(root: &Path, head: &str, spec: &Spec) -> Result<Files> {
    ensure!(
        spec.version == 1 && script(&spec.entry) && spec.modules.len() <= 16,
        "expected a v1 command with at most 16 modules"
    );
    let mut files = Files::new();
    let mut paths = BTreeSet::new();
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
        ensure!(script(path) && script(target), "invalid command module");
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
    let snapshot_id = fingerprint([
        "node-command/v1",
        &args.head,
        &args.sandbox_image,
        &raw,
        &serde_json::to_string(&files)?,
    ]);
    let runner = if args.plan {
        None
    } else {
        ensure!(
            args.snapshot.as_ref() == Some(&snapshot_id),
            "unexpected command snapshot"
        );
        Some(Runner::new(
            args.sandbox_image.clone(),
            args.docker_socket.context("missing Docker socket")?,
            Backend::Docker,
        )?)
    };
    let mut cases = vec![];
    for case in spec.cases {
        let result = if let Some(runner) = &runner {
            let input = payload(&files, &spec.entry, &case);
            let pair = std::array::from_fn(|_| {
                runner
                    .node_command(&input)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            });
            CaseResult::evaluate(case.id, pair, case.exit_code, &case.stdout, &case.stderr)
        } else {
            CaseResult::plan(case.id)
        };
        cases.push(result);
    }
    let behavior = verdict(&cases);
    let report = Report {
        version: 1,
        head_commit: args.head,
        snapshot_id,
        image: args.sandbox_image,
        inputs: files.into_keys().collect(),
        cases,
        behavior,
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
