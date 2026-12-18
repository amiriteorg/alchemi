mod api;
pub(crate) mod arena;
mod browser;
pub mod challenge;
pub mod change;
mod checklist;
pub mod compare;
mod edits;
mod execute;
pub mod explore;
use alchemi_graph::imports as graph;
mod invariant;
mod parallel;
mod render;
pub mod repair;
mod scaling;
mod spec;
pub mod strengthen;
mod suggestions;
mod suite;
mod table;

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
    /// Require every Markdown checklist item and run its additional examples.
    #[arg(long)]
    checklist: Option<PathBuf>,
    #[command(flatten)]
    documents: spec::Documents,
    /// Extract claims from this Markdown brief instead of the repository contract.
    #[arg(long, conflicts_with_all = ["checklist","examples","promises"])]
    brief: Option<PathBuf>,
    /// Print an editable JSON contract from the examples, checklist, brief or README and stop.
    #[arg(long,conflicts_with_all=["sandbox_image","docker_socket","diff","format","Analyzers","Reviews","Local"])]
    draft: bool,
    /// Print a private contract with tables and invariants converted to literal cases. No execution.
    #[arg(long,conflicts_with_all=["draft","brief","checklist","examples","promises","sandbox_image","docker_socket","diff","format","Analyzers","Reviews","Local"])]
    #[arg(visible_alias = "expand-tables")]
    expand_cases: bool,
    /// Include changed files and affected tests without narrowing the audit.
    #[arg(long)]
    diff: Option<String>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Full immutable ID of a local Node or Python image. Enables isolated execution.
    #[arg(long, requires = "docker_socket")]
    sandbox_image: Option<String>,
    #[arg(long, requires = "sandbox_image", visible_alias = "sandbox-endpoint")]
    docker_socket: Option<PathBuf>,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
    /// List eligible GitHub suggestion IDs without applying them.
    #[arg(long, requires="github_reviews",conflicts_with_all=["draft","expand_cases"])]
    suggestions: bool,
    #[command(flatten)]
    analyzers: Analyzers,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    Html,
}

#[derive(Clone, Copy, Default)]
struct Selection {
    browser: bool,
    swift: bool,
    build: bool,
    python_roots: bool,
}

impl Selection {
    fn separate_metadata(files: &mut Files, browser: bool) -> Files {
        let execution = Self {
            browser,
            ..Self::default()
        };
        let adapter = WebSyntax::default();
        files
            .extract_if(.., |path, _| !execution.includes(&adapter, path))
            .collect()
    }

    fn includes(self, adapter: &WebSyntax, path: &str) -> bool {
        if alchemi_graph::build::xcodegen(path) {
            return self.build && self.swift;
        }
        (self.browser && browser::asset(path))
            || adapter.supports(path)
            || path.ends_with(".py")
            || matches!(path, "package.json" | "tsconfig.json")
            || self.swift && path.ends_with(".swift")
            || self.python_roots && alchemi_graph::build::python_manifest(path)
            || self.build && (path.ends_with(".rs") || alchemi_graph::build::metadata(path))
    }
}

fn snapshot(root: &Path, paths: &[String], browser: bool) -> Result<Files> {
    selected_snapshot(
        root,
        paths,
        Selection {
            browser,
            ..Default::default()
        },
    )
}

fn selected_snapshot(root: &Path, paths: &[String], selection: Selection) -> Result<Files> {
    let adapter = WebSyntax::default();
    let mut files = Files::new();
    let mut size = 0;
    for path in paths {
        if !selection.includes(&adapter, path) {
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
        dependency: f.dependency,
        end_line: (f.rule_id.starts_with("sarif.") || f.rule_id.starts_with("github."))
            .then_some(f.location.end_line),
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
    python: bool,
    changed: &Option<BTreeSet<String>>,
    mut unresolved: Option<&mut change::Imports>,
    issues: &mut Vec<Issue>,
) -> (Vec<Module>, graph::Graph) {
    let adapter = WebSyntax::default();
    let mut modules = vec![];
    let known = files
        .keys()
        .chain(changed.iter().flatten())
        .filter(|p| {
            adapter.supports(p)
                || (python && p.ends_with(".py"))
                || (unresolved.is_some() && p.ends_with(".rs"))
        })
        .cloned()
        .collect();
    for file in &config.disabled_rules {
        issues.push(Issue {
            dependency: None,
            end_line: None,
            priority: Priority::Review,
            file: ".alchemi.toml".into(),
            line: 1,
            rule: "policy.disabled".into(),
            title: "A scan rule is disabled".into(),
            evidence: file.clone(),
            action: "Confirm this exception with the project owner.".into(),
        });
    }
    let files: Vec<_> = files.iter().collect();
    let build = unresolved.as_deref().map(|imports| &imports.build);
    let batches = parallel::ordered(&files, parallel::workers(&files), |chunk| {
        review_chunk(chunk, config, budgets, python, &known, build)
    });
    for (batch, findings, missing) in batches {
        modules.extend(batch);
        issues.extend(findings);
        if let Some(imports) = unresolved.as_deref_mut() {
            imports.missing.merge(missing);
        }
    }
    let graph = graph::Graph::new(&mut modules, python);
    for module in &modules {
        if module.reached_by_test == Some(false) {
            issues.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                file: module.file.clone(),
                line: 1,
                rule: "testing.no-import".into(),
                title: "No test import path found".into(),
                evidence: "No recognized test reaches this module through resolved local imports."
                    .into(),
                action: "Check for indirect coverage or add a test of the public interface.".into(),
            });
        }
    }
    (modules, graph)
}

fn review_chunk(
    files: &[(&String, &String)],
    config: &Config,
    budgets: &Budgets,
    python: bool,
    known: &BTreeSet<String>,
    build: Option<&alchemi_graph::build::Build>,
) -> (Vec<Module>, Vec<Issue>, change::Missing) {
    let mut adapter = WebSyntax::default();
    let mut py = alchemi_adapters::python::PythonSyntax::default();
    let mut rust = alchemi_adapters::index::Indexer::default();
    let mut modules = Vec::with_capacity(files.len());
    let mut issues = Vec::new();
    let mut missing = change::Missing::default();
    for &(file, text) in files {
        if file.ends_with(".json")
            || file.ends_with(".swift")
            || alchemi_graph::build::metadata(file)
            || browser::asset(file)
        {
            continue;
        }
        // Static test hints cannot grant a new size or complexity exception.
        let test = graph::test_path(file);
        let mut module = Module {
            file: file.clone(),
            test: graph::test_candidate(file),
            bytes: text.len(),
            functions: 0,
            imports: vec![],
            reached_by_test: None,
        };
        if file.ends_with(".rs") {
            if let Some(build) = build {
                match rust.review_rust(file, text) {
                    Ok((facts, warnings)) => {
                        issues.extend(warnings);
                        for i in facts.imports {
                            if let Some(target) =
                                missing.resolve(build, file, &i.name, i.line, known)
                            {
                                module.imports.push(target);
                            }
                        }
                        module.imports.sort();
                        module.imports.dedup();
                    }
                    Err(_) => issues.push(Issue {
                        dependency: None,
                        end_line: None,
                        priority: Priority::Blocker,
                        file: file.clone(),
                        line: 1,
                        rule: "syntax.parse".into(),
                        title: "Rust dependencies could not be parsed".into(),
                        evidence: "Invalid or unsupported Rust syntax.".into(),
                        action: "Check this file with the project compiler.".into(),
                    }),
                }
            }
            modules.push(module);
            continue;
        }
        if !test
            && let Some(max) = budgets.max_module_bytes
            && text.len() > max
        {
            issues.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Blocker,
                file: file.clone(),
                line: 1,
                rule: "budget.module-bytes".into(),
                title: "Module exceeds the source size budget".into(),
                evidence: format!("{} bytes against a limit of {max}.", text.len()),
                action: "Split independent responsibilities or remove unused code.".into(),
            });
        }
        let python_file = python && file.ends_with(".py");
        if adapter.supports(file) || python_file {
            let limit = if test {
                None
            } else {
                budgets.max_function_lines
            };
            let result = if python_file {
                py.review(file, text, limit)
            } else {
                adapter.review_with_build(file, text, config, limit, build)
            };
            match result {
                Ok(result) => {
                    module.functions = result.functions;
                    for (import, line) in result.imports.iter().zip(result.import_lines) {
                        let target = if let Some(build) = build {
                            missing.resolve(build, file, import, line, known)
                        } else if python_file {
                            graph::resolve_python(file, import, known)
                        } else {
                            graph::resolve(file, import, known)
                        };
                        if let Some(target) = target {
                            module.imports.push(target);
                        }
                    }
                    module.imports.sort();
                    module.imports.dedup();
                    issues.extend(result.issues);
                    issues.extend(result.findings.into_iter().map(diagnostic));
                }
                Err(_) => issues.push(Issue {
                    dependency: None,
                    end_line: None,
                    priority: Priority::Blocker,
                    file: file.clone(),
                    line: 1,
                    rule: "syntax.parse".into(),
                    title: "Source could not be parsed".into(),
                    evidence: if python_file {
                        "Invalid or unsupported Python syntax."
                    } else {
                        "Invalid or unsupported web syntax."
                    }
                    .into(),
                    action: "Check this file with the project compiler.".into(),
                }),
            }
        }
        modules.push(module);
    }
    (modules, issues, missing)
}

struct Project {
    root: PathBuf,
    spec: spec::Contract,
    contract: &'static str,
    config: Config,
    runner: Option<Runner>,
    spec_path: Option<PathBuf>,
    brief_path: Option<PathBuf>,
    documents: spec::Documents,
    examples: Option<Examples>,
    openapi: Option<alchemi_core::api::OpenApi>,
    checklist_path: Option<PathBuf>,
    checklist: Option<Checklist>,
}

fn validate_spec_path(root: &Path, path: Option<&Path>) -> Result<()> {
    if let Some(path) = path
        && let Ok(relative) = path.canonicalize()?.strip_prefix(root)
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
    Ok(())
}

impl Project {
    fn has_journeys(&self) -> bool {
        self.spec
            .requirements
            .iter()
            .any(|r| !r.journeys.is_empty())
    }

    fn snapshot_id(&self, files: &Files) -> Result<String> {
        let spec = &self.spec;
        let config = &self.config;
        let spec_text = serde_json::to_string(spec)?;
        // Identical merged cases can have different sources. Include the
        // original checklist digest and links only when explicitly selected.
        let trace = self
            .checklist
            .as_ref()
            .map(|list| serde_json::to_string(&(self.contract, list)))
            .transpose()?;
        let docs = self
            .examples
            .as_ref()
            .map(|examples| serde_json::to_string(&(self.contract, examples)))
            .transpose()?;
        let snapshot_id = fingerprint(
            [
                spec_text.as_str(),
                self.runner
                    .as_ref()
                    .map(|r| r.identity.as_str())
                    .unwrap_or_default(),
                &serde_json::to_string(&config.disabled_rules)?,
            ]
            .into_iter()
            .chain(config.guard_identity().as_deref())
            .chain(config.jest_identity().as_deref())
            .chain(trace.as_deref())
            .chain(docs.as_deref())
            .chain(self.openapi.as_ref().map(|api| api.id.as_str()))
            .chain(files.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()])),
        );
        Ok(snapshot_id)
    }

    fn check_fresh(&self, original: &Files) -> Result<()> {
        let spec::Loaded {
            spec: current,
            contract: origin,
            checklist,
            examples,
            openapi,
        } = spec::load(
            &self.root,
            self.spec_path.as_deref(),
            self.brief_path.as_deref(),
            self.checklist_path.as_deref(),
            &self.documents,
            false,
        )?;
        ensure!(
            origin == self.contract
                && checklist == self.checklist
                && examples == self.examples
                && openapi == self.openapi
                && serde_json::to_string(&current)? == serde_json::to_string(&self.spec)?
                && sources::config(&self.root)?.same_policy(&self.config)
                && snapshot(
                    &self.root,
                    &sources::inventory(&self.root)?,
                    self.has_journeys()
                )? == *original,
            "inputs changed during audit, rerun on a stable checkout"
        );
        Ok(())
    }

    fn evaluate(
        &self,
        files: &Files,
        changed: Option<BTreeSet<String>>,
        mut issues: Vec<Issue>,
        external_analyzers: Vec<&'static str>,
    ) -> Result<Audit> {
        let root = &self.root;
        let spec = &self.spec;
        let has_journeys = self.has_journeys();
        let snapshot_id = self.snapshot_id(files)?;
        let mut pinned = self
            .runner
            .as_ref()
            .and_then(|r| r.workspace.as_ref())
            .map(change::Imports::pinned);
        let (modules, graph) = review(
            files,
            &self.config,
            &spec.budgets,
            spec.runtime == Runtime::Python,
            &changed,
            pinned.as_mut(),
            &mut issues,
        );
        if spec.runtime == Runtime::Python
            && spec.python_tests.is_none()
            && let Some(module) = modules.iter().find(|m| m.test && m.file.ends_with(".py"))
        {
            issues.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                rule:"testing.python-not-selected".into(),
                file:module.file.clone(),
                line:1,
                title:"Python test files found without a selected test framework".into(),
                evidence:"Only acceptance examples are configured for execution.".into(),
                action:"Select unittest or pytest in the contract's pythonTests field to check the project suite.".into(),
            });
        }
        let impact = changed.map(|set| graph.affected(set));
        let (checks, mut requirements) =
            execute::run(spec, files, self.runner.as_ref(), &mut issues)?;
        // The output may include numeric differences for ordinary cases. Keep
        // checklist answers out of every report, including missed-case findings.
        if let Some(list) = &self.checklist {
            for entry in &list.entries {
                let claim = requirements
                    .iter_mut()
                    .find(|r| r.id == entry.requirement_id)
                    .context("missing checklist target")?;
                for case in claim.cases.iter_mut().rev().take(entry.example_lines.len()) {
                    if case.output_mismatch {
                        case.evidence = "Returned JSON differs from the checklist example.".into();
                    }
                }
            }
        }
        if let Some(docs) = &self.examples {
            for entry in &docs.entries {
                let claim = requirements
                    .iter_mut()
                    .find(|r| r.id == entry.requirement_id)
                    .context("missing documentation example")?;
                for (case, line) in claim.cases.iter_mut().zip(&entry.example_lines) {
                    if case.output_mismatch && case.error_check.is_some() {
                        case.evidence
                            .push_str(&format!(" See documentation line {line}."));
                    } else if case.output_mismatch {
                        case.evidence = format!(
                            "Returned JSON differs from the documented result on line {line}."
                        );
                    }
                }
            }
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
        let passed_tests = alchemi_core::audit::Check::agreed_test(&checks)
            .is_some_and(|c| c.status == Status::Passed);
        for req in &requirements {
            for (i, scenario) in req.api.iter().enumerate() {
                if scenario.status != Status::Failed {
                    continue;
                }
                let missed = passed_tests && scenario.steps.iter().any(|s| s.witnessed());
                let failures = scenario
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.status == Status::Failed)
                    .map(|(n, s)| {
                        format!(
                            "step {} {} ({})",
                            n + 1,
                            s.method.label(),
                            s.mismatches.join(", ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let (rule, title) = if missed {
                    (
                        "testing.missed-api",
                        "Project tests passed despite a failed API scenario",
                    )
                } else {
                    ("api.response", "API response differed from the contract")
                };
                issues.push(Issue {
                    dependency: None,
                    end_line: None,
                    priority: Priority::Blocker,
                    rule: rule.into(),
                    file: scenario.module.clone(),
                    line: 1,
                    title: title.into(),
                    evidence: format!("{} API {} · {failures}", req.id, i+1),
                    action: "Replay the requests in order and assert each response in an integration test.".into(),
                });
            }
            for (index, case) in req.cases.iter().enumerate() {
                if let Some(scale) = &case.scaling
                    && scale.timing_failure()
                {
                    let measured = scale
                        .runs
                        .iter()
                        .map(|r| {
                            format!("{:.2}× growth, {:.3} ms p95", r.growth, r.levels[2].p95_ms)
                        })
                        .collect::<Vec<_>>()
                        .join(" / ");
                    issues.push(Issue {
                        dependency: None,
                        end_line: None,
                        priority: Priority::Blocker,
                        rule: "performance.scaling".into(),
                        file: case.module.clone(),
                        line: 1,
                        title: "Workload exceeded its performance budget twice".into(),
                        evidence: format!(
                            "{} example {} · {} to {} items · {measured}",
                            req.id,
                            index + 1,
                            scale.sizes[0],
                            scale.sizes[2]
                        ),
                        action: scale.evidence(),
                    });
                }
                if passed_tests && (case.output_mismatch || case.mutated()) {
                    let affected = graph.affected(BTreeSet::from([case.module.clone()]));
                    let action = if let Some(check) = &case.error_check
                        && !case.mutated()
                    {
                        format!(
                            "Add a regression test that calls {} with this invalid input and requires {}.",
                            case.export,
                            check.expected.label()
                        )
                    } else if case.mutated() {
                        format!(
                            "Save a copy of the arguments before calling {}. Assert that they are unchanged after the call.",
                            case.export
                        )
                    } else {
                        match affected.tests.first() {
                            Some(path) => format!(
                                "Add a regression test for {} in {path} or another test of this behavior.",
                                case.export
                            ),
                            None => format!(
                                "Add a regression test for {} using this example.",
                                case.export
                            ),
                        }
                    };
                    issues.push(Issue {
                        dependency: None,
                        end_line: None,
                        priority: Priority::Blocker,
                        rule: "testing.missed-case".into(),
                        file: case.module.clone(),
                        line: 1,
                        title: "Project tests passed despite a failed example".into(),
                        evidence: format!(
                            "{} example {} failed. {}",
                            req.id,
                            index + 1,
                            case.evidence
                        ),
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
        let verdict = if summary.blockers > 0 || overall == Status::Failed {
            "failed"
        } else if overall == Status::Unverified || requirements.is_empty() {
            "incomplete"
        } else {
            "passed"
        };
        let project = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Audit {
            version: 1,
            project,
            snapshot_id,
            runtime: spec.runtime,
            image: self.runner.as_ref().map(|r| r.image.clone()),
            contract: self.contract,
            checklist: self.checklist.clone(),
            examples: self.examples.clone(),
            openapi: self.openapi.clone(),
            review_inputs: None,
            snyk_inputs: None,
            external_analyzers,
            verdict,
            summary,
            requirements,
            checks,
            modules,
            issues,
            impact,
        })
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize().context("cannot open audit root")?;
    ensure!(root.is_dir(), "audit path must be a directory");
    let spec::Loaded {
        spec,
        contract,
        checklist,
        examples,
        openapi,
    } = spec::load(
        &root,
        args.spec.as_deref(),
        args.brief.as_deref(),
        args.checklist.as_deref(),
        &args.documents,
        args.draft,
    )?;
    validate_spec_path(&root, args.spec.as_deref())?;
    if args.expand_cases {
        return table::export(spec);
    }
    if args.draft {
        println!("{}", serde_json::to_string_pretty(&spec)?);
        return Ok(ExitCode::SUCCESS);
    }
    let runner = args
        .sandbox_image
        .clone()
        .zip(args.docker_socket)
        .map(|(image, socket)| Runner::new(image, socket, args.sandbox_backend.unwrap_or_default()))
        .transpose()?;
    let project = Project {
        config: sources::config(&root)?,
        root,
        spec,
        contract,
        runner,
        spec_path: args.spec,
        documents: args.documents,
        examples,
        openapi,
        checklist_path: args.checklist,
        checklist,
        brief_path: args.brief,
    };
    let root = &project.root;
    let paths = sources::inventory(root)?;
    let files = snapshot(root, &paths, project.has_journeys())?;
    let changed = args
        .diff
        .as_deref()
        .map(|base| sources::changed(root, base))
        .transpose()?
        .map(|paths| paths.into_iter().collect());
    let external_analyzers = args.analyzers.selected();
    let crate::analyzers::Loaded {
        local,
        mut reports,
        reviews: inputs,
        dependencies,
    } = args.analyzers.load(root, args.suggestions)?;
    let previews = reports
        .suggestions
        .take()
        .map(|items| suggestions::previews(&files, items))
        .transpose()?;
    let mut issues = vec![];
    for file in paths {
        issues.extend(reports.take(&file).into_iter().map(diagnostic));
    }
    ensure!(
        reports.is_empty(),
        "diagnostic references a missing, excluded or symlinked file"
    );
    let mut report = project.evaluate(&files, changed, issues, external_analyzers)?;
    if project.runner.is_some()
        || local.active()
        || args.suggestions
        || project.openapi.is_some()
        || inputs.as_ref().is_some_and(|i| i.sarif_integrity.is_some())
    {
        project.check_fresh(&files)?;
    }
    args.analyzers.reviews.check_imports(root, &inputs)?;
    args.analyzers.check_dependencies(root, &dependencies)?;
    local.check(root)?;
    report.snyk_inputs = dependencies;
    report.review_inputs = inputs.map(|mut input| {
        input.suggestions = previews;
        input.group(&report.issues);
        input
    });
    let code = match report.verdict {
        "passed" => 0,
        "failed" => 1,
        _ => 2,
    };
    render::print(&report, args.format)?;
    Ok(ExitCode::from(code))
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn contract_review_reads_only_python_manifests_beyond_execution_inputs() {
        let adapter = WebSyntax::default();
        for browser in [true, false] {
            let selection = Selection {
                browser,
                python_roots: true,
                ..Default::default()
            };
            let mut files: Files = [
                "pyproject.toml",
                "pkg/pyproject.toml",
                "pkg/badpyproject.toml",
                "index.html",
                "pkg/main.py",
                "pkg/package.json",
                "Cargo.toml",
                "src/main.rs",
                "tsconfig.json",
                "package.json",
                "project.yml",
            ]
            .into_iter()
            .filter(|p| selection.includes(&adapter, p))
            .map(|p| (p.to_owned(), String::new()))
            .collect();
            let metadata = Selection::separate_metadata(&mut files, browser);
            assert_eq!(
                metadata.into_keys().collect::<Vec<_>>(),
                ["pkg/pyproject.toml", "pyproject.toml"]
            );
            assert_eq!(files.remove("index.html").is_some(), browser);
            assert_eq!(
                files.into_keys().collect::<Vec<_>>(),
                ["package.json", "pkg/main.py", "tsconfig.json"]
            );
        }
    }

    #[test]
    fn static_graph_inputs_do_not_expand_runtime_snapshots() {
        let adapter = WebSyntax::default();
        for path in [
            "pkg/src/main.rs",
            "Cargo.toml",
            "pkg/Cargo.toml",
            "pyproject.toml",
            "pkg/pyproject.toml",
            "pkg/tsconfig.json",
            "pkg/package.json",
        ] {
            assert!(
                Selection {
                    build: true,
                    ..Selection::default()
                }
                .includes(&adapter, path)
            );
            for browser in [true, false] {
                assert!(
                    !Selection {
                        browser,
                        ..Selection::default()
                    }
                    .includes(&adapter, path)
                );
            }
        }
        for path in ["project.yml", "apple/project.yaml"] {
            for browser in [false, true] {
                for swift in [false, true] {
                    for build in [false, true] {
                        assert_eq!(
                            Selection {
                                browser,
                                swift,
                                build,
                                ..Default::default()
                            }
                            .includes(&adapter, path),
                            swift && build
                        );
                    }
                }
            }
        }
        assert!(Selection::default().includes(&adapter, "tsconfig.json"));
    }
}
