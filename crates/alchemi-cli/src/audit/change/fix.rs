//! Commit-pinned repair proof. Only explicit patch and publishing formats contain source.
use super::super::{edits, repair};
use super::{Files, Runtime, Selection, base, replay, spec};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Json,
    Patch,
    Publication,
    GitPack,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full lowercase Git commit ID, available locally.
    #[arg(long, requires = "spec")]
    head: String,
    /// Failed outcome key from a committed review, for example "PRICE case 1".
    #[arg(long)]
    finding: String,
    /// Verify this diff instead of generating candidates. Use - for stdin.
    #[arg(long)]
    patch: Option<PathBuf>,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=3))]
    max_attempts: u8,
    /// JSON omits source. Patch, publication and git-pack include verified source.
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
    #[command(flatten)]
    runtime: Runtime,
}

// Rebuild the entire tree in a disposable Git database. Neither the index nor
// objects in the reviewed checkout are writable through this command.
fn private_git(dir: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").context("missing PATH")?)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .context("missing Git input")?
        .write_all(input);
    let output = child.wait_with_output()?;
    written?;
    ensure!(
        output.status.success(),
        "cannot reconstruct publication tree"
    );
    Ok(output.stdout)
}

fn publication(root: &Path, head: &str, changes: &Files, pack_diff: Option<&str>) -> Result<Value> {
    ensure!(head.len() == 40, "publication requires SHA-1 Git objects");
    let temp = tempfile::tempdir()?;
    let git = |args: &[&str], input: &[u8]| -> Result<String> {
        Ok(String::from_utf8(private_git(temp.path(), args, input)?)?
            .trim()
            .to_owned())
    };
    git(
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            "--object-format=sha1",
        ],
        &[],
    )?;
    let listing = base::listing(root, &["ls-tree", "-rz", head])?;
    git(&["update-index", "-z", "--index-info"], listing.as_bytes())?;
    let write = || git(&["write-tree", "--missing-ok"], &[]);
    let parent = write()?;
    ensure!(
        parent == base::listing(root, &["rev-parse", &format!("{head}^{{tree}}")])?.trim(),
        "cannot reproduce the complete parent tree"
    );
    // This database contains only the reconstructed tree objects. Exclude them
    // from the outgoing pack and never read unrelated blobs into it.
    let objects = || -> Result<std::collections::BTreeSet<String>> {
        Ok(git(
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ],
            &[],
        )?
        .lines()
        .map(str::to_owned)
        .collect())
    };
    let old = pack_diff.map(|_| objects()).transpose()?;
    let mut tree = vec![];
    for entry in listing.split_terminator('\0') {
        let (header, path) = entry.split_once('\t').context("invalid tree")?;
        let Some(content) = changes.get(path) else {
            continue;
        };
        let (mode, _) = header.split_once(" blob ").context("invalid blob")?;
        ensure!(matches!(mode, "100644" | "100755"), "invalid file mode");
        let blob = git(
            &["hash-object", "-w", "--no-filters", "--stdin"],
            content.as_bytes(),
        )?;
        git(
            &["update-index", "--add", "--cacheinfo", mode, &blob, path],
            &[],
        )?;
        tree.push(json!({"path":path, "mode":mode, "type":"blob", "content":content}));
    }
    let expected = write()?;
    ensure!(
        tree.len() == changes.len() && parent != expected,
        "incomplete repair tree"
    );
    let mut bundle = json!({"baseTree":parent, "expectedTree":expected, "tree":tree});
    if let (Some(diff), Some(old)) = (pack_diff, old) {
        use std::{
            fmt::Write as _,
            time::{SystemTime, UNIX_EPOCH},
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let identity = format!("Alchemi <alchemi@example.invalid> {now} +0000");
        let body = format!(
            "tree {expected}\nparent {head}\nauthor {identity}\ncommitter {identity}\n\nVerified repair\n\nAlchemi-Fix: {diff}\n"
        );
        let commit = git(
            &["hash-object", "-w", "-t", "commit", "--stdin"],
            body.as_bytes(),
        )?;
        let mut ids = String::new();
        for id in objects()?.difference(&old) {
            writeln!(ids, "{id}")?;
        }
        let bytes = private_git(temp.path(), &["pack-objects", "--stdout"], ids.as_bytes())?;
        ensure!(bytes.len() <= 8 * 1024 * 1024, "fix pack exceeds 8 MiB");
        let mut hex = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            write!(hex, "{byte:02x}")?;
        }
        bundle["packHex"] = json!(hex);
        bundle["commit"] = json!(commit);
    }
    Ok(bundle)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(
        matches!(args.head.len(), 40 | 64)
            && args
                .head
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            && base::resolve(&root, &args.head)? == args.head,
        "fix requires a full local commit ID"
    );
    let p = super::load_project(&root, args.runtime, true)?.context("missing external contract")?;
    let selection = Selection {
        browser: p.has_journeys(),
        ..Default::default()
    };
    let original = base::load(&root, &args.head, selection)?;
    let check = || -> Result<()> {
        let path = p.spec_path.as_deref().context("missing contract")?;
        ensure!(
            !path.canonicalize()?.starts_with(&root)
                && serde_json::to_string(
                    &spec::load(&root, Some(path), None, None, &p.documents, false)?.spec
                )? == serde_json::to_string(&p.spec)?,
            "contract changed during verification"
        );
        Ok(())
    };
    let submitted = args
        .patch
        .as_deref()
        .map(repair::read_patch)
        .transpose()?
        .map(|s| edits::parse(&s, &original))
        .transpose()?;
    let (report, proof) = repair::verify(
        &p,
        &original,
        submitted,
        None,
        repair::Policy {
            finding: Some(&args.finding),
            limit: args.max_attempts.into(),
            check_inputs: &check,
        },
    )?;
    let code = match report.verdict {
        "verified" => 0,
        "rejected" => 1,
        _ => 2,
    };
    let mut out = io::stdout().lock();
    let mut result = json!({"version":1,"head":args.head,"report":report});
    if let Some(proof) = proof {
        let last = report.attempts.last().context("missing confirmation")?;
        let changes = edits::parse(proof.as_patch(), &original)?;
        let mut candidate = original.clone();
        candidate.extend(changes.clone());
        ensure!(
            last.resolved.contains(&args.finding)
                && !last.candidate.incomplete()
                && last
                    .confirmation
                    .as_ref()
                    .is_some_and(|run| !run.incomplete())
                && changes.keys().all(|name| !replay::test(name))
                && p.snapshot_id(&candidate)? == last.candidate.snapshot_id,
            "repair proof does not cover the requested change"
        );
        if matches!(args.format, Format::Publication | Format::GitPack) {
            ensure!(
                report.baseline.suite_id.is_some(),
                "publication requires a native test suite"
            );
            result["publication"] = publication(
                &root,
                &args.head,
                &changes,
                matches!(args.format, Format::GitPack).then_some(last.diff_id.as_str()),
            )?;
        }
        check()?;
        if matches!(args.format, Format::Patch) {
            out.write_all(proof.as_patch().as_bytes())?;
        }
    }
    if !matches!(args.format, Format::Patch) {
        serde_json::to_writer_pretty(&mut out, &result)?;
        writeln!(out)?;
    }
    Ok(ExitCode::from(code))
}
