mod browser;
mod execute;
mod graph;
mod render;
mod spec;

use crate::{analyzers::Analyzers, sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{Config, Finding, Severity, audit::*, fingerprint};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use execute::Files;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Use an independently supplied JSON contract instead of alchemi.audit.json.
    #[arg(long,conflicts_with_all=["brief","draft"])]
    spec: Option<PathBuf>,
    /// Extract claims from this Markdown brief instead of the repository contract.
    #[arg(long)]
    brief: Option<PathBuf>,
    /// Print an editable JSON contract from the brief or README and stop.
    #[arg(long,conflicts_with_all=["sandbox_image","docker_socket","diff","format","Analyzers"])]
    draft: bool,
    /// Include changed files and affected tests without narrowing the audit.
    #[arg(long)]
    diff: Option<String>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Full immutable ID of a local Node or Python image. Enables isolated execution.
    #[arg(long, requires = "docker_socket")]
    sandbox_image: Option<String>,
    #[arg(long, requires = "sandbox_image")]
    docker_socket: Option<PathBuf>,
    #[command(flatten)]
    analyzers: Analyzers,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    Html,
}

fn snapshot(root: &Path, paths: &[String], browser: bool) -> Result<Files> {
    let adapter = WebSyntax::default();
    let mut files = Files::new();
    let mut size = 0;
    for path in paths {
        if !(browser && browser::asset(path))
            && !adapter.supports(path)
            && !path.ends_with(".py")
            && !matches!(path.as_str(), "package.json" | "tsconfig.json")
        {
            continue;
        }
        ensure!(
            sources::valid_relative_path(path),
            "unsupported source path"
        );
        let text = browser::read(&root.join(path), path)
            .with_context(|| format!("cannot read {path:?}"))?;
        size += text.len() + path.len();
        ensure!(
            size <= 64 * 1024 * 1024 && files.len() < 20000,
            "audit exceeds 64 MiB or 20000 source files"
        );
        files.insert(path.clone(), text);
    }
    Ok(files)
}

fn diagnostic(f: Finding) -> Issue {
    let priority = match f.severity {
        Severity::Critical | Severity::High => Priority::Blocker,
        _ => Priority::Review,
    };
    Issue {
        priority,
        rule: f.rule_id,
        file: f.location.file,
        line: f.location.start_line,
        title: f.title.into(),
        evidence: f.evidence,
        action: f.impact.into(),
    }
}

fn review(
    files: &Files,
    config: &Config,
    budgets: &Budgets,
    changed: &Option<BTreeSet<String>>,
    issues: &mut Vec<Issue>,
) -> (Vec<Module>, graph::Graph) {
    let mut adapter = WebSyntax::default();
    let mut modules = vec![];
    let known = files
        .keys()
        .chain(changed.iter().flatten())
        .filter(|p| adapter.supports(p))
        .cloned()
        .collect();
    for file in &config.disabled_rules {
        issues.push(Issue {
            priority: Priority::Review,
            file: ".alchemi.toml".into(),
            line: 1,
            rule: "policy.disabled".into(),
            title: "A scan rule is disabled".into(),
            evidence: file.clone(),
            action: "Confirm this exception with the project owner.".into(),
        });
    }
    for (file, text) in files {
        if file.ends_with(".json") || browser::asset(file) {
            continue;
        }
        let test = graph::test_path(file);
        let mut module = Module {
            file: file.clone(),
            test,
            bytes: text.len(),
            functions: 0,
            imports: vec![],
            reached_by_test: None,
        };
        if !test
            && let Some(max) = budgets.max_module_bytes
            && text.len() > max
        {
            issues.push(Issue {
                priority: Priority::Blocker,
                file: file.clone(),
                line: 1,
                rule: "budget.module-bytes".into(),
                title: "Module exceeds the source size budget".into(),
                evidence: format!("{} bytes against a limit of {max}.", text.len()),
                action: "Split independent responsibilities or remove unused code.".into(),
            });
        }
        if adapter.supports(file) {
            match adapter.review(
                file,
                text,
                config,
                if test {
                    None
                } else {
                    budgets.max_function_lines
                },
            ) {
                Ok(result) => {
                    module.functions = result.functions;
                    module.imports = result
                        .imports
                        .iter()
                        .filter_map(|s| graph::resolve(file, s, &known))
                        .collect();
                    module.imports.sort();
                    module.imports.dedup();
                    issues.extend(result.issues);
                    issues.extend(result.findings.into_iter().map(diagnostic));
                }
                Err(_) => issues.push(Issue {
                    priority: Priority::Blocker,
                    file: file.clone(),
                    line: 1,
                    rule: "syntax.parse".into(),
                    title: "Source could not be parsed".into(),
                    evidence: "Invalid or unsupported web syntax.".into(),
                    action: "Check this file with the project compiler.".into(),
                }),
            }
        }
        modules.push(module);
    }
    let graph = graph::Graph::new(&mut modules);
    for module in &modules {
        if module.reached_by_test == Some(false) {
            issues.push(Issue {
                priority: Priority::Review,
                file: module.file.clone(),
                line: 1,
                rule: "testing.no-import".into(),
                title: "No test import path found".into(),
                evidence: "No recognized test reaches this module through relative imports.".into(),
                action: "Check for indirect coverage or add a test of the public interface.".into(),
            });
        }
    }
    (modules, graph)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize().context("cannot open audit root")?;
    ensure!(root.is_dir(), "audit path must be a directory");
    let load = || {
        spec::load(
            &root,
            args.spec.as_deref(),
            args.brief.as_deref(),
            args.draft,
        )
    };
    let (spec, contract) = load()?;
    if let Some(path) = &args.spec
        && let Ok(relative) = path.canonicalize()?.strip_prefix(&root)
    {
        let path = relative.to_string_lossy();
        ensure!(
            !WebSyntax::default().supports(&path)
                && !browser::asset(&path)
                && !path.ends_with(".py")
                && !matches!(path.as_ref(), "package.json" | "tsconfig.json"),
            "keep the contract separate from runtime inputs"
        );
    }
    if args.draft {
        println!("{}", serde_json::to_string_pretty(&spec)?);
        return Ok(ExitCode::SUCCESS);
    }
    let runner = args
        .sandbox_image
        .clone()
        .zip(args.docker_socket)
        .map(|(image, socket)| Runner::new(image, socket))
        .transpose()?;
    let config = sources::config(&root)?;
    let paths = sources::inventory(&root)?;
    let has_journeys = spec.requirements.iter().any(|r| !r.journeys.is_empty());
    let files = snapshot(&root, &paths, has_journeys)?;
    let changed = args
        .diff
        .as_deref()
        .map(|base| sources::changed(&root, base))
        .transpose()?
        .map(|paths| paths.into_iter().collect());
    let external_analyzers = args.analyzers.selected();
    let mut reports = args.analyzers.load(&root)?;
    let mut issues = vec![];
    for file in paths {
        issues.extend(reports.take(&file).into_iter().map(diagnostic));
    }
    ensure!(
        reports.is_empty(),
        "diagnostic references a missing, excluded or symlinked file"
    );
    let (modules, graph) = review(&files, &config, &spec.budgets, &changed, &mut issues);
    let impact = changed.map(|set| graph.affected(set));
    let spec_text = serde_json::to_string(&spec)?;
    let snapshot_id = fingerprint(
        [
            spec_text.as_str(),
            args.sandbox_image.as_deref().unwrap_or_default(),
            &serde_json::to_string(&config.disabled_rules)?,
        ]
        .into_iter()
        .chain(files.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()])),
    );
    let (checks, mut requirements) = execute::run(&spec, &files, runner.as_ref(), &mut issues)?;
    if runner.is_some() {
        let (current, origin) = load()?;
        ensure!(
            contract == origin
                && serde_json::to_string(&current)? == spec_text
                && sources::config(&root)?.disabled_rules == config.disabled_rules
                && snapshot(&root, &sources::inventory(&root)?, has_journeys)? == files,
            "inputs changed during audit, rerun on a stable checkout"
        );
    }
    if let Some(changes) = &impact {
        for journey in requirements.iter_mut().flat_map(|r| &mut r.journeys) {
            if let Some(files) = &journey.loaded_assets {
                journey.changed_assets = Some(
                    files
                        .iter()
                        .filter(|file| changes.changed.binary_search(file).is_ok())
                        .cloned()
                        .collect(),
                );
            }
        }
    }
    if checks
        .iter()
        .any(|c| c.name == "test" && c.status == Status::Passed)
    {
        for req in &requirements {
            for (index, case) in req.cases.iter().enumerate() {
                if case.status != Status::Failed || case.samples == 0 {
                    continue;
                }
                let affected = graph.affected(BTreeSet::from([case.module.clone()]));
                let action = match affected.tests.first() {
                    Some(path) => format!(
                        "Add a regression test for {} in {path} or another test of this behavior.",
                        case.export
                    ),
                    None => format!(
                        "Add a regression test for {} using this example.",
                        case.export
                    ),
                };
                issues.push(Issue {
                    priority: Priority::Blocker,
                    rule: "testing.missed-case".into(),
                    file: case.module.clone(),
                    line: 1,
                    title: "Project tests passed despite a failed example".into(),
                    evidence: format!("{} example {} failed. {}", req.id, index + 1, case.evidence),
                    action,
                });
            }
        }
    }
    issues.sort_by(|a, b| {
        (&a.priority, &a.file, a.line, &a.rule).cmp(&(&b.priority, &b.file, b.line, &b.rule))
    });
    let count = |status| requirements.iter().filter(|r| r.status == status).count();
    let test_files = modules.iter().filter(|m| m.test).count();
    let summary = Summary {
        source_files: modules.len() - test_files,
        browser_assets: has_journeys
            .then(|| files.keys().filter(|path| browser::available(path)).count()),
        test_files,
        passed: count(Status::Passed),
        failed: count(Status::Failed),
        unverified: count(Status::Unverified),
        blockers: issues
            .iter()
            .filter(|i| i.priority == Priority::Blocker)
            .count(),
    };
    let overall = Status::combine(
        requirements
            .iter()
            .map(|r| r.status)
            .chain(checks.iter().map(|c| c.status)),
    );
    let (verdict, code) = if summary.blockers > 0 || overall == Status::Failed {
        ("failed", 1)
    } else if overall == Status::Unverified || requirements.is_empty() {
        ("incomplete", 2)
    } else {
        ("passed", 0)
    };
    let project = root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let report = Audit {
        version: 1,
        project,
        snapshot_id,
        runtime: spec.runtime,
        image: args.sandbox_image,
        contract,
        external_analyzers,
        verdict,
        summary,
        requirements,
        checks,
        modules,
        issues,
        impact,
    };
    render::print(&report, args.format)?;
    Ok(ExitCode::from(code))
}
