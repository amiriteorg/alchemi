//! Read each file on its own, then link it to the others. What one file shows
//! depends only on its path, its text and the settings, so it holds in every
//! snapshot with that text. Links depend on all files and are never reused.
use super::{
    Files, browser, change, diagnostic, graph,
    layer::{Layer, Tree},
    parallel,
};
use crate::reading::reading;
use alchemi_adapters::{AnalyzerAdapter, WebSyntax, review::Import};
use alchemi_core::{
    Config,
    audit::{Budgets, Issue, Module, Priority},
};
use alchemi_graph::{
    build::Build,
    cargo::{Crates, Source},
};
use std::collections::{BTreeMap, BTreeSet};

/// The settings that decide what one file shows.
#[derive(Clone, Copy)]
pub(super) struct Settings<'a> {
    pub config: &'a Config,
    pub budgets: &'a Budgets,
    pub python: bool,
    pub rust: bool,
}

/// What one file shows on its own.
#[derive(Default)]
pub(super) struct Facts {
    functions: usize,
    /// Names that are no path are included, because only the settings and the
    /// manifests of a snapshot tell which of them are local there.
    pub imports: Vec<Import>,
    pub issues: Vec<Issue>,
    /// What only the whole crate can explain.
    rust: Option<Box<Source>>,
}
alchemi_core::heap!(Facts {
    functions,
    imports,
    issues,
    rust
});

pub(super) type Inventory = (Vec<Module>, graph::Graph);

pub(super) fn review(
    files: &Files,
    config: &Config,
    budgets: &Budgets,
    python: bool,
    changed: &Option<BTreeSet<String>>,
    unresolved: Option<&mut change::Imports>,
    issues: &mut Vec<Issue>,
) -> Inventory {
    let settings = Settings {
        config,
        budgets,
        python,
        rust: unresolved.is_some(),
    };
    let facts = read(&files.iter().collect::<Vec<_>>(), settings);
    let (files, facts) = (Tree::new(files), Layer::new(&facts));
    link(&files, &facts, settings, changed, unresolved, issues)
}

/// Read each file by itself. A file without source code gets no entry.
pub(super) fn read(files: &[(&String, &String)], settings: Settings) -> BTreeMap<String, Facts> {
    let facts = parallel::each(
        files,
        |(_, text)| text.len(),
        Parsers::default,
        |parsers, (file, text)| reading(file, || parsers.inspect(file, text, settings)),
    );
    let read = files.iter().zip(facts);
    read.filter_map(|((file, _), facts)| Some(((*file).clone(), facts?)))
        .collect()
}

/// Resolve every import within one snapshot and collect what its files show.
pub(super) fn link(
    files: &Tree,
    facts: &Layer<Facts>,
    settings: Settings,
    changed: &Option<BTreeSet<String>>,
    mut unresolved: Option<&mut change::Imports>,
    issues: &mut Vec<Issue>,
) -> Inventory {
    let files = files.all();
    let links = Links::new(&files, settings.python, changed, unresolved.as_deref());
    let facts: Vec<_> = facts.all().into_iter().collect();
    let linked = parallel::each(
        &facts,
        |_| 0,
        || (),
        |(), (file, facts)| facts.link(file, files[file], &links),
    );
    issues.extend(settings.config.disabled_rules.iter().map(|r| disabled(r)));
    let mut modules = vec![];
    for ((_, facts), (module, missing)) in facts.iter().zip(linked) {
        issues.extend_from_slice(&facts.issues);
        modules.push(module);
        if let Some(imports) = unresolved.as_deref_mut() {
            imports.missing.merge(missing);
        }
    }
    issues.extend(crates(&files, &facts));
    let graph = graph::Graph::new(&mut modules, settings.python);
    let unreached = modules.iter().filter(|m| m.reached_by_test == Some(false));
    issues.extend(unreached.map(untested));
    (modules, graph)
}

/// What the Rust files show together with the manifests of their packages.
fn crates(files: &BTreeMap<&String, &String>, facts: &[(&String, &Facts)]) -> Vec<Issue> {
    let sources = facts.iter().filter_map(|(file, facts)| {
        let source = facts.rust.as_deref()?;
        Some((file.as_str(), source))
    });
    let sources: BTreeMap<&str, &Source> = sources.collect();
    if sources.is_empty() {
        return vec![];
    }
    // No other file whose name ends like this is ever selected.
    let manifests = files.iter().filter_map(|(file, text)| {
        let folder = file.strip_suffix("Cargo.toml")?;
        Some((folder, text.as_str()))
    });
    Crates::new(&manifests.collect(), &sources).check()
}

/// A file that nobody could read, and so nobody checked.
pub(super) fn unread(file: &str, title: &str, evidence: &str) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Blocker,
        file: file.into(),
        line: 1,
        rule: "syntax.parse".into(),
        title: title.into(),
        evidence: evidence.into(),
        action: "Check this file with the project compiler.".into(),
    }
}

fn disabled(rule: &str) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        file: ".alchemi.toml".into(),
        line: 1,
        rule: "policy.disabled".into(),
        title: "A scan rule is disabled".into(),
        evidence: rule.into(),
        action: "Confirm this exception with the project owner.".into(),
    }
}

fn untested(module: &Module) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        file: module.file.clone(),
        line: 1,
        rule: "testing.no-import".into(),
        title: "No test import path found".into(),
        evidence: "No recognized test reaches this module through resolved local imports.".into(),
        action: "Check for indirect coverage or add a test of the public interface.".into(),
    }
}

struct Links<'a> {
    known: BTreeSet<String>,
    build: Option<&'a Build>,
}

impl<'a> Links<'a> {
    fn new(
        files: &BTreeMap<&String, &String>,
        python: bool,
        changed: &Option<BTreeSet<String>>,
        unresolved: Option<&'a change::Imports>,
    ) -> Self {
        let adapter = WebSyntax::default();
        let links = unresolved.iter().flat_map(|i| i.build.links.keys());
        let known = files
            .keys()
            .copied()
            .chain(changed.iter().flatten())
            .chain(links)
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

impl Facts {
    fn link(&self, file: &str, text: &str, links: &Links) -> (Module, change::Missing) {
        let mut missing = change::Missing::default();
        let mut module = Module {
            file: file.to_owned(),
            test: graph::test_candidate(file),
            bytes: text.len(),
            functions: self.functions,
            imports: vec![],
            reached_by_test: None,
        };
        let known = &links.known;
        let web = !file.ends_with(".py") && !file.ends_with(".rs");
        for Import {
            name: import,
            line,
            types,
        } in &self.imports
        {
            let name = web && !import.starts_with('.');
            let target = match links.build {
                Some(build) if name => {
                    let Some(lead) = build.lead(file, import, known) else {
                        continue;
                    };
                    if lead.target.is_none() {
                        missing.add(file, import, *line);
                    }
                    // Nobody runs a package by using its types.
                    lead.target.filter(|_| !(lead.package && *types))
                }
                Some(build) => missing.resolve(build, file, import, *line, known),
                None if name => None,
                None if file.ends_with(".py") => graph::resolve_python(file, import, known),
                None => graph::resolve(file, import, known),
            };
            if let Some(target) = target {
                module.imports.push(target);
            }
        }
        module.imports.sort();
        module.imports.dedup();
        (module, missing)
    }
}

#[derive(Default)]
struct Parsers {
    web: WebSyntax,
    py: alchemi_adapters::python::PythonSyntax,
    rust: alchemi_adapters::index::Indexer,
}

impl Parsers {
    fn inspect(&mut self, file: &str, text: &str, settings: Settings) -> Option<Facts> {
        let Settings {
            config,
            budgets,
            python,
            rust,
        } = settings;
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
            if rust {
                match self.rust.review_rust(file, text) {
                    Ok(rust) => {
                        issues.extend(rust.issues);
                        let imports = rust.facts.imports.into_iter().map(|i| Import {
                            name: i.name,
                            line: i.line,
                            types: false,
                        });
                        facts.imports = imports.collect();
                        facts.rust = Some(Box::new(rust.source));
                    }
                    Err(_) => issues.push(unread(
                        file,
                        "Rust dependencies could not be parsed",
                        "Invalid or unsupported Rust syntax.",
                    )),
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
                self.web.review_with_packages(file, text, config, limit)
            };
            match result {
                Ok(result) => {
                    facts.functions = result.functions;
                    facts.imports = result.imports;
                    issues.extend(result.issues);
                    issues.extend(result.findings.into_iter().map(diagnostic));
                }
                Err(_) => {
                    let kind = if python_file { "Python" } else { "web" };
                    let evidence = format!("Invalid or unsupported {kind} syntax.");
                    issues.push(unread(file, "Source could not be parsed", &evidence));
                }
            }
        }
        Some(facts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(list: &[(&str, &str)]) -> Files {
        list.iter()
            .map(|(file, text)| ((*file).into(), (*text).into()))
            .collect()
    }

    /// Everything that a linked snapshot shows, ready to compare.
    fn linked(files: &Files, facts: &Layer<Facts>, settings: Settings) -> Linked {
        let mut imports = change::Imports {
            build: Build::from_sources(files).unwrap(),
            ..Default::default()
        };
        let mut issues = vec![];
        let (modules, _) = link(
            &Tree::new(files),
            facts,
            settings,
            &None,
            Some(&mut imports),
            &mut issues,
        );
        Linked {
            modules: serde_json::to_value(modules).unwrap(),
            issues: serde_json::to_value(issues).unwrap(),
            missing: imports.missing,
        }
    }

    #[derive(Debug, PartialEq)]
    struct Linked {
        modules: serde_json::Value,
        issues: serde_json::Value,
        missing: change::Missing,
    }

    impl Linked {
        fn count(&self, rule: &str) -> usize {
            let issues = self.issues.as_array().unwrap();
            issues.iter().filter(|issue| issue["rule"] == rule).count()
        }

        fn imports(&self, file: &str) -> &serde_json::Value {
            let mut modules = self.modules.as_array().unwrap().iter();
            &modules.find(|module| module["file"] == file).unwrap()["imports"]
        }
    }

    #[test]
    fn several_threads_match_one_parser_including_errors_and_duplicate_imports() {
        let mut files = sources(&[
            ("a.ts", "import './z'; import './lost';\nimport './lost';"),
            ("b.py", "from gone import x\n"),
            ("bad.ts", "export const ="),
            ("c.test.ts", "test.only('x',()=>{});"),
            ("d.rs", "mod sibling;"),
            ("e.py", "def invalid(:"),
            ("f.ts", "import './missing';"),
            ("z.ts", "export const y=1;"),
            ("z2.ts", "debugger;"),
        ]);
        // Spread the interesting files over several turns.
        for i in 0..200 {
            files.insert(format!("{}{i}.js", ["b", "d", "y"][i % 3]), "f();".into());
        }
        let settings = Settings {
            config: &Config::default(),
            budgets: &Budgets::default(),
            python: true,
            rust: true,
        };
        let pairs: Vec<_> = files.iter().collect();
        let review = |threads| {
            let facts = parallel::share(
                &pairs,
                threads,
                |_| 1,
                Parsers::default,
                |parsers, (file, text)| parsers.inspect(file, text, settings).unwrap(),
            );
            let facts = files.keys().cloned().zip(facts).collect();
            linked(&files, &Layer::new(&facts), settings)
        };
        let single = review(1);
        assert_eq!(single.imports("a.ts"), &serde_json::json!(["z.ts"]));
        assert_eq!(single.count("syntax.parse"), 2);
        assert_eq!(single.count("alchemi.quality.focused-test"), 1);
        for threads in 2..=4 {
            assert_eq!(review(threads), single);
        }
    }

    #[test]
    fn an_unchanged_file_keeps_its_facts_while_its_links_change() {
        let manifest = |dependencies: &str| {
            format!(r#"{{"workspaces":["lib/*"],"dependencies":{{{dependencies}}}}}"#)
        };
        let mut base = sources(&[
            (
                "a.test.ts",
                "import './gone';\nimport './gone';\nimport './added';",
            ),
            ("gone.ts", "export const x = 1;"),
            ("lib.rs", "mod sibling;"),
            ("sibling.rs", "pub fn foo() {}"),
            ("test_app.py", "import util\n"),
            ("util.py", "def foo(): return 1\n"),
            ("bad.ts", "const ="),
            ("bad.py", "def ("),
            ("same.test.ts", "test.only('x',()=>{});"),
            ("edited.test.ts", "test('x',()=>{});"),
            // The manifest of the head makes this package a local one.
            ("shop.ts", "import { tax } from 'tax';\nimport 'other';"),
            ("package.json", &manifest("")),
            (
                "lib/tax/package.json",
                r#"{"name":"tax","exports":"./index.ts"}"#,
            ),
            ("lib/tax/index.ts", "export const tax = 1;"),
        ]);
        for i in 0..128 {
            base.insert(format!("m{i}.js"), "export const size = 1;".into());
        }
        let mut head = base.clone();
        for path in ["gone.ts", "sibling.rs", "util.py"] {
            head.remove(path);
        }
        head.extend(sources(&[
            ("added.ts", "export const x = 1;"),
            ("edited.test.ts", "test.only('x',()=>{});"),
            ("package.json", &manifest(r#""tax":"workspace:*""#)),
        ]));
        let config = Config {
            disabled_rules: vec!["example".into()],
            ..Config::default()
        };
        let budgets = Budgets {
            max_module_bytes: Some(10),
            ..Budgets::default()
        };
        let settings = Settings {
            config: &config,
            budgets: &budgets,
            python: true,
            rust: true,
        };
        let read = |files: &Files| super::read(&files.iter().collect::<Vec<_>>(), settings);
        let known = read(&base);
        let old = linked(&base, &Layer::new(&known), settings);
        let changed = Tree::new(&base).changed(&Tree::new(&head));
        assert_eq!(changed.len(), 6);
        let edited = head.iter().filter(|(file, _)| changed.contains(*file));
        let edited = read(&edited.map(|(k, v)| (k.clone(), v.clone())).collect());
        let new = linked(&head, &Layer::updated(&known, &changed, edited), settings);

        assert_eq!(new, linked(&head, &Layer::new(&read(&head)), settings));
        for (file, before, after) in [
            ("a.test.ts", "gone.ts", "added.ts"),
            ("shop.ts", "", "lib/tax/index.ts"),
            ("lib.rs", "sibling.rs", ""),
            ("test_app.py", "util.py", ""),
        ] {
            let target = |target: &str| match target {
                "" => serde_json::json!([]),
                target => serde_json::json!([target]),
            };
            assert_eq!(old.imports(file), &target(before), "{file}");
            assert_eq!(new.imports(file), &target(after), "{file}");
        }
        assert_eq!(new.count("syntax.parse"), 2);
        assert_eq!(new.count("policy.disabled"), 1);
        assert_eq!(new.count("alchemi.quality.focused-test"), 2);
    }
}
