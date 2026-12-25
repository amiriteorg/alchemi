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
mod parts;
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

use super::{
    Files, Format, Project, Selection, graph,
    layer::{Layer, Tree},
    render, spec, syntax, validate_spec_path,
};
use crate::{sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{
    Config,
    audit::{Budgets, Impact, Issue, Module, Priority, Status},
    fingerprint,
    heap::Heap,
    plan::Plan,
    repair::Run,
    review::{Comparison, Report},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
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
alchemi_core::heap!(Imports { missing, build });

impl Imports {
    pub(super) fn pinned(files: &Files) -> Self {
        Self {
            build: alchemi_graph::build::Build::from_workspace(files),
            ..Default::default()
        }
    }

    fn new(
        files: &Tree,
        links: &base::Links,
        full_build: bool,
        workspace: Option<&Files>,
    ) -> Result<Self> {
        use alchemi_graph::build::{Build, follow, metadata};
        let links = follow(links);
        // Build metadata matters with its text and every other file with its path.
        let mut sources = Files::new();
        for (path, text) in files.all() {
            let text = metadata(path).then(|| text.clone());
            sources.insert(path.clone(), text.unwrap_or_default());
        }
        for (link, end) in links.iter().filter(|(link, _)| metadata(link)) {
            if let Some(text) = end.as_ref().and_then(|end| files.get(end)) {
                sources.insert(link.clone(), text.clone());
            }
        }
        let mut build = if full_build {
            Build::from_sources(&sources).map_err(anyhow::Error::msg)?
        } else {
            Build::for_contract(&sources, workspace)
        };
        build.links = links;
        Ok(Self {
            build,
            ..Default::default()
        })
    }

    /// `before` and `after` hold every path that an import could lead to, and
    /// `unread` those that exist, although nobody read them.
    fn introduced(
        &mut self,
        prior: &Imports,
        [before, after]: [&BTreeSet<String>; 2],
        unread: &BTreeSet<String>,
        findings: &mut Vec<Issue>,
    ) {
        let web = WebSyntax::default();
        for (key, lines) in std::mem::take(&mut self.missing.0) {
            let count = prior.missing.0.get(&key).map_or(0, Vec::len);
            let (file, import) = key;
            let old = prior.build.resolve(&file, &import, before);
            if web.supports(&file) && !import.starts_with('.') {
                // Nobody has to say where the name leads now, so be certain.
                let named = prior.build.named(&file, &import, before);
                let gone = |named: &String| {
                    let files = [after, unread];
                    self.build.gone(&file, &import, named, files)
                };
                if let Some(old) = old.filter(|_| named.as_ref().is_some_and(gone)) {
                    let lines = lines.into_iter();
                    findings.extend(lines.map(|line| missing(&file, line, &old)));
                }
                continue;
            }
            if self.build.named(&file, &import, unread).is_some() {
                continue;
            }
            // A build may write the entry file that a manifest names. It is
            // only missing here if the same one was there before.
            let main = self.build.main(&file, &import);
            let moved = main.is_some() && main != prior.build.main(&file, &import);
            let old = old.filter(|_| !moved);
            for line in lines.into_iter().skip(count) {
                if let Some(old) = &old {
                    findings.push(missing(&file, line, old));
                } else if web.supports(&file)
                    && import.starts_with('.')
                    && main.is_none()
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

impl Heap for Missing {
    fn heap(&self) -> usize {
        self.0.heap()
    }
}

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
            self.add(file, import, line);
        }
        target
    }

    pub(super) fn add(&mut self, file: &str, import: &str, line: usize) {
        let key = (file.into(), import.into());
        self.0.entry(key).or_default().push(line);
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

/// A source that is a link to something else than another source of this review.
fn unread_link(file: &str, end: Option<&String>) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        rule: "syntax.link".into(),
        file: file.into(),
        line: 1,
        title: "A source is a link that the review cannot follow".into(),
        evidence: end
            .filter(|end| sources::valid_relative_path(end))
            .map_or_else(
                || "It leads to no file in the project.".into(),
                |end| format!("It leads to {end}, which this review did not read."),
            ),
        action: "Commit the file itself or link to a source that the review reads.".into(),
    }
}

fn identity(snapshot: &base::Snapshot) -> String {
    let files = snapshot.files.iter();
    let files = files.flat_map(|(path, text)| [path.as_str(), text.as_str()]);
    // No path has this name, so a link can't pass for a file.
    let links = snapshot.links.iter();
    let links = links.flat_map(|(path, target)| ["\0link", path, target]);
    fingerprint(files.chain(links))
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
    old: &Tree,
    new: &Tree,
) -> (Vec<usize>, usize, usize) {
    let pairs = identity::pair(before, after, old, new);
    let resolved = before.len() - pairs.iter().flatten().count();
    let fresh: Vec<_> = (0..after.len())
        .filter(|&i| pairs[i].is_none_or(|(_, change)| change == identity::Change::Grown))
        .collect();
    let existing = after.len() - fresh.len();
    (fresh, existing, resolved)
}

/// The path in the project that each link of a snapshot ends at.
type Ends = BTreeMap<String, Option<String>>;

fn removed_exports(
    before: &Tree,
    after: &Tree,
    links: &Ends,
    changed: &[String],
    issues: &mut Vec<Issue>,
) {
    let mut web = WebSyntax::default();
    let mut py = alchemi_adapters::python::PythonSyntax::default();
    for file in changed.iter().filter(|p| !graph::test_path(p)) {
        let Some(old) = before.get(file) else {
            continue;
        };
        let mut surface = |file: &str, text: &str| {
            if file.ends_with(".py") {
                py.surface(text)
            } else {
                web.surface(file, text)
            }
        };
        let now = match links.get(file) {
            Some(end) => end
                .as_ref()
                .and_then(|end| Some((end, after.get(end)?.as_str()))),
            None => Some((file, after.get(file).map_or("", String::as_str))),
        };
        // Nobody knows the names behind a link to something unread.
        let Some((path, text)) = now else { continue };
        let Ok(prior) = surface(file, old) else {
            continue;
        };
        let Ok(current) = surface(path, text) else {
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
    workspace: Option<&'a Files>,
    growth: Option<&'a mut ci::Growth>,
    /// Supported files the operator left out. They exist but were not read.
    excluded: BTreeSet<String>,
    /// What the parts of a team agreed on. It adds the rules about parts.
    plan: Option<&'a Plan>,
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

/// How the files of a comparison are read. The same for both of its snapshots.
struct Rules<'a> {
    policy: &'a mut base::Policy,
    budgets: &'a Budgets,
    scope: &'a base::Scope,
    /// Read build metadata and Rust sources as well.
    build: bool,
}

type Texts<'a> = [(&'a String, &'a String)];
/// Findings of the rules that the project installed, by file.
type Local = BTreeMap<String, Vec<Issue>>;

/// What one snapshot shows without another one to compare it with.
struct Linked {
    issues: Vec<Issue>,
    imports: Imports,
    modules: Vec<Module>,
    graph: graph::Graph,
}
alchemi_core::heap!(Linked {
    issues,
    imports,
    modules,
    graph
});

impl Rules<'_> {
    fn settings(&self) -> syntax::Settings<'_> {
        syntax::Settings {
            config: &self.policy.config,
            budgets: self.budgets,
            python: true,
            rust: true,
        }
    }

    fn read(&self, files: &Texts) -> BTreeMap<String, syntax::Facts> {
        syntax::read(files, self.settings())
    }

    /// `facts` holds what the ordinary rules read. If they could not read a
    /// file, they already said so.
    fn local(&mut self, files: &Texts, facts: &BTreeMap<String, syntax::Facts>) -> Local {
        let mut found = Local::new();
        let known = |file: &String| {
            let mut issues = facts.get(file).into_iter().flat_map(|facts| &facts.issues);
            issues.any(|issue| issue.rule == "syntax.parse")
        };
        for &(file, source) in files.iter().filter(|(file, _)| !known(file)) {
            let Ok(findings) = self.policy.rules.local(file, source) else {
                let text = "No local rule could read this file.";
                let issue = syntax::unread(file, "Source could not be parsed", text);
                found.insert(file.clone(), vec![issue]);
                continue;
            };
            for finding in findings {
                // Keep shifted sites stable without cancelling a new caller in the same file.
                let id = finding.id.clone();
                let mut issue = super::diagnostic(finding);
                issue.evidence.push_str(&format!(" Site {id}"));
                found.entry(file.clone()).or_default().push(issue);
            }
        }
        found
    }

    /// Always link the whole snapshot. A new file or manifest can change where
    /// the imports of an unchanged file lead.
    fn link(
        &self,
        (files, links): (&Tree, &base::Links),
        facts: &Layer<syntax::Facts>,
        local: &Layer<Vec<Issue>>,
        workspace: Option<&Files>,
    ) -> Result<Linked> {
        let mut imports = Imports::new(files, links, self.build, workspace)?;
        let mut issues = vec![];
        let (modules, graph) = syntax::link(
            files,
            facts,
            self.settings(),
            &None,
            Some(&mut imports),
            &mut issues,
        );
        issues.extend(local.all().into_values().flatten().cloned());
        for (link, end) in &imports.build.links {
            let seen = |end: &String| files.contains_key(end) || self.scope.excludes(end);
            if !alchemi_graph::build::metadata(link) && !end.as_ref().is_some_and(seen) {
                issues.push(unread_link(link, end.as_ref()));
            }
        }
        Ok(Linked {
            issues,
            imports,
            modules,
            graph,
        })
    }
}

/// Everything read from a base, for all snapshots that are compared with it.
struct Baseline {
    facts: BTreeMap<String, syntax::Facts>,
    local: Local,
    linked: Linked,
}
alchemi_core::heap!(Baseline {
    facts,
    local,
    linked
});

impl Baseline {
    fn new(snapshot: &base::Snapshot, rules: &mut Rules) -> Result<Self> {
        let texts: Vec<_> = snapshot.files.iter().collect();
        let facts = rules.read(&texts);
        let local = rules.local(&texts, &facts);
        let files = (&Tree::new(&snapshot.files), &snapshot.links);
        let linked = rules.link(files, &Layer::new(&facts), &Layer::new(&local), None)?;
        Ok(Self {
            facts,
            local,
            linked,
        })
    }
}

/// A comparison with the head's whole inventory, for callers that follow
/// findings across commits. `fresh` lists the reported ones in report order.
struct Delta {
    impact: Impact,
    unparsed: Vec<String>,
    issues: Vec<Issue>,
    fresh: Vec<usize>,
    existing: usize,
    resolved: usize,
    graph: graph::Graph,
    links: Ends,
    /// What the findings of the plan's rules are about, by position.
    duties: BTreeMap<usize, parts::Duty>,
}

fn compare(
    base_commit: String,
    before: &base::Snapshot,
    after: &base::Snapshot,
    mut rules: Rules,
    options: StaticOptions<'_>,
) -> Result<Report> {
    let base = Baseline::new(before, &mut rules)?;
    let files = (&Tree::new(&after.files), &after.links);
    let delta = delta(before, &base, files, &mut rules, options)?;
    let findings = delta.fresh.iter().map(|&i| delta.issues[i].clone());
    Ok(Report {
        version: 1,
        base_commit,
        head_commit: None,
        target_commit: None,
        baseline_id: identity(before),
        snapshot_id: identity(after),
        behavior: Status::Unverified,
        verdict: "incomplete",
        impact: delta.impact,
        unparsed: delta.unparsed,
        excluded: vec![],
        findings: findings.collect(),
        existing: delta.existing,
        resolved: delta.resolved,
        missing_tools: BTreeMap::new(),
        workspace_sha256: None,
        comparison: None,
    })
}

fn delta(
    base::Snapshot {
        files: before,
        links: old_links,
        ..
    }: &base::Snapshot,
    base: &Baseline,
    (after, links): (&Tree, &base::Links),
    rules: &mut Rules,
    options: StaticOptions<'_>,
) -> Result<Delta> {
    let StaticOptions {
        workspace,
        growth,
        excluded: mut unread,
        plan,
    } = options;
    let unchanged = Tree::new(before);
    let mut changed = unchanged.changed(after);
    let both = links.keys().chain(old_links.keys());
    changed.extend(
        both.filter(|link| links.get(*link) != old_links.get(*link))
            .cloned(),
    );
    let templates: Files = changed
        .iter()
        .filter(|path| path.ends_with(".js") && after.contains_key(path))
        .filter_map(|path| Some((path.clone(), template_base(before.get(path)?)?)))
        .collect();
    let paths = templates.keys().cloned().collect();
    let facts = rules.read(&templates.iter().collect::<Vec<_>>());
    let parsed = Tree::updated(before, &paths, templates);
    let relinked;
    let old = if paths.is_empty() {
        &base.linked
    } else {
        let facts = Layer::updated(&base.facts, &paths, facts);
        let local = Layer::new(&base.local);
        relinked = rules.link((&parsed, old_links), &facts, &local, None)?;
        &relinked
    };
    let texts: Vec<_> = changed
        .iter()
        .filter_map(|path| Some((path, after.get(path)?)))
        .collect();
    let read = rules.read(&texts);
    let local = Layer::updated(&base.local, &changed, rules.local(&texts, &read));
    let facts = Layer::updated(&base.facts, &changed, read);
    let Linked {
        mut issues,
        mut imports,
        modules,
        graph,
    } = rules.link((after, links), &facts, &local, workspace)?;
    let ends = &imports.build.links;
    let lost = ends.iter().filter(|(_, end)| {
        let read = |end: &String| after.contains_key(end);
        !end.as_ref().is_some_and(read)
    });
    unread.extend(lost.map(|(link, _)| link.clone()));
    if let Some(growth) = growth {
        growth.measure_reach(&old.modules, &modules);
    }
    let unparsed = old
        .issues
        .iter()
        .chain(&issues)
        .filter(|i| i.rule == "syntax.parse")
        .map(|i| i.file.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut earlier = Cow::Borrowed(old.issues.as_slice());
    let mut duties = BTreeMap::new();
    let here = known(&modules, &imports);
    if let Some(plan) = plan {
        let sides = parts::Sides {
            plan,
            before: &unchanged,
            after,
            changed: &changed,
            unread: &unread,
            old,
            issues: &issues,
            facts: &facts,
            known: &here,
            build: &imports.build,
            graph: &graph,
        };
        let (found, prior) = sides.find();
        duties = found.merge(&mut issues);
        prior.merge(earlier.to_mut());
    }
    let there = known(&old.modules, &old.imports);
    imports.introduced(&old.imports, [&there, &here], &unread, &mut issues);
    let links = imports.build.links;
    let a = old.graph.affected_with_relinks(&graph, changed.clone());
    let b = graph.affected_with_relinks(&old.graph, changed);
    let impact = Impact {
        changed: b.changed,
        tests: union(a.tests, b.tests),
        dependents: union(a.dependents, b.dependents),
    };
    for file in &impact.changed {
        if (graph::test_path(file) || graph::test_candidate(file))
            && before.contains_key(file)
            && !after.contains_key(file)
            && !links.contains_key(file)
        {
            issues.push(Issue {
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
    removed_exports(&parsed, after, &links, &impact.changed, &mut issues);
    let (mut fresh, existing, resolved) = additions(&earlier, &issues, &unchanged, after);
    fresh.sort_by(|&a, &b| {
        let (a, b) = (&issues[a], &issues[b]);
        (&a.priority, &a.file, a.line, &a.rule).cmp(&(&b.priority, &b.file, b.line, &b.rule))
    });
    Ok(Delta {
        impact,
        unparsed,
        issues,
        fresh,
        existing,
        resolved,
        graph,
        links,
        duties,
    })
}

/// Every path that an import can lead to, by itself or through a link.
fn known(modules: &[Module], imports: &Imports) -> BTreeSet<String> {
    let files = modules.iter().map(|module| &module.file);
    files.chain(imports.build.links.keys()).cloned().collect()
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
                    "Not reviewed  {} (excluded by the operator, {})",
                    skipped.path,
                    skipped.summary()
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
) -> Result<(Report, u8, base::Snapshot)> {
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
    let mut before = base::Snapshot::load(&root, &id, selection, scope)?;
    let mut after = match &head {
        Some(sha) => base::Snapshot::load(&root, sha, selection, scope)?,
        None => base::working_tree(&root, &before, selection, scope)?,
    };
    // A guest would run without the code behind a link.
    ensure!(
        project.is_none() || before.links.is_empty() && after.links.is_empty(),
        "expected a regular base source file"
    );
    ensure!(
        !before.files.is_empty() || !after.files.is_empty(),
        "no supported review inputs"
    );
    let budgets = project.as_ref().map_or(&defaults, |p| &p.spec.budgets);
    // A nightly inventory includes existing findings. Runtime checks still
    // use real Git inputs for both independent runs of the pinned head.
    let rules = Rules {
        policy: &mut policy,
        budgets,
        scope,
        build: selection.build,
    };
    let mut report = if nightly {
        let mut inventory = compare(
            id,
            &base::Snapshot::default(),
            &after,
            rules,
            StaticOptions {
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
            rules,
            StaticOptions {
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
        let base_metadata = Selection::separate_metadata(&mut before.files, selection.browser);
        let head_metadata = Selection::separate_metadata(&mut after.files, selection.browser);
        let (before, after) = (&mut before.files, &mut after.files);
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
                p.check_fresh(after)?;
            }
            Ok(())
        };
        let evaluate = |files: &Files| -> Result<_> {
            let audit = p.evaluate(files, None, vec![], vec![])?;
            check_inputs()?;
            Ok(audit)
        };
        let original = Run::from_audit(&evaluate(before)?);
        let audit = evaluate(after)?;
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
        let replay = replay::run(&p, &pair, before, after, &report.impact.changed)?;
        if replay.is_some() {
            check_inputs()?;
        }
        report.comparison = Some(pair.with_replay(replay));
        if let Some(gate) = gate {
            report.decide();
            gate.observe(&p, &report, before, after, audit.test_suite())?;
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
