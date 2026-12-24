//! Host-owned replay, rule storage and activation. Installation is always explicit.
use crate::{audit::change::gate, index, inspect, sources};
use alchemi_compiler::{Rule, Scanner, compile};
use alchemi_core::Config;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tempfile::NamedTempFile;

pub(crate) const LIMIT: usize = 64;
pub(crate) const MAX_BYTES: usize = 8192;

pub(crate) fn parse(name: &std::ffi::OsStr, text: &str) -> Result<Rule> {
    ensure!(text.len() <= MAX_BYTES, "local rule exceeds 8 KiB");
    let rule = Rule::parse(text)?;
    ensure!(
        name == format!("{}.json", rule.id()).as_str(),
        "unexpected local rule filename"
    );
    Ok(rule)
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Replay accepted inspect IDs and print a tested local rule.
    Compile {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Source snapshotId returned by inspect.
        #[arg(long)]
        snapshot: String,
        /// Accept a specific inspect finding ID. Repeat for distinct sites.
        #[arg(long, required = true)]
        accept: Vec<String>,
        /// Incident reference allowing one accepted site.
        #[arg(long)]
        postmortem: Option<String>,
        /// Required middleware name for the route pass.
        #[arg(long)]
        guard: Option<String>,
        /// Create a new rule under .alchemi/rules. Never overwrite.
        #[arg(long)]
        install: bool,
    },
    /// Keep a private file private after the run. Turns accepted parts.private-import findings into a tested local rule.
    Boundary {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        accepted: gate::Accepted,
        /// Incident reference allowing one accepted site.
        #[arg(long)]
        postmortem: Option<String>,
        /// Create a new rule under .alchemi/rules. Never overwrite.
        #[arg(long)]
        install: bool,
    },
    /// Rebuild and parse each installed rule's synthetic positive and negative controls.
    Test {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

fn directory(root: &Path, create: bool) -> Result<Option<PathBuf>> {
    let mut dir = root.to_owned();
    for part in [".alchemi", "rules"] {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Ok(m) => ensure!(m.is_dir(), "expected real local rule directories"),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                fs::create_dir(&dir)?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(dir))
}

fn load(root: &Path) -> Result<Vec<Rule>> {
    let Some(dir) = directory(root, false)? else {
        return Ok(vec![]);
    };
    let mut rules = vec![];
    for item in fs::read_dir(dir)? {
        let item = item?;
        ensure!(
            rules.len() < LIMIT
                && item.file_type()?.is_file()
                && item.metadata()?.len() <= MAX_BYTES as u64,
            "expected at most 64 regular local rules of up to 8 KiB each"
        );
        let rule = parse(&item.file_name(), &sources::read(&item.path())?)?;
        rules.push(rule);
    }
    rules.sort_by(|a, b| a.id().cmp(b.id()));
    Ok(rules)
}

pub fn scanner(root: &Path) -> Result<Scanner> {
    Scanner::new(&load(root)?)
}

pub fn preview(
    root: &Path,
    snapshot: &str,
    accept: &[String],
    postmortem: Option<String>,
    guard: Option<String>,
) -> Result<Rule> {
    ensure!(
        (1..=32).contains(&accept.len()) && guard.as_deref().is_none_or(Config::valid_route_guard),
        "invalid rule inputs"
    );
    let input = index::snapshot(root)?;
    ensure!(
        inspect::identity(&input) == snapshot,
        "stale inspect snapshot"
    );
    let config = Config {
        required_route_guard: guard.clone(),
        ..Config::default()
    };
    let findings = inspect::analyze(&input, &config, &Default::default(), None)?;
    let sites = accept
        .iter()
        .map(|id| {
            findings
                .iter()
                .find(|r| &r.finding.id == id)
                .map(inspect::Review::site)
                .context("unknown finding or missing guard")
        })
        .collect::<Result<Vec<_>>>()?;
    let rule = compile(snapshot, &sites, guard, postmortem)?;
    let mut scanner = Scanner::new(std::slice::from_ref(&rule))?;
    let mut files = std::collections::BTreeMap::new();
    for site in sites {
        let loc = &site.finding.location;
        if !files.contains_key(&loc.file) {
            files.insert(
                loc.file.clone(),
                scanner.local(&loc.file, &input[&loc.file])?,
            );
        }
        ensure!(files[&loc.file].iter().any(|f| f.location.start_line==loc.start_line && f.location.symbol==loc.symbol),"rule missed an accepted call");
    }
    ensure!(
        input == index::snapshot(root)?,
        "sources changed during rule compilation"
    );
    Ok(rule)
}

/// A rule about the private file that the accepted imports lead to.
fn boundary(snapshot: &str, found: &[gate::Crossing], postmortem: Option<String>) -> Result<Rule> {
    let crossings: Vec<_> = found
        .iter()
        .map(|one| alchemi_compiler::Crossing {
            id: &one.id,
            file: &one.file,
            line: one.line,
            target: &one.private.file,
            names: &one.private.names,
            within: &one.within,
        })
        .collect();
    let rule = alchemi_compiler::boundary(snapshot, &crossings, postmortem)?;
    let mut scanner = Scanner::new(std::slice::from_ref(&rule))?;
    for one in found {
        let seen = scanner.local(&one.file, &one.source)?;
        ensure!(
            seen.iter().any(|f| f.location.start_line == one.line),
            "{}:{} names the file by a project setting, which a local rule does not read",
            one.file,
            one.line
        );
    }
    Ok(rule)
}

/// Print a rule and, if asked to, create its file.
fn publish(root: &Path, rule: Rule, install: bool) -> Result<()> {
    let text = serde_json::to_string_pretty(&rule)?;
    if install {
        let mut rules = load(root)?;
        ensure!(
            rules.len() < LIMIT && text.len() < MAX_BYTES,
            "local rule limit exceeded"
        );
        let name = format!("{}.json", rule.id());
        rules.push(rule);
        Scanner::new(&rules)?;
        let dir = directory(root, true)?.context("missing local rule directory")?;
        let mut file = NamedTempFile::new_in(&dir)?;
        writeln!(file, "{text}")?;
        file.persist_noclobber(dir.join(name))
            .context("cannot create rule")?;
    }
    println!("{text}");
    Ok(())
}

pub fn run(cmd: Command) -> Result<ExitCode> {
    match cmd {
        Command::Compile {
            path,
            snapshot,
            accept,
            postmortem,
            guard,
            install,
        } => {
            let root = path.canonicalize()?;
            ensure!(root.is_dir(), "expected a project directory");
            let rule = preview(&root, &snapshot, &accept, postmortem, guard)?;
            publish(&root, rule, install)?;
        }
        Command::Boundary {
            path,
            accepted,
            postmortem,
            install,
        } => {
            let root = path.canonicalize()?;
            let (snapshot, found) = accepted.crossings(&root)?;
            let rule = boundary(&snapshot, &found, postmortem)?;
            publish(&root, rule, install)?;
        }
        Command::Test { path } => {
            let root = path.canonicalize()?;
            ensure!(root.is_dir(), "expected a project directory");
            let rules = load(&root)?;
            ensure!(!rules.is_empty(), "no installed rules");
            Scanner::new(&rules)?;
            println!(
                "{}",
                json!({"version":1,"ruleIds":rules.iter().map(Rule::id).collect::<Vec<_>>(),"testsPassed":2*rules.len()})
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
