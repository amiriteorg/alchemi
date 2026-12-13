use crate::sources;
use alchemi_core::{Config, Stack};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn marker(name: &str, directory: bool) -> Option<Stack> {
    if directory {
        return (name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace"))
            .then_some(Stack::XcodeProject);
    }
    match name {
        "Cargo.toml" => Some(Stack::Rust),
        "package.json" => Some(Stack::Javascript),
        "tsconfig.json" => Some(Stack::Typescript),
        "pyproject.toml" | "requirements.txt" => Some(Stack::Python),
        file if file.starts_with("requirements-") && file.ends_with(".txt") => Some(Stack::Python),
        "Package.swift" => Some(Stack::SwiftPackage),
        "Podfile" => Some(Stack::Cocoapods),
        _ => None,
    }
}

fn detect(root: &Path) -> Result<BTreeSet<Stack>> {
    let mut stacks = BTreeSet::new();
    for (count, item) in
        sources::walk(root, &[".build", "Pods", "vendor", ".venv", "DerivedData"]).enumerate()
    {
        ensure!(count < 100_000, "init exceeds the 100,000 entry limit");
        let entry = item?;
        let Some(kind) = entry.file_type() else {
            continue;
        };
        if (kind.is_dir() || kind.is_file())
            && let Some(name) = entry.file_name().to_str()
            && let Some(stack) = marker(name, kind.is_dir())
        {
            stacks.insert(stack);
        }
    }
    Ok(stacks)
}

pub fn run(path: &Path, dry_run: bool) -> Result<()> {
    // A trailing slash or "/." makes lstat follow a final directory symlink.
    let path: std::path::PathBuf = path.components().collect();
    ensure!(
        fs::symlink_metadata(&path)?.is_dir(),
        "expected a project directory"
    );
    let root = path.canonicalize()?;
    let stacks = detect(&root)?;
    let template = Config::template(&stacks)?;
    ensure!(
        sources::parse_config(&template)?.stacks == stacks,
        "invalid generated config"
    );
    if dry_run {
        io::stdout().lock().write_all(template.as_bytes())?;
    } else {
        let mut file = NamedTempFile::new_in(&root)?;
        file.write_all(template.as_bytes())?;
        file.persist_noclobber(root.join(".alchemi.toml"))
            .context("cannot create .alchemi.toml without overwriting an existing file. Preview with --dry-run")?;
        eprintln!("Created .alchemi.toml");
    }
    tool_hints(&stacks);
    Ok(())
}

// Names only. Never invoke a tool from PATH or interpolate repository data into a command.
fn tool_hints(stacks: &BTreeSet<Stack>) {
    let Some(path) = env::var_os("PATH") else {
        return;
    };
    let dirs: Vec<_> = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    let mut names = BTreeSet::from(["gitleaks", "semgrep", "osv-scanner"]);
    for stack in stacks {
        let tools: &[&str] = match stack {
            Stack::Javascript | Stack::Typescript => &["node", "tsc"],
            Stack::Python => &["python3", "pytest"],
            Stack::Rust => &["cargo"],
            Stack::SwiftPackage => &["swift", "swiftlint"],
            Stack::XcodeProject => &["xcodebuild", "xcrun", "swiftlint"],
            Stack::Cocoapods => &["pod"],
        };
        names.extend(tools.iter().copied());
    }
    let found = names
        .into_iter()
        .filter(|name| dirs.iter().any(|d| d.join(name).is_file()))
        .collect::<Vec<_>>();
    if !found.is_empty() {
        eprintln!("Found on PATH (not executed): {}", found.join(", "));
    }
}
