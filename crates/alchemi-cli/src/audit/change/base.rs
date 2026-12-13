//! Read committed blobs directly. No checkout, filters or project commands.
use super::super::{Files, browser, supported};
use crate::sources;
use alchemi_adapters::WebSyntax;
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).env("GIT_NO_LAZY_FETCH", "1").args([
        "--no-replace-objects",
        "--no-pager",
        "-c",
        "core.fsmonitor=false",
    ]);
    cmd
}

pub(super) fn resolve(root: &Path, revision: &str) -> Result<String> {
    ensure!(
        !revision.starts_with('-') && !revision.is_empty(),
        "expected a local Git revision"
    );
    ensure!(
        sources::git(root, &["rev-parse", "--show-prefix"])? == b"\n",
        "review requires the repository root"
    );
    let result = git(root)
        .args([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])
        .output()?;
    let id = std::str::from_utf8(&result.stdout)?.trim();
    ensure!(
        result.status.success()
            && matches!(id.len(), 40 | 64)
            && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "commit unavailable locally"
    );
    Ok(id.into())
}

pub(super) fn merge_base(root: &Path, target: &str, head: &str) -> Result<String> {
    let output = git(root)
        .args(["merge-base", "--all", target, head])
        .output()?;
    let bases = std::str::from_utf8(&output.stdout)?;
    ensure!(
        output.status.success() && bases.lines().count() == 1,
        "review requires one common ancestor, check local history"
    );
    resolve(root, bases.trim())
}

fn listing(root: &Path, args: &[&str]) -> Result<String> {
    let mut index = git(root).args(args).stdout(Stdio::piped()).spawn()?;
    let mut bytes = Vec::new();
    let result = index
        .stdout
        .take()
        .unwrap()
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes);
    let status = index.wait()?;
    ensure!(
        result? <= 16 * 1024 * 1024 && status.success(),
        "cannot read Git listing within 16 MiB"
    );
    Ok(String::from_utf8(bytes)?)
}

fn included(adapter: &WebSyntax, path: &str, assets: bool) -> bool {
    !path
        .split('/')
        .any(|p| matches!(p, ".git" | "node_modules" | "target" | "dist" | "coverage"))
        && supported(adapter, path, assets)
}

// The ordinary inventory respects ignore rules even for tracked files. A new
// ignore rule must never turn a tracked edit into a clean comparison.
pub(super) fn working_tree(root: &Path, before: &Files, assets: bool) -> Result<Files> {
    let after = super::snapshot(root, &sources::inventory(root)?, assets)?;
    let adapter = WebSyntax::default();
    let listing = listing(root, &["ls-files", "--stage", "-z"])?;
    let mut tracked = std::collections::BTreeSet::new();
    for record in listing.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid index entry")?;
        if included(&adapter, path, assets) {
            ensure!(
                header.ends_with(" 0") && sources::valid_relative_path(path),
                "unmerged or unsupported source path"
            );
            tracked.insert(path);
        }
    }
    tracked.extend(before.keys().map(String::as_str));
    for path in tracked.into_iter().filter(|p| !after.contains_key(*p)) {
        match root.join(path).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => anyhow::bail!("a tracked source is ignored, inaccessible or nonregular"),
        }
    }
    Ok(after)
}

pub(super) fn load(root: &Path, id: &str, assets: bool) -> Result<Files> {
    let adapter = WebSyntax::default();
    let tree = listing(root, &["ls-tree", "-rz", id])?;
    let mut blobs = Vec::new();
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid base tree")?;
        if !included(&adapter, path, assets) {
            continue;
        }
        let (mode, oid) = header
            .split_once(" blob ")
            .context("unsupported base entry")?;
        ensure!(
            matches!(mode, "100644" | "100755") && sources::valid_relative_path(path),
            "expected a regular base source file"
        );
        ensure!(blobs.len() < 20000, "review exceeds 20000 base files");
        blobs.push((path, oid));
    }
    let mut child = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| -> Result<Files> {
        let mut input = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut files = Files::new();
        let mut total = 0;
        for (path, oid) in blobs {
            writeln!(input, "{oid}")?;
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let n = line
                .trim_end()
                .strip_prefix(&format!("{oid} blob "))
                .context("missing base blob")?
                .parse::<usize>()?;
            ensure!(n <= 2 * 1024 * 1024, "base file exceeds 2 MiB limit");
            let mut data = vec![0; n + 1];
            reader.read_exact(&mut data)?;
            ensure!(data.pop() == Some(b'\n'), "invalid Git blob framing");
            let value = browser::decode(data, path)?;
            total += path.len() + value.len();
            ensure!(total <= 64 * 1024 * 1024, "base snapshot exceeds 64 MiB");
            files.insert(path.to_owned(), value);
        }
        Ok(files)
    })();
    let status = child.wait()?;
    let files = result?;
    ensure!(status.success(), "cannot read base blobs");
    Ok(files)
}
