//! First-party review of two in-memory snapshots. No external review service.
mod base;
pub mod bisect;
pub mod ci;
pub mod command_test;
pub mod fix;
pub mod gate;
mod identity;
pub mod inventory;
mod lines;
pub mod page;
pub mod quality;
pub mod quarantine;
mod replay;
pub mod run_tests;
pub mod rust_test;
mod tools;
pub mod trace;
pub mod triage;
pub(super) mod trial;
pub mod workspace;

use super::{Files, Format, Project, Selection, graph, render, spec, syntax, validate_spec_path};
use crate::{sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{
    Config,
    audit::{Budgets, Impact, Issue, Priority, Status},
    fingerprint,
    repair::Run,
    review::{Comparison, Report},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Local commit to compare against.
    #[arg(long, default_value = "HEAD")]
    base: String,
    /// Read the candidate from this local commit instead of the working tree.
    #[arg(long)]
    head: Option<String>,
    /// Compare from the unique common ancestor of --base and --head.
    #[arg(long, requires = "head")]
    merge_base: bool,
    #[command(flatten)]
    scope: base::Scope,
    #[command(flatten)]
    runtime: Runtime,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

#[derive(clap::Args, Default)]
pub(crate) struct Runtime {
    /// Also run both snapshots against this independent JSON contract.
    #[arg(long,requires_all=["sandbox_image","docker_socket"])]
    spec: Option<PathBuf>,
    #[arg(long, requires = "spec")]
    sandbox_image: Option<String>,
    #[arg(long, requires = "spec", visible_alias = "sandbox-endpoint")]
    docker_socket: Option<PathBuf>,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
}

// Keep unresolved targets private. Match by importer and literal specifier
// before emitting generic diagnostics, so two different typos cannot cancel.
#[derive(Default)]
pub(super) struct Imports {
    pub(super) missing: Missing,
    pub(super) build: alchemi_graph::build::Build,
}

impl Imports {
    pub(super) fn pinned(files: &Files) -> Self {
        Self {
            build: alchemi_graph::build::Build::from_workspace(files),
            ..Default::default()
        }
    }

    fn new(files: &Files, full_build: bool, workspace: Option<&Files>) -> Result<Self> {
        let build = if full_build {
            alchemi_graph::build::Build::from_sources(files).map_err(anyhow::Error::msg)?
        } else {
            alchemi_graph::build::Build::for_contract(files, workspace)
        };
        Ok(Self {
            build,
            ..Default::default()
        })
    }

    fn introduced(
        self,
        prior: &Imports,
        known: &BTreeSet<String>,
        excluded: &BTreeSet<String>,
        findings: &mut Vec<Issue>,
    ) {
        let web = WebSyntax::default();
        for (key, lines) in self.missing.0 {
            let count = prior.missing.0.get(&key).map_or(0, Vec::len);
            let (file, import) = key;
            let old = prior.build.resolve(&file, &import, known);
            for line in lines.into_iter().skip(count) {
                if let Some(old) = &old {
                    findings.push(missing(&file, line, old));
                } else if web.supports(&file)
                    && import.starts_with('.')
                    && self.build.resolve(&file, &import, excluded).is_none()
                    && !import.contains(['?', '#', '\\'])
                    && (std::path::Path::new(&import).extension().is_none()
                        || web.supports(&import))
                {
                    findings.push(Issue {
                        dependency: None,
                        end_line: None,
                        priority: Priority::Review,
                        rule: "change.unresolved-import".into(),
                        file: file.clone(),
                        line,
                        title: "New relative import has no local target".into(),
                        evidence: "No matching source or index module was found.".into(),
                        action: "Check the path and filename case or confirm that the build generates the module.".into(),
                    });
                }
            }
        }
    }
}

#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Missing(BTreeMap<(String, String), Vec<usize>>);

impl Missing {
    pub(super) fn merge(&mut self, batch: Self) {
        // Each importer belongs to exactly one path range.
        self.0.extend(batch.0);
    }

    pub(super) fn resolve(
        &mut self,
        build: &alchemi_graph::build::Build,
        file: &str,
        import: &str,
        line: usize,
        known: &BTreeSet<String>,
    ) -> Option<String> {
        let target = build.resolve(file, import, known);
        if target.is_none() {
            self.0
                .entry((file.into(), import.into()))
                .or_default()
                .push(line);
        }
        target
    }
}

fn missing(file: &str, line: usize, old: &str) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Blocker,
        rule: "change.missing-module".into(),
        file: file.into(),
        line,
        title: "An import lost its local module".into(),
        evidence: format!(
            "This import resolved to {old} in the base tree and has no current local target."
        ),
        action: "Restore the module or update this import and run its dependent tests.".into(),
    }
}

fn identity(files: &Files) -> String {
    fingerprint(files.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()]))
}

fn union(a: Vec<String>, b: Vec<String>) -> Vec<String> {
    a.into_iter()
        .chain(b)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Positions of the new findings, how many already existed and how many earlier
/// ones are gone. An oversized module that grew counts as new, since this
/// change made it worse.
fn additions(
    before: &[Issue],
    after: &[Issue],
    old: &Files,
    new: &Files,
) -> (Vec<usize>, usize, usize) {
    let pairs = identity::pair(before, after, old, new);
    let resolved = before.len() - pairs.iter().flatten().count();
    let fresh: Vec<_> = (0..after.len())
        .filter(|&i| pairs[i].is_none_or(|(_, change)| change == identity::Change::Grown))
        .collect();
    let existing = after.len() - fresh.len();
    (fresh, existing, resolved)
}

fn removed_exports(before: &Files, after: &Files, changed: &[String], issues: &mut Vec<Issue>) {
    let mut web = WebSyntax::default();
    let mut py = alchemi_adapters::python::PythonSyntax::default();
    for file in changed.iter().filter(|p| !graph::test_path(p)) {
        let Some(old) = before.get(file) else {
            continue;
        };
        let mut surface = |text: &str| {
            if file.ends_with(".py") {
                py.surface(text)
            } else {
                web.surface(file, text)
            }
        };
        let Ok(prior) = surface(old) else { continue };
        let Ok(current) = surface(after.get(file).map_or("", String::as_str)) else {
            continue;
        };
        for (name, line) in prior.0 {
            if !current.0.contains_key(&name) {
                issues.push(Issue {
                    dependency: None,
                    end_line: None,
                    priority: Priority::Review,
                    rule: "change.removed-export".into(),
                    file: file.clone(),
                    line,
                    title: "A public declaration disappeared".into(),
                    evidence: "This public name from the base tree is no longer declared here."
                        .into(),
                    action: "Check consumers and re-exports before removing the old name.".into(),
                });
            }
        }
    }
}

#[derive(Default)]
struct StaticOptions<'a> {
    build: bool,
    workspace: Option<&'a Files>,
    growth: Option<&'a mut ci::Growth>,
    /// Supported files the operator left out. They exist but were not read.
    excluded: BTreeSet<String>,
}

// A generator may store its first JS declaration as "const id = @@KEY@@;".
// For a migration to JS, parse that single base value as an opaque identifier.
// Never render input, recover the head, or change the source used for hashes,
// local policy, budgets or executed checks.
fn template_base(source: &str) -> Option<String> {
    let mut body = source.trim_start();
    while body.starts_with("//") {
        body = body.split_once('\n')?.1.trim_start();
    }
    let line = body.lines().next()?.trim_end();
    let (binding, marker) = line
        .strip_prefix("const ")?
        .strip_suffix(';')?
        .split_once(" = ")?;
    let key = marker.strip_prefix("@@")?.strip_suffix("@@")?;
    if binding.is_empty()
        || !binding
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !key.starts_with(|c: char| c.is_ascii_uppercase())
        || !key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let start = source.len() - body.len() + line.len() - marker.len() - 1;
    let mut parsed = source.to_owned();
    parsed.replace_range(start..start + marker.len(), &marker.replace('@', "_"));
    Some(parsed)
}

/// A comparison with the head's whole inventory, for callers that follow
/// findings across commits. `fresh` lists the reported ones in report order.
struct Delta {
    report: Report,
    issues: Vec<Issue>,
    fresh: Vec<usize>,
    graph: graph::Graph,
}

fn compare(
    base_commit: String,
    before: &Files,
    after: &Files,
    budgets: &Budgets,
    policy: &mut base::Policy,
    options: StaticOptions<'_>,
) -> Result<Report> {
    Ok(delta(base_commit, before, after, budgets, policy, options)?.report)
}

fn delta(
    base_commit: String,
    before: &Files,
    after: &Files,
    budgets: &Budgets,
    policy: &mut base::Policy,
    options: StaticOptions<'_>,
) -> Result<Delta> {
    let StaticOptions {
        build,
        workspace,
        growth,
        excluded,
    } = options;
    let changed: BTreeSet<_> = before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .cloned()
        .collect();
    let mut old = vec![];
    let mut new = vec![];
    let base::Policy { rules, config } = policy;
    let mut prior = Imports::new(before, build, None)?;
    let mut imports = Imports::new(after, build, workspace)?;
    let mut syntax_base = std::borrow::Cow::Borrowed(before);
    for path in &changed {
        if path.ends_with(".js")
            && after.contains_key(path)
            && let Some(parsed) = before.get(path).and_then(|text| template_base(text))
        {
            syntax_base.to_mut().insert(path.clone(), parsed);
        }
    }
    let shared_workspace = workspace.is_none()
        && !changed
            .iter()
            .any(|path| path.rsplit('/').next() == Some("package.json"));
    let ((modules, left), (candidate, right)) = syntax::paired(
        syntax::Side {
            files: &syntax_base,
            imports: &mut prior,
            issues: &mut old,
        },
        syntax::Side {
            files: after,
            imports: &mut imports,
            issues: &mut new,
        },
        config,
        budgets,
        shared_workspace,
    );
    if let Some(growth) = growth {
        growth.measure_reach(&modules, &candidate);
    }
    drop(candidate);
    let known = modules.into_iter().map(|m| m.file).collect();
    for (files, issues) in [(before, &mut old), (after, &mut new)] {
        for (file, source) in files {
            for finding in rules
                .local(file, source)
                .context("cannot apply base rules")?
            {
                // Keep shifted sites stable without cancelling a new caller in the same file.
                let id = finding.id.clone();
                let mut issue = super::diagnostic(finding);
                issue.evidence.push_str(&format!(" Site {id}"));
                issues.push(issue);
            }
        }
    }
    let unparsed = old
        .iter()
        .chain(&new)
        .filter(|i| i.rule == "syntax.parse")
        .map(|i| i.file.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    imports.introduced(&prior, &known, &excluded, &mut new);
    let a = left.affected_with_relinks(&right, changed.clone());
    let b = right.affected_with_relinks(&left, changed);
    let impact = Impact {
        changed: b.changed,
        tests: union(a.tests, b.tests),
        dependents: union(a.dependents, b.dependents),
    };
    for file in &impact.changed {
        if (graph::test_path(file) || graph::test_candidate(file)) && !after.contains_key(file) {
            new.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                rule: "change.removed-test".into(),
                file: file.clone(),
                line: 1,
                title: "A test file disappeared".into(),
                evidence: "The base tree contained this test file.".into(),
                action: "Confirm the scenarios moved or restore the missing coverage.".into(),
            });
        }
    }
    removed_exports(&syntax_base, after, &impact.changed, &mut new);
    let (mut fresh, existing, resolved) = additions(&old, &new, before, after);
    fresh.sort_by(|&a, &b| {
        let (a, b) = (&new[a], &new[b]);
        (&a.priority, &a.file, a.line, &a.rule).cmp(&(&b.priority, &b.file, b.line, &b.rule))
    });
    let findings = fresh.iter().map(|&i| new[i].clone()).collect();
    let report = Report {
        version: 1,
        base_commit,
        head_commit: None,
        target_commit: None,
        baseline_id: identity(before),
        snapshot_id: identity(after),
        behavior: Status::Unverified,
        verdict: "incomplete",
        impact,
        unparsed,
        excluded: vec![],
        findings,
        existing,
        resolved,
        missing_tools: BTreeMap::new(),
        workspace_sha256: None,
        comparison: None,
    };
    Ok(Delta {
        report,
        issues: new,
        fresh,
        graph: right,
    })
}

// Name the files behind an incomplete inventory, so an agent can act on it.
fn parsed(report: &Report) -> Result<()> {
    let n = report.unparsed.len();
    ensure!(
        n == 0,
        "incomplete static inventory, cannot parse {n} file(s), starting with {:?}",
        &report.unparsed[..n.min(20)]
    );
    Ok(())
}

fn print(r: &Report, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Html => return render::html(&mut out, include_str!("report.html"), r),
        Format::Json => serde_json::to_writer_pretty(&mut out, r)?,
        Format::Text => {
            writeln!(
                out,
                "Alchemi review  /  {}  /  base {}",
                r.verdict,
                &r.base_commit[..12]
            )?;
            if let Some(head) = &r.head_commit {
                writeln!(out, "Head  {head}")?;
            }
            if let Some(target) = &r.target_commit {
                writeln!(out, "Target  {target}")?;
            }
            writeln!(
                out,
                "{} changed inputs · {} new findings · {} existing · {} no longer seen",
                r.impact.changed.len(),
                r.findings.len(),
                r.existing,
                r.resolved
            )?;
            for skipped in &r.excluded {
                writeln!(
                    out,
                    "Not reviewed  {} (excluded by the operator, supported files: {})",
                    skipped.path, skipped.files
                )?;
            }
            for file in &r.unparsed {
                writeln!(out, "Incomplete syntax analysis  {file}")?;
            }
            for item in &r.findings {
                writeln!(
                    out,
                    "\n{} {}:{}  {}  {}\n  {}\n  {}",
                    if item.rule.starts_with("change.removed-") {
                        "Base"
                    } else {
                        "Current"
                    },
                    item.file,
                    item.line,
                    item.rule,
                    item.title,
                    item.evidence,
                    item.action
                )?;
            }
            for (name, paths) in [
                ("Changed", &r.impact.changed),
                ("Dependents", &r.impact.dependents),
                ("Affected tests", &r.impact.tests),
            ] {
                if !paths.is_empty() {
                    writeln!(out, "{name}  {}", paths.join(", "))?;
                }
            }
            if let Some(c) = &r.comparison {
                writeln!(out, "Behavior  {:?}", r.behavior)?;
                for (name, list) in [
                    ("Regressed", &c.regressions),
                    ("Fixed", &c.fixed),
                    ("Missing checks", &c.removed_checks),
                ] {
                    if !list.is_empty() {
                        writeln!(out, "{name}  {}", list.join(", "))?;
                    }
                }
                if let Some(replay) = &c.test_replay {
                    writeln!(out, "{}", replay.summary())?;
                    writeln!(out, "Test inputs  {}", replay.files.join(", "))?;
                }
                if c.suite_changed {
                    writeln!(
                        out,
                        "Collected test identities changed. Check for lost coverage."
                    )?;
                }
                for (k, v) in &c.current.outcomes {
                    writeln!(out, "  {k}  {v:?}")?;
                }
                for (k, v) in &c.current.checks {
                    writeln!(out, "  project {k}  {v:?}")?;
                }
            } else {
                writeln!(
                    out,
                    "Static review only. Behavior unverified. Supply --spec with a local sandbox to run both snapshots."
                )?;
            }
        }
    }
    writeln!(out)?;
    Ok(())
}

pub fn run(args: Args) -> Result<ExitCode> {
    let format = args.format;
    let (report, code, _) = evaluate(args, false, None, None, None)?;
    print(&report, format)?;
    Ok(ExitCode::from(code))
}

fn load_project(
    root: &std::path::Path,
    runtime: Runtime,
    committed: bool,
) -> Result<Option<Project>> {
    let mut project = None;
    if let Some(path) = runtime.spec {
        if committed {
            ensure!(
                !path.canonicalize()?.starts_with(root),
                "committed review requires a contract outside the checkout"
            );
        }
        validate_spec_path(root, Some(&path))?;
        let documents = spec::Documents::default();
        let loaded = spec::load(root, Some(&path), None, None, &documents, false)?;
        let runner = Runner::new(
            runtime.sandbox_image.context("missing image")?,
            runtime.docker_socket.context("missing socket")?,
            runtime.sandbox_backend.unwrap_or_default(),
        )?;
        project = Some(Project {
            root: root.to_owned(),
            spec: loaded.spec,
            contract: loaded.contract,
            config: if committed {
                Config::default()
            } else {
                sources::config(root)?
            },
            runner: Some(runner),
            spec_path: Some(path),
            brief_path: None,
            documents,
            examples: None,
            openapi: None,
            checklist_path: None,
            checklist: None,
        });
    }
    Ok(project)
}

fn review_selection(project: Option<&Project>, rules: &alchemi_compiler::Scanner) -> Selection {
    // Build metadata and Rust sources inform static review only. Never stage
    // these extra inputs in runtime, challenge or repair snapshots.
    Selection {
        browser: project.is_some_and(Project::has_journeys),
        swift: project.is_none() && rules.supports("file.swift"),
        build: project.is_none(),
        python_roots: project.is_some(),
    }
}

fn evaluate(
    args: Args,
    nightly: bool,
    workspace: Option<&std::path::Path>,
    gate: Option<&mut quarantine::Gate>,
    growth: Option<&mut ci::Growth>,
) -> Result<(Report, u8, Files)> {
    let scope = &args.scope;
    ensure!(
        args.runtime.spec.is_none() || scope.is_default(),
        "--exclude and --large-snapshot are for static reviews, remove --spec"
    );
    let root = args
        .path
        .canonicalize()
        .context("cannot open review root")?;
    let target = base::resolve(&root, &args.base)?;
    let resolve_head = || {
        args.head
            .as_deref()
            .map(|rev| base::resolve(&root, rev))
            .transpose()
    };
    let head = resolve_head()?;
    ensure!(
        !nightly || head.as_ref() == Some(&target),
        "nightly commit changed during resolution"
    );
    let id = if args.merge_base {
        base::merge_base(&root, &target, head.as_deref().context("missing head")?)?
    } else {
        target.clone()
    };
    let defaults = Budgets::default();
    let mut project = load_project(&root, args.runtime, head.is_some())?;
    let workspace_sha256 = if let Some(path) = workspace {
        ensure!(nightly, "workspace requires nightly review");
        Some(workspace::configure(
            project.as_mut().context("workspace requires a contract")?,
            &id,
            path,
        )?)
    } else {
        None
    };
    if gate.is_some() {
        let p = project.as_mut().context("quarantine requires a contract")?;
        p.runner
            .as_mut()
            .context("missing runner")?
            .capture_failure_ids = true;
    }
    let mut policy = base::policy(&root, &id)?;
    let selection = review_selection(project.as_ref(), &policy.rules);
    let (skipped, excluded) = scope.excluded(&root, &id, head.as_deref(), selection)?;
    let mut before = base::load_scoped(&root, &id, selection, scope)?;
    let mut after = match &head {
        Some(sha) => base::load_scoped(&root, sha, selection, scope)?,
        None => base::working_tree(&root, &before, selection, scope)?,
    };
    ensure!(
        !before.is_empty() || !after.is_empty(),
        "no supported review inputs"
    );
    let budgets = project.as_ref().map_or(&defaults, |p| &p.spec.budgets);
    // A nightly inventory includes existing findings. Runtime checks still
    // use real Git inputs for both independent runs of the pinned head.
    let mut report = if nightly {
        let mut inventory = compare(
            id,
            &Files::new(),
            &after,
            budgets,
            &mut policy,
            StaticOptions {
                build: selection.build,
                workspace: project
                    .as_ref()
                    .and_then(|p| p.runner.as_ref()?.workspace.as_ref()),
                excluded,
                ..Default::default()
            },
        )?;
        inventory.baseline_id = identity(&before);
        inventory
    } else {
        compare(
            id,
            &before,
            &after,
            budgets,
            &mut policy,
            StaticOptions {
                build: selection.build,
                growth,
                excluded,
                ..Default::default()
            },
        )?
    };
    report.excluded = skipped;
    report.head_commit = head;
    report.target_commit = args.merge_base.then(|| target.clone());
    if let Some(p) = project {
        // Only the ordinary audit selection may enter execution, replay or
        // proof IDs. Keep the rest for the working-tree freshness check.
        let base_metadata = Selection::separate_metadata(&mut before, selection.browser);
        let head_metadata = Selection::separate_metadata(&mut after, selection.browser);
        ensure!(
            !before.is_empty() || !after.is_empty(),
            "no supported review inputs"
        );
        let committed = report.head_commit.is_some();
        let check_inputs = || -> Result<()> {
            if committed {
                let loaded = spec::load(
                    &root,
                    p.spec_path.as_deref(),
                    None,
                    None,
                    &p.documents,
                    false,
                )?;
                if let Some(path) = workspace {
                    ensure!(
                        Some(alchemi_core::strengthen::digest(&sources::read(path)?))
                            == workspace_sha256,
                        "workspace plan changed during review"
                    );
                }
                ensure!(
                    serde_json::to_string(&loaded.spec)? == serde_json::to_string(&p.spec)?,
                    "contract changed during review"
                );
            } else {
                p.check_fresh(&after)?;
            }
            Ok(())
        };
        let evaluate = |files: &Files| -> Result<_> {
            let audit = p.evaluate(files, None, vec![], vec![])?;
            check_inputs()?;
            Ok(audit)
        };
        let original = Run::from_audit(&evaluate(&before)?);
        let audit = evaluate(&after)?;
        let current = Run::from_audit(&audit);
        report.baseline_id = original.snapshot_id.clone();
        report.snapshot_id = current.snapshot_id.clone();
        let pair = Comparison::new(p.runner.as_ref().unwrap().image.clone(), original, current);
        if nightly
            && p.spec.runtime == alchemi_core::audit::Runtime::Node
            && let Some(manifest) = after.get("package.json")
            && let Some(runner) = p.runner.as_ref()
        {
            report.missing_tools = tools::diagnose(manifest, &pair, |stage, data| {
                matches!(runner.npm(data, stage), Ok(true))
            });
            check_inputs()?;
        }
        let replay = replay::run(&p, &pair, &before, &after, &report.impact.changed)?;
        if replay.is_some() {
            check_inputs()?;
        }
        report.comparison = Some(pair.with_replay(replay));
        if let Some(gate) = gate {
            report.decide();
            gate.observe(&p, &report, &before, &after, audit.test_suite())?;
            check_inputs()?;
        }
        before.extend(base_metadata);
        after.extend(head_metadata);
    }
    report.workspace_sha256 = workspace_sha256;
    ensure!(
        base::resolve(&root, &args.base)? == target
            && resolve_head()? == report.head_commit
            && (report.head_commit.is_some()
                || base::working_tree(&root, &before, selection, scope)? == after),
        "review inputs changed, rerun on a stable checkout"
    );
    let code = report.decide();
    if nightly
        && report.comparison.as_ref().is_some_and(|pair| {
            pair.baseline.outcomes != pair.current.outcomes
                || pair.baseline.checks != pair.current.checks
                || pair.suite_changed
        })
    {
        report.behavior = Status::Unverified;
        report.verdict = "incomplete";
        return Ok((report, 2, after));
    }
    Ok((report, code, after))
}
