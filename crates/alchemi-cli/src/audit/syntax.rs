//! Keep syntax observations local to one path. Only linking depends on other
//! source paths. Web import collection also depends on npm workspace metadata.
use super::{Files, browser, change, diagnostic, graph, parallel};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{
    Config,
    audit::{Budgets, Issue, Module, Priority},
};
use alchemi_graph::build::Build;
use std::collections::BTreeSet;

pub(super) fn review(
    files: &Files,
    config: &Config,
    budgets: &Budgets,
    python: bool,
    changed: &Option<BTreeSet<String>>,
    unresolved: Option<&mut change::Imports>,
    issues: &mut Vec<Issue>,
) -> (Vec<Module>, graph::Graph) {
    let links = Links::new(files, python, changed, unresolved.as_deref());
    let files: Vec<_> = files.iter().collect();
    let batches = parallel::each(
        &files,
        |(_, text)| text.len(),
        Parsers::default,
        |parsers, &(file, text)| review_file(parsers, file, text, config, budgets, python, &links),
    );
    finish(config, python, unresolved, issues, batches)
}

#[derive(Default)]
struct Batch {
    modules: Vec<Module>,
    issues: Vec<Issue>,
    missing: change::Missing,
}

type Inventory = (Vec<Module>, graph::Graph);

fn finish(
    config: &Config,
    python: bool,
    mut unresolved: Option<&mut change::Imports>,
    issues: &mut Vec<Issue>,
    batches: impl IntoIterator<Item = Batch>,
) -> Inventory {
    let mut modules = vec![];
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
    for batch in batches {
        modules.extend(batch.modules);
        issues.extend(batch.issues);
        if let Some(imports) = unresolved.as_deref_mut() {
            imports.missing.merge(batch.missing);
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

struct Links<'a> {
    known: BTreeSet<String>,
    build: Option<&'a Build>,
}

impl<'a> Links<'a> {
    fn new(
        files: &Files,
        python: bool,
        changed: &Option<BTreeSet<String>>,
        unresolved: Option<&'a change::Imports>,
    ) -> Self {
        let adapter = WebSyntax::default();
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

        Self {
            known,
            build: unresolved.map(|i| &i.build),
        }
    }
}

fn review_file(
    parsers: &mut Parsers,
    file: &str,
    text: &str,
    config: &Config,
    budgets: &Budgets,
    python: bool,
    links: &Links,
) -> Batch {
    let mut batch = Batch::default();
    if let Some(facts) = parsers.inspect(file, text, config, budgets, python, links.build) {
        facts.link(file, text, links, &mut batch);
    }
    batch
}

#[derive(Default)]
struct Facts {
    functions: usize,
    imports: Vec<(String, usize)>,
    issues: Vec<Issue>,
}

impl Facts {
    fn link(self, file: &str, text: &str, links: &Links, batch: &mut Batch) {
        self.resolve(file, text, links, batch);
        batch.issues.extend(self.issues);
    }

    fn resolve(&self, file: &str, text: &str, links: &Links, batch: &mut Batch) {
        let mut module = Module {
            file: file.to_owned(),
            test: graph::test_candidate(file),
            bytes: text.len(),
            functions: self.functions,
            imports: vec![],
            reached_by_test: None,
        };

        let known = &links.known;
        let build = links.build;
        for (import, line) in &self.imports {
            let target = if let Some(build) = build {
                batch.missing.resolve(build, file, import, *line, known)
            } else if file.ends_with(".py") {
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
        batch.modules.push(module);
    }
}

#[derive(Default)]
struct Parsers {
    web: WebSyntax,
    py: alchemi_adapters::python::PythonSyntax,
    rust: alchemi_adapters::index::Indexer,
}

impl Parsers {
    fn inspect(
        &mut self,
        file: &str,
        text: &str,
        config: &Config,
        budgets: &Budgets,
        python: bool,
        build: Option<&Build>,
    ) -> Option<Facts> {
        if file.ends_with(".json")
            || file.ends_with(".swift")
            || alchemi_graph::build::metadata(file)
            || browser::asset(file)
        {
            return None;
        }
        // Static test hints cannot grant a new size or complexity exception.
        let test = graph::test_path(file);
        let mut facts = Facts::default();
        let issues = &mut facts.issues;
        if file.ends_with(".rs") {
            if build.is_some() {
                match self.rust.review_rust(file, text) {
                    Ok((rust, warnings)) => {
                        issues.extend(warnings);
                        facts.imports =
                            rust.imports.into_iter().map(|i| (i.name, i.line)).collect();
                    }
                    Err(_) => issues.push(Issue {
                        dependency: None,
                        end_line: None,
                        priority: Priority::Blocker,
                        file: file.to_owned(),
                        line: 1,
                        rule: "syntax.parse".into(),
                        title: "Rust dependencies could not be parsed".into(),
                        evidence: "Invalid or unsupported Rust syntax.".into(),
                        action: "Check this file with the project compiler.".into(),
                    }),
                }
            }
            return Some(facts);
        }
        if !test
            && let Some(max) = budgets.max_module_bytes
            && text.len() > max
        {
            issues.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Blocker,
                file: file.to_owned(),
                line: 1,
                rule: "budget.module-bytes".into(),
                title: "Module exceeds the source size budget".into(),
                evidence: format!("{} bytes against a limit of {max}.", text.len()),
                action: "Split independent responsibilities or remove unused code.".into(),
            });
        }
        let python_file = python && file.ends_with(".py");
        if self.web.supports(file) || python_file {
            let limit = if test {
                None
            } else {
                budgets.max_function_lines
            };
            let result = if python_file {
                self.py.review(file, text, limit)
            } else {
                self.web.review_with_build(file, text, config, limit, build)
            };
            match result {
                Ok(result) => {
                    facts.functions = result.functions;
                    facts.imports = result
                        .imports
                        .into_iter()
                        .zip(result.import_lines)
                        .collect();
                    issues.extend(result.issues);
                    issues.extend(result.findings.into_iter().map(diagnostic));
                }
                Err(_) => issues.push(Issue {
                    dependency: None,
                    end_line: None,
                    priority: Priority::Blocker,
                    file: file.to_owned(),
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
        Some(facts)
    }
}

pub(super) struct Side<'a> {
    pub files: &'a Files,
    pub imports: &'a mut change::Imports,
    pub issues: &'a mut Vec<Issue>,
}

/// Both snapshots use the same policy and budgets. WebSyntax consults the npm
/// workspace when collecting bare imports, so changed manifests or a separate
/// workspace require independent passes. Never share resolved edges.
pub(super) fn paired(
    base: Side<'_>,
    head: Side<'_>,
    config: &Config,
    budgets: &Budgets,
    shared_workspace: bool,
) -> (Inventory, Inventory) {
    if !shared_workspace || base.files.is_empty() || head.files.is_empty() {
        let single = |side: Side<'_>| {
            review(
                side.files,
                config,
                budgets,
                true,
                &None,
                Some(side.imports),
                side.issues,
            )
        };
        return (single(base), single(head));
    }

    let left = Links::new(base.files, true, &None, Some(base.imports));
    let right = Links::new(head.files, true, &None, Some(head.imports));
    let paths = base
        .files
        .keys()
        .chain(head.files.keys())
        .collect::<BTreeSet<_>>();
    let inputs: Vec<_> = paths
        .into_iter()
        .map(|file| (file, base.files.get(file), head.files.get(file)))
        .collect();
    let size = |text: Option<&String>| text.map_or(0, String::len);
    let batches = parallel::each(
        &inputs,
        |(_, before, after)| size(*before).max(size(*after)),
        Parsers::default,
        |parsers, &(file, before, after)| {
            let mut old = Batch::default();
            let mut new = Batch::default();
            let mut inspect = |text: &String, links: &Links<'_>| {
                parsers.inspect(file, text, config, budgets, true, links.build)
            };
            let unchanged = before == after;
            if let Some(text) = before
                && let Some(facts) = inspect(text, &left)
            {
                if unchanged {
                    facts.resolve(file, text, &right, &mut new);
                    new.issues.extend_from_slice(&facts.issues);
                }
                facts.link(file, text, &left, &mut old);
            }
            if !unchanged
                && let Some(text) = after
                && let Some(facts) = inspect(text, &right)
            {
                facts.link(file, text, &right, &mut new);
            }
            (old, new)
        },
    );
    let (old, new): (Vec<_>, Vec<_>) = batches.into_iter().unzip();
    (
        finish(config, true, Some(base.imports), base.issues, old),
        finish(config, true, Some(head.imports), head.issues, new),
    )
}

#[cfg(test)]
mod tests {
    use super::change::Missing;
    use super::parallel::share;
    use super::*;
    #[test]
    fn several_threads_match_one_parser_including_errors_and_duplicate_imports() {
        let mut files = Files::from([
            (
                "a.ts".into(),
                "import './z'; import './lost';\nimport './lost';".into(),
            ),
            ("b.py".into(), "from gone import x\n".into()),
            ("bad.ts".into(), "export const =".into()),
            ("c.test.ts".into(), "test.only('x',()=>{});".into()),
            ("d.rs".into(), "mod sibling;".into()),
            ("e.py".into(), "def invalid(:".into()),
            ("f.ts".into(), "import './missing';".into()),
            ("z.ts".into(), "export const y=1;".into()),
            ("z2.ts".into(), "debugger;".into()),
        ]);
        // Spread the interesting files over several turns.
        for i in 0..200 {
            files.insert(format!("{}{i}.js", ["b", "d", "y"][i % 3]), "f();".into());
        }
        let build = alchemi_graph::build::Build::from_sources(&files).unwrap();
        let known = files.keys().cloned().collect();
        let links = Links {
            known,
            build: Some(&build),
        };
        let pairs = files.iter().collect::<Vec<_>>();
        let inspect = |count| {
            let (config, budgets) = (Config::default(), Budgets::default());
            let batches = share(
                &pairs,
                count,
                |_| 1,
                Parsers::default,
                |parsers, (file, text)| {
                    review_file(parsers, file, text, &config, &budgets, true, &links)
                },
            );
            let mut modules = vec![];
            let mut issues = vec![];
            let mut missing = Missing::default();
            for batch in batches {
                modules.extend(batch.modules);
                issues.extend(batch.issues);
                missing.merge(batch.missing);
            }
            assert_eq!(modules[0].imports, ["z.ts"]);
            assert_eq!(
                issues.iter().filter(|i| i.rule == "syntax.parse").count(),
                2
            );
            assert!(
                issues
                    .iter()
                    .any(|i| i.rule == "alchemi.quality.focused-test")
            );
            (serde_json::to_vec(&(modules, issues)).unwrap(), missing)
        };
        let single = inspect(1);
        for n in 2..=4 {
            assert_eq!(single, inspect(n));
        }
    }

    #[test]
    fn paired_observations_match_independent_reviews_after_relinking() {
        let mut base = Files::from([
            (
                "a.test.ts".into(),
                "import './gone';\nimport './gone';\nimport './added';".into(),
            ),
            ("gone.ts".into(), "export const x = 1;".into()),
            ("lib.rs".into(), "mod sibling;".into()),
            ("sibling.rs".into(), "pub fn foo() {}".into()),
            ("test_app.py".into(), "import util\n".into()),
            ("util.py".into(), "def foo(): return 1\n".into()),
            ("bad.ts".into(), "const =".into()),
            ("bad.py".into(), "def (".into()),
            ("same.test.ts".into(), "test.only('x',()=>{});".into()),
            ("edited.test.ts".into(), "test('x',()=>{});".into()),
        ]);
        for i in 0..128 {
            base.insert(format!("m{i}.js"), "export const size = 1;".into());
        }
        let mut head = base.clone();
        for path in ["gone.ts", "sibling.rs", "util.py"] {
            head.remove(path);
        }
        head.insert("added.ts".into(), "export const x = 1;".into());
        head.insert("edited.test.ts".into(), "test.only('x',()=>{});".into());
        let config = Config {
            disabled_rules: vec!["example".into()],
            ..Config::default()
        };
        let budgets = Budgets {
            max_module_bytes: Some(10),
            ..Budgets::default()
        };
        let run = |share| {
            let imports = |files| change::Imports {
                build: Build::from_sources(files).unwrap(),
                ..Default::default()
            };
            let (mut prior, mut current) = (imports(&base), imports(&head));
            let (mut old, mut new) = (vec![], vec![]);
            let ((left, _), (right, _)) = paired(
                Side {
                    files: &base,
                    imports: &mut prior,
                    issues: &mut old,
                },
                Side {
                    files: &head,
                    imports: &mut current,
                    issues: &mut new,
                },
                &config,
                &budgets,
                share,
            );
            assert_eq!(left[0].imports, ["gone.ts"]);
            assert_eq!(right[0].imports, ["added.ts"]);
            assert_eq!(new.iter().filter(|i| i.rule == "syntax.parse").count(), 2);
            assert_eq!(
                new.iter().filter(|i| i.rule == "policy.disabled").count(),
                1
            );
            assert_eq!(
                new.iter()
                    .filter(|i| i.rule == "alchemi.quality.focused-test")
                    .count(),
                2
            );
            (
                serde_json::to_vec(&(left, right, old, new)).unwrap(),
                prior.missing,
                current.missing,
            )
        };
        assert_eq!(run(true), run(false));
    }
}
