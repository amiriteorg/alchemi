//! Operator-approved additions to committed npm checks only.
use super::{Files, Project, base};
use crate::sources;
use alchemi_core::{audit::Runtime, fingerprint, strengthen::digest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u8,
    image: String,
    files: Vec<Pin>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    path: String,
    sha256: String,
}

fn visible(path: &str) -> bool {
    !path
        .split('/')
        .any(|p| p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "coverage"))
}

fn lockfile(name: &str) -> bool {
    matches!(
        name,
        "bun.lock" | "package-lock.json" | "npm-shrinkwrap.json" | "yarn.lock" | "pnpm-lock.yaml"
    )
}

fn metadata(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap();
    name == "package.json"
        || lockfile(name)
        || name.starts_with("tsconfig") && name.ends_with(".json")
}

fn allowed(path: &str) -> bool {
    sources::valid_relative_path(path)
        && visible(path)
        && (metadata(path)
            || matches!(
                path.rsplit_once('.').map(|(_, ext)| ext),
                Some("json" | "rs" | "sh" | "sql" | "css" | "html" | "svg")
            ))
}

fn approved(plan: Plan, image: &str) -> Result<BTreeMap<String, String>> {
    ensure!(
        plan.version == 1 && plan.image == image && plan.files.len() <= 1000,
        "expected a v1 workspace for this image with at most 1000 pins"
    );
    let mut pins = BTreeMap::new();
    for Pin { path, sha256 } in plan.files {
        ensure!(
            allowed(&path)
                && sha256.len() == 64
                && sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                && pins.insert(path, sha256).is_none(),
            "invalid or duplicate workspace pin"
        );
    }
    ensure!(
        pins.contains_key("package.json") && pins.keys().filter(|p| lockfile(p)).count() == 1,
        "pin the root package.json and one root lockfile"
    );
    Ok(pins)
}

// Only a complete, validated set of pins can produce this diagnostic.
#[derive(Debug)]
pub(super) struct Drift {
    pub changed: usize,
    pub total: usize,
}

impl std::fmt::Display for Drift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("workspace input changed")
    }
}

impl std::error::Error for Drift {}

pub(super) fn configure(project: &mut Project, id: &str, path: &Path) -> Result<String> {
    let runner = project
        .runner
        .as_mut()
        .context("missing workspace runner")?;
    ensure!(
        project.spec.runtime == Runtime::Node && runner.scope == "docker-npm",
        "workspace requires a Node contract and Docker"
    );
    ensure!(
        path.is_absolute() && !path.canonicalize()?.starts_with(&project.root),
        "use an absolute workspace plan outside the checkout"
    );
    let text = sources::read(path)?;
    let plan =
        serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("invalid workspace plan"))?;
    let pins = approved(plan, &runner.image)?;
    let files = inputs(
        &project.root,
        id,
        pins.keys().map(String::as_str).collect(),
        false,
    )?;
    let changed = files
        .iter()
        .filter(|(name, body)| digest(body) != pins[*name])
        .count();
    if changed > 0 {
        return Err(Drift {
            changed,
            total: pins.len(),
        }
        .into());
    }
    let manifest: serde_json::Value = serde_json::from_str(&files["package.json"])?;
    ensure!(
        ["build", "typecheck", "test"]
            .iter()
            .any(|name| manifest["scripts"].get(*name).is_some()),
        "workspace requires a root npm check"
    );
    let sha = digest(&text);
    runner.identity = fingerprint(["nightly-workspace/v1", &runner.identity, &sha]);
    runner.workspace = Some(files);
    Ok(sha)
}

fn inputs(root: &Path, id: &str, mut required: BTreeSet<&str>, discover: bool) -> Result<Files> {
    let tree = base::listing(root, &["ls-tree", "-rz", id])?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, name) = record.split_once('\t').context("invalid workspace tree")?;
        if !required.remove(name) {
            if !visible(name) || !metadata(name) {
                continue;
            }
            ensure!(discover, "unapproved workspace metadata");
        }
        let (mode, oid) = header
            .split_once(" blob ")
            .context("invalid workspace entry")?;
        ensure!(
            matches!(mode, "100644" | "100755"),
            "expected a regular workspace file"
        );
        ensure!(
            allowed(name) && blobs.len() < 1000,
            "invalid workspace path or count"
        );
        blobs.push((name, oid));
    }
    ensure!(required.is_empty(), "missing workspace input");
    base::read_blobs(root, blobs, 2 * 1024 * 1024)
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Committed revision from which to read the inputs.
    #[arg(long, default_value = "HEAD")]
    head: String,
    /// Full local Docker image ID prepared for these manifests.
    #[arg(long)]
    sandbox_image: String,
    /// Additional committed text file needed by the root scripts. Repeat per file.
    #[arg(long)]
    include: Vec<String>,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    let id = base::resolve(&root, &args.head)?;
    let image = args.sandbox_image;
    ensure!(
        image.strip_prefix("sha256:").is_some_and(|s| s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))),
        "expected a full image ID"
    );
    let required: BTreeSet<_> = args.include.iter().map(String::as_str).collect();
    ensure!(
        required.len() == args.include.len() && required.iter().all(|name| allowed(name)),
        "invalid or duplicate workspace path"
    );
    let files = inputs(&root, &id, required, true)?
        .into_iter()
        .map(|(path, body)| Pin {
            path,
            sha256: digest(&body),
        })
        .collect();
    let plan = Plan {
        version: 1,
        image: image.clone(),
        files,
    };
    let text = serde_json::to_string_pretty(&plan)?;
    approved(plan, &image)?;
    ensure!(text.len() < 2 * 1024 * 1024, "workspace plan exceeds 2 MiB");
    println!("{text}");
    Ok(ExitCode::SUCCESS)
}
