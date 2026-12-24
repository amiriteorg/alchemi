use alchemi_adapters::{AnalyzerAdapter, RULES, reports::Reports};
use alchemi_core::{Config, Finding};
use anyhow::{Context, Result, bail, ensure};
use ignore::WalkBuilder;
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Read},
    path::Path,
    process::Command,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub fn read(path: &Path) -> Result<String> {
    String::from_utf8(read_bytes(path)?).context("expected UTF-8")
}

pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "expected a regular file"
    );
    let mut source = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut source)?;
    ensure!(source.len() as u64 <= MAX_BYTES, "file exceeds 2 MiB limit");
    Ok(source)
}

pub fn config(root: &Path) -> Result<Config> {
    let path = root.join(".alchemi.toml");
    match fs::symlink_metadata(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Config::default()),
        Err(err) => return Err(err.into()),
        Ok(_) => {}
    }
    let text = read(&path).context("cannot read .alchemi.toml")?;
    parse_config(&text)
}

pub fn parse_config(text: &str) -> Result<Config> {
    let config = Config::parse(text)
        .map_err(|err| anyhow::anyhow!("invalid .alchemi.toml: {}", err.message()))?;
    for rule in &config.disabled_rules {
        ensure!(
            RULES.contains(&rule.as_str()),
            "unknown rule in .alchemi.toml: {rule:?}"
        );
    }
    Ok(config)
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["-c", "core.fsmonitor=false", "--no-pager"])
        .args(args)
        .output()
        .context("could not run Git")?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

pub(crate) fn changed(root: &Path, revision: &str) -> Result<HashSet<String>> {
    ensure!(
        !revision.starts_with('-') && !revision.is_empty(),
        "expected a Git revision"
    );
    ensure!(
        git(root, &["rev-parse", "--show-prefix"])? == b"\n",
        "--diff requires the repository root"
    );
    let commit = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )?;
    let base = std::str::from_utf8(&commit)?.trim();
    let tracked = git(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=all",
            "--name-only",
            "--diff-filter=ACMTD",
            "-z",
            base,
            "--",
        ],
    )?;
    let new = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let mut paths = HashSet::new();
    for output in [tracked, new] {
        for name in std::str::from_utf8(&output)?.split_terminator('\0') {
            paths.insert(name.to_owned());
        }
    }
    Ok(paths)
}

pub fn files(
    root: &Path,
    diff: Option<&str>,
    adapter: &impl AnalyzerAdapter,
    mut reports: Reports,
) -> Result<Vec<(String, Vec<Finding>)>> {
    let selected = diff.map(|r| changed(root, r)).transpose()?;
    let mut paths = Vec::new();
    for path in inventory(root)? {
        // Confirm clean analyzer targets too, without adding them to the scan.
        let imported = reports.take(&path);
        if !adapter.supports(&path) && imported.is_empty() {
            continue;
        }
        if selected.as_ref().is_none_or(|set| set.contains(&path)) {
            paths.push((path, imported));
        }
    }
    ensure!(
        reports.is_empty(),
        "diagnostic references a missing, excluded or symlinked file"
    );
    Ok(paths)
}

pub(crate) fn valid_relative_path(path: &str) -> bool {
    path.len() <= 4096
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

pub(crate) fn walk(
    root: &Path,
    excluded: &'static [&str],
) -> impl Iterator<Item = Result<ignore::DirEntry>> {
    WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .parents(false)
        .git_global(false)
        .require_git(false)
        .filter_entry(move |e| {
            e.depth() == 0
                || (!excluded.contains(&e.file_name().to_str().unwrap_or_default())
                    && !matches!(
                        e.file_name().to_str(),
                        Some(".git" | "node_modules" | "target" | "dist" | "coverage")
                    ))
        })
        .build()
        .map(|item| {
            let entry = item?;
            if let Some(err) = entry.error() {
                bail!("invalid ignore file: {err}");
            }
            Ok(entry)
        })
}

pub(crate) fn inventory(root: &Path) -> Result<Vec<String>> {
    Ok(entries(root)?.0)
}

/// Every regular file and every symbolic link below a folder.
pub(crate) fn entries(root: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let (mut files, mut links) = (Vec::new(), Vec::new());
    for item in walk(root, &[]) {
        let entry = item?;
        let paths = match entry.file_type() {
            Some(kind) if kind.is_file() => &mut files,
            Some(kind) if kind.is_symlink() => &mut links,
            _ => continue,
        };
        let path = entry
            .path()
            .strip_prefix(root)?
            .to_str()
            .context("path is not UTF-8")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        paths.push(path);
    }
    files.sort_unstable();
    Ok((files, links))
}
