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

#[derive(Copy, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
enum Group {
    Dependencies,
    Config,
    Extras,
}

fn group(path: &str) -> Group {
    let name = path.rsplit('/').next().unwrap();
    if name == "package.json" || lockfile(name) {
        Group::Dependencies
    } else if name.starts_with("tsconfig") && name.ends_with(".json") {
        Group::Config
    } else {
        Group::Extras
    }
}

fn metadata(path: &str) -> bool {
    !matches!(group(path), Group::Extras)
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
        Selection::Enforce,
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

enum Selection {
    Enforce,
    Discover,
    // Only the read-only reviewer can inspect an incomplete selection.
    Review,
}
fn inputs(root: &Path, id: &str, mut required: BTreeSet<&str>, mode: Selection) -> Result<Files> {
    let tree = base::listing(root, &["ls-tree", "-rz", id])?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, name) = record.split_once('\t').context("invalid workspace tree")?;
        if !required.remove(name) {
            if !visible(name) || !metadata(name) {
                continue;
            }
            ensure!(
                !matches!(mode, Selection::Enforce),
                "unapproved workspace metadata"
            );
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
    ensure!(
        required.is_empty() || matches!(mode, Selection::Review),
        "missing workspace input"
    );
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
    let files = inputs(&root, &id, required, Selection::Discover)?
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

#[derive(clap::Args)]
pub struct ReviewArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full commit ID from the trusted scan.
    #[arg(long)]
    head: String,
    /// Absolute path of the approved external v1 plan.
    #[arg(long)]
    workspace: PathBuf,
    /// Approved SHA-256 of the original plan bytes, including whitespace.
    #[arg(long)]
    workspace_sha256: String,
    /// Include private relative paths for the operator. Never used by MCP.
    #[arg(long)]
    show_paths: bool,
}

#[derive(Default, Serialize)]
struct Counts {
    added: usize,
    missing: usize,
    changed: usize,
}

#[derive(Serialize)]
struct Difference<'a> {
    path: &'a str,
    group: Group,
    change: &'static str,
}

pub fn review(args: ReviewArgs) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(
        matches!(args.head.len(), 40 | 64)
            && args.head.bytes().all(|b| b.is_ascii_hexdigit())
            && base::resolve(&root, &args.head)? == args.head,
        "expected a full local commit ID"
    );
    ensure!(
        args.workspace.is_absolute() && !args.workspace.canonicalize()?.starts_with(&root),
        "use an absolute workspace plan outside the checkout"
    );
    let text = sources::read(&args.workspace)?;
    ensure!(
        digest(&text) == args.workspace_sha256,
        "workspace plan digest mismatch"
    );
    let plan: Plan =
        serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("invalid workspace plan"))?;
    alchemi_sandbox::validate_image(&plan.image)?;
    let image = plan.image.clone();
    let pins = approved(plan, &image)?;
    let files = inputs(
        &root,
        &args.head,
        pins.keys().map(String::as_str).collect(),
        Selection::Review,
    )?;
    let (mut dependencies, mut config, mut extras) =
        (Counts::default(), Counts::default(), Counts::default());
    let mut differences = vec![];
    for path in pins.keys().chain(files.keys()).collect::<BTreeSet<_>>() {
        let group = group(path);
        let counts = match group {
            Group::Dependencies => &mut dependencies,
            Group::Config => &mut config,
            Group::Extras => &mut extras,
        };
        let change = match (pins.get(path), files.get(path)) {
            (Some(expected), Some(body)) if digest(body) != *expected => {
                counts.changed += 1;
                "changed"
            }
            (Some(_), None) => {
                counts.missing += 1;
                "missing"
            }
            (None, Some(_)) => {
                counts.added += 1;
                "added"
            }
            _ => continue,
        };
        differences.push(Difference {
            path,
            group,
            change,
        });
    }
    let matches = differences.is_empty();
    let mut report = serde_json::json!({
        "version":1,"headCommit":args.head,"workspaceSha256":args.workspace_sha256,
        "approvedFiles":pins.len(),"matches":matches,"dependencies":dependencies,
        "config":config,"extras":extras,"behavior":"unverified","verifiedPatch":false
    });
    if args.show_paths {
        report["paths"] = serde_json::to_value(differences)?;
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(ExitCode::from(u8::from(!matches)))
}
