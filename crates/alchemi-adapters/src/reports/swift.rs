//! Bind Swift reports to local bytes supplied by the CLI. Never fetch package URLs.
use super::{Failures, Match, Reports, decode, valid_id};
use alchemi_core::{Category, Severity};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

type Packages = BTreeSet<(String, String)>;

pub(super) fn package_key(name: &str) -> String {
    if name
        .split_once('/')
        .is_some_and(|(host, _)| host.eq_ignore_ascii_case("github.com"))
    {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
}

#[derive(Default)]
pub(super) struct Checks {
    pub(super) locations: BTreeMap<String, Vec<(usize, Option<usize>)>>,
    locks: BTreeMap<String, Packages>,
}

#[derive(Deserialize)]
struct Violation {
    #[serde(flatten)]
    failures: Failures,
    file: String,
    line: usize,
    character: Option<usize>,
    rule_id: String,
    severity: String,
}

impl Reports {
    pub fn swiftlint(
        &mut self,
        data: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        for row in decode::<Vec<Violation>>(data)? {
            row.failures.check()?;
            ensure!(valid_id(&row.rule_id), "invalid SwiftLint rule ID");
            let file = normalize(&row.file)?;
            ensure!(
                file.ends_with(".swift") && row.character != Some(0),
                "invalid SwiftLint location"
            );
            let severity = match row.severity.as_str() {
                "Error" => Severity::High,
                "Warning" => Severity::Medium,
                _ => anyhow::bail!("unsupported SwiftLint severity"),
            };
            let (title, impact) = match row.rule_id.as_str() {
                "force_cast" => (
                    "Forced Swift cast",
                    "Use a conditional cast and handle mismatched types.",
                ),
                "force_try" => ("Forced Swift try", "Propagate or handle the thrown error."),
                "force_unwrapping" => (
                    "Forced optional unwrap",
                    "Handle the missing value before using it.",
                ),
                _ => (
                    "Review a SwiftLint diagnostic",
                    "Review the rule and its context in the local source.",
                ),
            };
            self.swift
                .locations
                .entry(file)
                .or_default()
                .push((row.line, row.character));
            self.add(
                Match {
                    dependency: None,
                    path: row.file,
                    start: row.line,
                    end: row.line,
                    rule: format!("swiftlint.{}", row.rule_id),
                    category: Category::Quality,
                    severity,
                    title,
                    impact,
                    evidence: format!("SwiftLint reported {}.", row.rule_id),
                },
                &normalize,
            )?;
        }
        Ok(())
    }

    pub(super) fn swift_lock(&mut self, file: String, packages: Packages) -> Result<()> {
        ensure!(
            !packages.is_empty() && self.swift.locks.insert(file, packages).is_none(),
            "empty or duplicate Swift package report"
        );
        Ok(())
    }

    pub fn swift_targets(&self) -> impl Iterator<Item = &str> {
        self.swift
            .locations
            .keys()
            .chain(self.swift.locks.keys())
            .map(String::as_str)
    }

    pub fn check_swift(&self, files: &BTreeMap<String, Vec<u8>>, complete: bool) -> Result<()> {
        let read = |file: &str| {
            let bytes = files
                .get(file)
                .context("missing, excluded or linked Swift input")?;
            std::str::from_utf8(bytes).context("Swift input must be UTF-8")
        };
        for (file, positions) in &self.swift.locations {
            let lines: Vec<_> = read(file)?.lines().map(str::len).collect();
            for &(line, column) in positions {
                // SwiftLint columns may be omitted or measured in different Unicode units.
                let length = lines
                    .get(line - 1)
                    .context("Swift diagnostic line outside source")?;
                ensure!(
                    column.is_none_or(|c| c <= length + 1),
                    "Swift diagnostic column outside source"
                );
            }
        }
        for (file, reported) in &self.swift.locks {
            let pins = resolved(read(file)?)?;
            ensure!(
                reported.is_subset(&pins) && (!complete || *reported == pins),
                "OSV packages do not match Package.resolved"
            );
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Resolved {
    version: u32,
    pins: Vec<Pin>,
}
#[derive(Deserialize)]
struct Pin {
    kind: String,
    location: String,
    state: State,
}
#[derive(Deserialize)]
struct State {
    version: String,
}

fn resolved(data: &str) -> Result<Packages> {
    let lock: Resolved = decode(data)?;
    ensure!(
        matches!(lock.version, 2 | 3),
        "unsupported Package.resolved version"
    );
    let mut pins = Packages::new();
    let mut seen = BTreeSet::new();
    for pin in lock.pins {
        let name = pin
            .location
            .strip_prefix("https://")
            .context("expected HTTPS Swift package location")?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        ensure!(
            pin.kind == "remoteSourceControl"
                && name.contains('/')
                && name
                    .split('/')
                    .all(|part| valid_id(part) && !matches!(part, "." | ".."))
                && !pin.state.version.is_empty()
                && seen.insert(package_key(name)),
            "invalid or ambiguous Swift package pin"
        );
        pins.insert((package_key(name), pin.state.version));
    }
    Ok(pins)
}
