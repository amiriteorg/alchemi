//! Host-owned findings and citations derived from one fresh graph.
mod local;
use crate::{index, sources};
use alchemi_adapters::{
    index::{Imports, Indexer},
    specialists::Kind,
};
use alchemi_core::{
    Category, Config, Finding, Layer, Location, Severity, fingerprint, report::Platform,
};
use alchemi_graph::{Files, link_with_build};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    Security,
    Efficiency,
    Simplification,
    Apple,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Only include findings citing this relative file.
    #[arg(long, conflicts_with = "diff")]
    focus: Option<String>,
    /// Only include findings citing current files changed since a local commit.
    #[arg(long)]
    diff: Option<String>,
    /// Limit the review to one or more passes.
    #[arg(long = "pass", value_enum)]
    passes: Vec<Pass>,
    /// Require this explicit route middleware for the security pass.
    #[arg(long)]
    guard: Option<String>,
    #[command(flatten)]
    local: local::Options,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    file: String,
    symbol: String,
    definition_line: usize,
    line: usize,
}

#[derive(Serialize)]
pub struct Review {
    #[serde(flatten)]
    pub finding: Finding,
    platform: Platform,
    pass: Pass,
    citations: [Citation; 2],
    #[serde(rename = "multipleCallSites")]
    multiple_callers: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    triage: Option<alchemi_router::Triage>,
}

impl Review {
    pub fn site(&self) -> alchemi_compiler::Site<'_> {
        let target = &self.citations[1];
        alchemi_compiler::Site {
            finding: &self.finding,
            target_file: &target.file,
            target_line: target.definition_line,
            symbol: &target.symbol,
        }
    }
}

pub fn identity(input: &BTreeMap<String, String>) -> String {
    fingerprint(input.iter().flat_map(|(p, s)| [p.as_str(), s.as_str()]))
}

impl Pass {
    fn description(
        self,
    ) -> (
        &'static str,
        Category,
        &'static str,
        &'static str,
        &'static str,
    ) {
        match self {
            Self::Security => (
                "alchemi.graph.route-guard",
                Category::Security,
                "Review the registered handler",
                "A named route handler is registered without the requested explicit middleware.",
                "Check the handler and any global middleware against the intended access policy.",
            ),
            Self::Efficiency => (
                "alchemi.graph.loop-io",
                Category::Efficiency,
                "Review repeated I/O",
                "A loop calls a helper that contains a request or database operation.",
                "Measure requests per iteration and consider batching independent work.",
            ),
            Self::Simplification => (
                "alchemi.graph.forwarding-chain",
                Category::Quality,
                "Review consecutive forwarding functions",
                "Two functions each return a single call forwarding their only parameter unchanged.",
                "Check public API and compatibility constraints before removing an unnecessary layer.",
            ),
            Self::Apple => (
                "alchemi.graph.main-actor-sleep",
                Category::Concurrency,
                "Review blocking work on the main actor",
                "A function marked @MainActor calls a helper containing Thread.sleep.",
                "Check the execution context and consider suspending the task instead of blocking the thread.",
            ),
        }
    }
}

pub fn analyze(
    input: &BTreeMap<String, String>,
    config: &Config,
    passes: &BTreeSet<Pass>,
    scope: Option<&BTreeSet<String>>,
) -> Result<Vec<Review>> {
    let mut files = Files::new();
    let mut annotations = BTreeMap::new();
    let mut parser = Indexer::default();
    let mut sites = 0;
    for (file, src) in input {
        let (facts, marks) = parser
            .inspect(file, src, config, Imports::All)
            .with_context(|| format!("cannot inspect {file:?}"))?;
        sites += facts.len();
        ensure!(sites <= 500_000, "too many graph sites");
        files.insert(file.clone(), facts);
        annotations.insert(file, marks);
    }
    let build = alchemi_graph::build::Build::from_sources(input).map_err(anyhow::Error::msg)?;
    link_with_build(&mut files, &build).map_err(anyhow::Error::msg)?;
    // Link evidence by declaration and symbol, never just by the callee spelling.
    let mut incoming = BTreeMap::new();
    for call in files.values().flat_map(|f| &f.calls) {
        if let Some(t) = &call.target {
            *incoming
                .entry((&t.file, t.line, &call.name))
                .or_insert(0usize) += 1;
        }
    }
    let mut evidence = BTreeMap::new();
    for (&file, marks) in &annotations {
        // Citations identify a declaration by file, symbol and line. Two
        // types can each have an identically named method on the same line.
        let mut unique = BTreeMap::new();
        if marks.iter().any(|m| m.kind == Kind::Sleep) {
            for site in &files[file].symbols {
                unique
                    .entry((&site.name, site.line))
                    .and_modify(|v| *v = false)
                    .or_insert(true);
            }
        }
        for mark in marks {
            let call = &files[file].calls[mark.call];
            let pass = match mark.kind {
                Kind::Io => Pass::Efficiency,
                Kind::Sleep if unique.get(&(&mark.owner, mark.definition)) == Some(&true) => {
                    Pass::Apple
                }
                Kind::Forward if call.target.is_some() && call.name != mark.owner => {
                    Pass::Simplification
                }
                _ => continue,
            };
            evidence
                .entry((file, &mark.owner, mark.definition, pass))
                .or_insert(call);
        }
    }
    let mut rows = vec![];
    let mut occurrences = BTreeMap::new();
    for (&file, marks) in &annotations {
        for mark in marks {
            let pass = match mark.kind {
                Kind::Guard => Pass::Security,
                Kind::Loop => Pass::Efficiency,
                Kind::Forward => Pass::Simplification,
                Kind::MainActor => Pass::Apple,
                _ => continue,
            };
            if !passes.is_empty() && !passes.contains(&pass) {
                continue;
            }
            let call = &files[file].calls[mark.call];
            let Some(target) = &call.target else { continue };
            if scope.is_some_and(|s| !s.contains(file) && !s.contains(&target.file)) {
                continue;
            }
            if target.file == *file && target.line == mark.definition && call.name == mark.owner {
                continue;
            }
            let line = if pass == Pass::Security {
                target.line
            } else {
                let Some(next) = evidence.get(&(&target.file, &call.name, target.line, pass))
                else {
                    continue;
                };
                if pass == Pass::Simplification
                    && next
                        .target
                        .as_ref()
                        .is_some_and(|t| t.file == *file && t.line == mark.definition)
                {
                    continue;
                }
                next.line
            };
            let (rule, category, title, proof, impact) = pass.description();
            let symbol = match &call.swift_receiver {
                Some(receiver) => format!("{receiver}.{}", call.name),
                None => call.name.clone(),
            };
            let promotable = Config::valid_route_guard(&call.name)
                && call
                    .swift_receiver
                    .as_deref()
                    .is_none_or(Config::valid_route_guard);
            let key = fingerprint([rule, file, &mark.owner, &target.file, &symbol]);
            let key = if pass == Pass::Security {
                fingerprint([
                    key.as_str(),
                    config
                        .required_route_guard
                        .as_deref()
                        .expect("guard policy"),
                ])
            } else {
                key
            };
            let count = occurrences.entry(key.clone()).or_insert(0usize);
            let id = fingerprint([key.as_str(), &count.to_string()]);
            *count += 1;
            ensure!(rows.len() < 10_000, "too many specialist findings");
            rows.push(Review {
                triage: None,
                multiple_callers: incoming
                    .get(&(&target.file, target.line, &call.name))
                    .is_some_and(|count| *count > 1),
                pass,
                platform: Platform::for_file(file),
                citations: [
                    Citation {
                        file: file.clone(),
                        symbol: mark.owner.clone(),
                        line: call.line,
                        definition_line: mark.definition,
                    },
                    Citation {
                        file: target.file.clone(),
                        symbol,
                        line,
                        definition_line: target.line,
                    },
                ],
                finding: Finding {
                    id,
                    rule_id: rule.into(),
                    layer: Layer::Deterministic,
                    category,
                    severity: Severity::Medium,
                    confidence: 1.0,
                    location: Location {
                        file: file.clone(),
                        symbol: Some(mark.owner.clone()),
                        start_line: call.line,
                        end_line: call.line,
                        route: None,
                    },
                    title,
                    evidence: proof.into(),
                    impact,
                    patch: None,
                    dependency: None,
                    promotable_to_rule: Some(promotable),
                },
            });
        }
    }
    Ok(rows)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    ensure!(root.is_dir(), "expected a project directory");
    let input = index::snapshot(&root)?;
    ensure!(!input.is_empty(), "no supported sources");
    let scope = if let Some(file) = args.focus {
        ensure!(
            input.contains_key(&file),
            "focus must name a selected source"
        );
        Some(BTreeSet::from([file]))
    } else if let Some(base) = args.diff {
        Some(
            sources::changed(&root, &base)?
                .into_iter()
                .filter(|p| input.contains_key(p))
                .collect(),
        )
    } else {
        None
    };
    let mut passes: BTreeSet<_> = args.passes.into_iter().collect();
    if passes.is_empty() {
        passes.extend([Pass::Efficiency, Pass::Simplification, Pass::Apple]);
        if args.guard.is_some() {
            passes.insert(Pass::Security);
        }
    }
    ensure!(
        passes.contains(&Pass::Security) == args.guard.is_some(),
        "security pass requires --guard and vice versa"
    );
    if let Some(name) = &args.guard {
        ensure!(
            Config::valid_route_guard(name),
            "expected a simple guard identifier"
        );
    }
    let config = Config {
        required_route_guard: args.guard,
        ..Config::default()
    };
    let mut rows = analyze(&input, &config, &passes, scope.as_ref())?;
    let (calls, incomplete) = local::apply(args.local, &root, &passes, &mut rows)?;
    ensure!(
        input == index::snapshot(&root)?,
        "sources changed during review"
    );
    let snapshot_id = identity(&input);
    let report = serde_json::json!({"version":1,"snapshotId":snapshot_id,"passes":passes,"filesParsed":input.len(),
        "scope":scope,"findings":rows,"modelCalls":calls,"triageIncomplete":incomplete});
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, &report)?;
    writeln!(output)?;
    Ok(if incomplete {
        ExitCode::from(2)
    } else if rows.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
