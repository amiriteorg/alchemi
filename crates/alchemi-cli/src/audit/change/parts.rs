//! Rules about what the parts of a team agreed on. One file alone can't show
//! these. They need the plan, the base and where the imports lead.
use super::{Linked, Tree, graph};
use crate::{
    audit::{layer::Layer, syntax::Facts},
    sources,
};
use alchemi_adapters::{
    AnalyzerAdapter, WebSyntax,
    contracts::{Kind, Reader, Shared},
};
use alchemi_core::{
    audit::{Issue, Priority},
    plan::{Contract, Part, Plan, covers},
};
use alchemi_graph::build::Build;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

const PRIVATE: &str = "parts.private-import";
pub(super) const STUB: &str = "parts.open-stub";
pub(super) const UNTESTED: &str = "parts.untested-contract";

/// What a finding of these rules is about.
pub(super) struct Duty {
    /// The part that has to write the file, or whose own file was imported.
    pub part: String,
    pub about: About,
    /// The plan, as far as this one finding needs it.
    pub plan: Plan,
}

#[derive(PartialEq)]
pub(super) enum About {
    /// Somebody else imported this file of the part.
    Import(String),
    /// Code that says it is not implemented.
    Placeholder,
    /// A function that only fails. A scaffold leaves those to the parts.
    Failure,
    /// The tests of the part miss its own contract.
    Tests,
}

/// Does the plan decide where this rule applies? That includes the ordinary
/// rules that give way to the ones above.
pub(super) fn planned(rule: &str) -> bool {
    rule.starts_with("parts.") || matches!(rule, "quality.stub" | "testing.no-import")
}

/// Read a plan, but not one that two readers could understand differently.
pub(super) fn parse(text: &str) -> Result<Plan> {
    let plan: Plan = serde_json::from_str(text).context("the plan is not valid")?;
    ensure!(!plan.parts.is_empty(), "the plan has no parts");
    let path = |entry: &String| -> Result<()> {
        ensure!(
            sources::valid_relative_path(entry.strip_suffix('/').unwrap_or(entry)),
            "the plan has {entry:?}, which is not a path in the project"
        );
        Ok(())
    };
    for (n, part) in plan.parts.iter().enumerate() {
        super::gate::owner(&part.id).with_context(|| format!("part {:?} of the plan", part.id))?;
        part.scope.iter().try_for_each(path)?;
        for other in &plan.parts[..n] {
            ensure!(
                other.id != part.id,
                "the plan lists part {:?} twice",
                part.id
            );
            let inside = |a: &Part, b: &Part| {
                let mut entries = a.scope.iter();
                entries.find(|entry| covers(&b.scope, entry)).cloned()
            };
            if let Some(entry) = inside(part, other).or_else(|| inside(other, part)) {
                bail!(
                    "the plan has {entry:?} in the scope of both {:?} and {:?}",
                    other.id,
                    part.id
                );
            }
        }
    }
    for contract in &plan.contracts {
        super::gate::owner(&contract.owner)
            .with_context(|| format!("contract of {:?} in the plan", contract.owner))?;
        contract.files.iter().try_for_each(path)?;
    }
    Ok(plan)
}

/// The findings of the plan's rules in one snapshot.
#[derive(Default)]
pub(super) struct Found {
    list: Vec<(Issue, Duty)>,
    /// What an ordinary rule reports here is for the plan to decide.
    settled: BTreeSet<(&'static str, String, usize)>,
}

impl Found {
    /// Put them in the place of the ordinary findings about the same code.
    /// Returns what each of them is about by its position.
    pub fn merge(self, issues: &mut Vec<Issue>) -> BTreeMap<usize, Duty> {
        issues.retain(|issue| {
            !self.settled.iter().any(|(rule, file, line)| {
                *rule == issue.rule && *file == issue.file && *line == issue.line
            })
        });
        let start = issues.len();
        let (list, duties): (Vec<_>, Vec<_>) = self.list.into_iter().unzip();
        issues.extend(list);
        (start..).zip(duties).collect()
    }
}

/// Both snapshots of a comparison, as far as these rules look at them.
pub(super) struct Sides<'a> {
    pub plan: &'a Plan,
    pub before: &'a Tree<'a>,
    pub after: &'a Tree<'a>,
    pub changed: &'a BTreeSet<String>,
    /// Files that exist after the change, but that nobody read.
    pub excluded: &'a BTreeSet<String>,
    pub old: &'a Linked,
    pub facts: &'a Layer<'a, Facts>,
    /// Every source file after the change.
    pub known: &'a BTreeSet<String>,
    pub build: &'a Build,
    pub graph: &'a graph::Graph,
}

fn issue(rule: &str, file: &str, line: usize, text: [&str; 3]) -> Issue {
    let [title, evidence, action] = text.map(str::to_owned);
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        rule: rule.into(),
        file: file.into(),
        line,
        title,
        evidence,
        action,
    }
}

fn test(file: &str) -> bool {
    graph::test_path(file) || graph::test_candidate(file)
}

/// Code that helps tests, by the words of its path. A fake leaves out on
/// purpose what its tests don't need.
fn support(file: &str) -> bool {
    let bytes = file.as_bytes();
    let starts = |n: &usize| {
        let n = *n;
        let word = bytes[n].is_ascii_alphabetic();
        word && (n == 0
            || !bytes[n - 1].is_ascii_alphabetic()
            || bytes[n].is_ascii_uppercase() && bytes[n - 1].is_ascii_lowercase())
    };
    (0..bytes.len()).filter(starts).any(|n| {
        let rest = &file[n..];
        let end = rest[1..].find(|c: char| !c.is_ascii_lowercase());
        matches!(
            rest[..end.map_or(rest.len(), |end| end + 1)]
                .to_lowercase()
                .as_str(),
            "test"
                | "tests"
                | "testing"
                | "testkit"
                | "testutil"
                | "testutils"
                | "mock"
                | "mocks"
                | "fake"
                | "fakes"
                | "stub"
                | "stubs"
                | "fixture"
                | "fixtures"
                | "harness"
        )
    })
}

/// Code whose imports lead to files. Rust paths don't.
fn linked(file: &str) -> bool {
    (WebSyntax::default().supports(file) || file.ends_with(".py")) && !graph::declaration(file)
}

fn folder(file: &str) -> &str {
    file.rfind('/').map_or("", |n| &file[..=n])
}

impl Sides<'_> {
    /// The findings after the change and those that the base already had.
    pub fn find(&self) -> (Found, Found) {
        let mut reader = Reader::default();
        let mut found = Found::default();
        self.imports(&mut reader, &mut found);
        let shared = self.placeholders(self.after, self.graph, &mut reader, &mut found);
        self.untested(&shared, &mut reader, &mut found);
        let mut old = Found::default();
        self.placeholders(self.before, &self.old.graph, &mut reader, &mut old);
        (found, old)
    }

    fn lead(&self, file: &str, name: &str) -> Option<String> {
        self.build.resolve(file, name, self.known)
    }

    /// Imports of a file that only one part uses and that no contract names.
    fn imports(&self, reader: &mut Reader, found: &mut Found) {
        for file in self.changed.iter().filter(|file| linked(file)) {
            let Some(facts) = self.facts.get(file) else {
                continue;
            };
            let python = file.ends_with(".py");
            let leads: BTreeSet<_> = facts
                .imports
                .iter()
                .filter(|import| !import.types && (python || import.name.starts_with('.')))
                .filter_map(|import| Some((import.line, self.lead(file, &import.name)?)))
                .collect();
            for (line, target) in &leads {
                let Some(part) = self.plan.holder(target) else {
                    continue;
                };
                // Python runs a package before every module in it.
                let package = target.ends_with("/__init__.py")
                    && leads.iter().any(|(at, other)| {
                        at == line && other != target && other.starts_with(folder(target))
                    });
                // What only a test reads is not open to other code.
                let used =
                    |user: &String| !covers(&part.scope, user) && (!test(user) || test(file));
                // Tests may share what was written to help them.
                let help = |file: &str| test(file) || support(file);
                if package
                    || covers(&part.scope, file)
                    || self.plan.contract(target).is_some()
                    || help(target) && help(file)
                    || self.old.graph.importers(target).iter().any(used)
                    || !python && self.calls_nothing(file, *line, target, reader)
                {
                    continue;
                }
                let text = [
                    "An import reaches into another part",
                    &format!(
                        "This leads to {target}, which belongs to `{}`. No contract names it.",
                        part.id
                    ),
                    "Use a contract of that part. If none fits, say so instead of using this file.",
                ];
                let mut contracts = self.plan.contracts.clone();
                for contract in &mut contracts {
                    contract.files.retain(|file| covers(&part.scope, file));
                }
                contracts.retain(|contract| !contract.files.is_empty());
                found.list.push((
                    issue(PRIVATE, file, *line, text),
                    Duty {
                        part: part.id.clone(),
                        about: About::Import(target.clone()),
                        plan: Plan {
                            contracts,
                            parts: vec![Part {
                                tests: Default::default(),
                                ..part.clone()
                            }],
                        },
                    },
                ));
            }
        }
    }

    /// Does this import only name types? TypeScript drops those, marked or not.
    fn calls_nothing(&self, file: &str, line: usize, target: &str, reader: &mut Reader) -> bool {
        let (Some(source), Some(module)) = (self.after.get(file), self.after.get(target)) else {
            return false;
        };
        let Some(names) = reader.taken(file, source, line) else {
            return false;
        };
        let types = reader.types(target, module);
        names.iter().all(|name| types.contains(name))
    }

    /// Code of a part that still stands in for an implementation. Returns what
    /// each file shows, because the tests need it too.
    fn placeholders<'f>(
        &'f self,
        files: &Tree,
        graph: &graph::Graph,
        reader: &mut Reader,
        found: &mut Found,
    ) -> BTreeMap<&'f str, Shared> {
        let mut all = BTreeMap::new();
        let code = |file: &str| linked(file) || file.ends_with(".rs");
        for file in self.changed.iter().filter(|file| code(file) && !test(file)) {
            let (Some(part), Some(text)) = (self.plan.writer(file), files.get(file)) else {
                continue;
            };
            let promised = self.plan.contract(file).is_some();
            if support(file) && !promised {
                continue;
            }
            let Some(shared) = reader.shared(file, text) else {
                continue;
            };
            for stub in &shared.stubs {
                found
                    .settled
                    .insert(("quality.stub", file.clone(), stub.line));
                let mut users = graph.importers(file).iter().chain([file]);
                let extended = stub.class.as_ref().is_some_and(|class| {
                    users.any(|user| {
                        let text = files.get(user);
                        text.is_some_and(|text| reader.bases(user, text).contains(class))
                    })
                });
                let (about, evidence) = match stub.kind {
                    _ if extended => continue,
                    Kind::Abstract => continue,
                    Kind::Said => (
                        About::Placeholder,
                        "This code still says that it is not implemented.",
                    ),
                    Kind::Fails => (
                        About::Failure,
                        "This function still only fails, as it did before the part started.",
                    ),
                };
                let text = [
                    "Code that a part has to write is still a placeholder",
                    &format!("`{}` has to write this file. {evidence}", part.id),
                    "Implement it. Keep the names that the other parts rely on.",
                ];
                let own = |scope| Part {
                    id: part.id.clone(),
                    scope,
                    ..Default::default()
                };
                let plan = if promised {
                    Plan {
                        contracts: vec![Contract {
                            files: vec![file.clone()],
                            owner: part.id.clone(),
                        }],
                        parts: vec![own(vec![])],
                    }
                } else {
                    Plan {
                        contracts: vec![],
                        parts: vec![own(vec![file.clone()])],
                    }
                };
                found.list.push((
                    issue(STUB, file, stub.line, text),
                    Duty {
                        part: part.id.clone(),
                        about,
                        plan,
                    },
                ));
            }
            all.insert(file.as_str(), shared);
        }
        all
    }

    /// Contracts that no test of their own part runs.
    fn untested(&self, shared: &BTreeMap<&str, Shared>, reader: &mut Reader, found: &mut Found) {
        for part in &self.plan.parts {
            let mut reach = None;
            for contract in self.plan.contracts.iter().filter(|c| c.owner == part.id) {
                let mut code = shared.iter().filter(|(file, shared)| {
                    shared.code && linked(file) && !support(file) && covers(&contract.files, file)
                });
                let Some((first, _)) = code.next() else {
                    continue;
                };
                let text = self.after.get(first);
                if text.is_some_and(|text| text.contains("import.meta.vitest")) {
                    continue;
                }
                let reach = reach.get_or_insert_with(|| self.reach(part, reader));
                let Some(reach) = reach else { continue };
                let files = self.known.iter().filter(|f| covers(&contract.files, f));
                let files: Vec<_> = files.collect();
                let run = files.iter().any(|file| reach.has(file));
                // This knows more about these files than the ordinary rule.
                let settled = files
                    .iter()
                    .filter(|file| !run || reach.files.contains(**file));
                let settled = settled.map(|file| ("testing.no-import", (*file).clone(), 1));
                found.settled.extend(settled);
                if run {
                    continue;
                }
                let text = [
                    "The tests of a part never run its contract",
                    &format!(
                        "No test of `{}` imports this contract, or each one replaces it.",
                        part.id
                    ),
                    "Add a test that calls the contract itself and checks the result.",
                ];
                found.list.push((
                    issue(UNTESTED, first, 1, text),
                    Duty {
                        part: part.id.clone(),
                        about: About::Tests,
                        plan: Plan {
                            contracts: vec![contract.clone()],
                            parts: vec![part.clone()],
                        },
                    },
                ));
            }
        }
    }

    /// The tests that a part wrote. `None` if one of them can't be read.
    fn tests(&self, part: &Part) -> Option<BTreeSet<&str>> {
        let mut tests = BTreeSet::new();
        for entry in &part.tests.files {
            let own = std::slice::from_ref(entry);
            tests.extend(self.known.iter().filter(|file| covers(own, file)));
            // A test that nobody wrote runs nothing. One that this review
            // can't read may run anything.
            let hidden = self.excluded.iter().any(|file| covers(own, file));
            if hidden || !entry.ends_with('/') && !linked(entry) {
                return None;
            }
        }
        let own = |file: &&String| test(file) && covers(&part.scope, file);
        tests.extend(self.known.iter().filter(own));
        // Pytest loads these without an import.
        let python: BTreeSet<_> = tests
            .iter()
            .filter(|file| file.ends_with(".py"))
            .flat_map(|file| file.match_indices('/').map(|(n, _)| &file[..=n]))
            .collect();
        let shared = python
            .into_iter()
            .chain([""])
            .filter_map(|folder| self.known.get(&format!("{folder}conftest.py")));
        tests.extend(shared);
        let tests: BTreeSet<_> = tests.into_iter().map(String::as_str).collect();
        tests
            .iter()
            .all(|file| linked(file) && self.readable(file))
            .then_some(tests)
    }

    fn readable(&self, file: &str) -> bool {
        let broken = |facts: &Facts| facts.issues.iter().any(|i| i.rule == "syntax.parse");
        self.facts.get(file).is_some_and(|facts| !broken(facts))
    }

    /// What the tests of a part run, as far as imports show it. `None` if
    /// they can run code that no import shows.
    fn reach(&self, part: &Part, reader: &mut Reader) -> Option<Reach> {
        let mut names = BTreeSet::new();
        // The files that each test starts from, by what it replaces.
        let mut starts = BTreeMap::<BTreeSet<String>, BTreeSet<String>>::new();
        for test in self.tests(part)? {
            let uses = reader.uses(test, self.after.get(test)?)?;
            let imports = &self.facts.get(test)?.imports;
            if uses.asks || imports.iter().any(|import| outside(&import.name)) {
                return None;
            }
            names.extend(uses.names);
            let lead = |name: &String| self.lead(test, name);
            let replaced = uses.replaced.iter().filter_map(lead).collect();
            let start = starts.entry(replaced).or_default();
            start.insert(test.to_owned());
            start.extend(uses.actual.iter().filter_map(lead));
        }
        let mut edges = BTreeMap::new();
        let mut files = BTreeSet::new();
        for (replaced, start) in starts {
            files.extend(self.walk(start, &replaced, &mut edges)?);
        }
        Some(Reach { files, names })
    }

    /// Follow imports, but not into what a test replaces.
    fn walk(
        &self,
        start: BTreeSet<String>,
        replaced: &BTreeSet<String>,
        edges: &mut BTreeMap<String, Option<Rc<[String]>>>,
    ) -> Option<BTreeSet<String>> {
        let mut stack: Vec<_> = start.iter().cloned().collect();
        let mut seen = start;
        while let Some(file) = stack.pop() {
            let next = edges
                .entry(file)
                .or_insert_with_key(|file| self.edges(file))
                .clone()?;
            for target in next.iter() {
                if !replaced.contains(target) && seen.insert(target.clone()) {
                    stack.push(target.clone());
                }
            }
        }
        Some(seen)
    }

    /// The files that run with this one. `None` if an import could lead to a
    /// file of the project, but nobody can tell which one.
    fn edges(&self, file: &str) -> Option<Rc<[String]>> {
        let imports = &self.facts.get(file)?.imports;
        let imports = imports.iter().filter(|import| !import.types);
        let (mut next, mut lost) = (vec![], vec![]);
        for import in imports {
            match self.lead(file, &import.name) {
                Some(target) => next.push((import.line, target)),
                None if self.unclear(file, &import.name) => lost.push(import.line),
                None => {}
            }
        }
        // "from app.store import save" names a module and something in it.
        let python = file.ends_with(".py");
        let clear = |line: &usize| python && next.iter().any(|(at, _)| at == line);
        if !lost.iter().all(clear) {
            return None;
        }
        // Python also runs every package that a module is in.
        let packages = file.match_indices('/').filter(|_| python);
        let packages = packages.map(|(n, _)| format!("{}__init__.py", &file[..=n]));
        let packages = packages.filter(|package| self.known.contains(package));
        let next = next.into_iter().map(|(_, target)| target);
        Some(next.chain(packages).collect())
    }

    /// Does this name look like something of the project's own?
    fn unclear(&self, file: &str, name: &str) -> bool {
        if self.build.resolve(file, name, self.excluded).is_some() {
            return true;
        }
        if name.starts_with('.') || name.starts_with("file:") {
            return false;
        }
        let first = if file.ends_with(".py") {
            let name = name.rsplit(':').next().unwrap_or(name);
            name.split('.').next()
        } else {
            name.split('/').next()
        };
        let Some(first) = first.filter(|first| !first.is_empty()) else {
            return true;
        };
        if first.starts_with(['~', '#', '$']) || first == "@" {
            return true;
        }
        // A folder next to this file or next to a folder it is in.
        let near = |parent: &str| {
            let folder = format!("{parent}{first}/");
            let mut after = self.known.range(folder.clone()..);
            after.next().is_some_and(|file| file.starts_with(&folder))
        };
        near("") || file.match_indices('/').any(|(n, _)| near(&file[..=n]))
    }
}

/// Programs and servers run code that the test does not import.
fn outside(name: &str) -> bool {
    let name = name.strip_prefix("node:").unwrap_or(name);
    let python = name.split('.').next().unwrap_or(name);
    matches!(
        name.trim_start_matches('@').split('/').next(),
        Some(
            "child_process"
                | "execa"
                | "zx"
                | "worker_threads"
                | "http"
                | "https"
                | "http2"
                | "net"
                | "undici"
                | "axios"
                | "got"
                | "ky"
                | "node-fetch"
                | "ws"
                | "supertest"
                | "playwright"
                | "puppeteer"
                | "cypress"
                | "webdriverio"
        )
    ) || matches!(
        python,
        "subprocess"
            | "requests"
            | "httpx"
            | "aiohttp"
            | "urllib"
            | "socket"
            | "selenium"
            | "importlib"
            | "runpy"
    )
}

/// What the tests of one part run.
struct Reach {
    files: BTreeSet<String>,
    /// Words of the tests that can name a file, such as a program to start.
    names: BTreeSet<String>,
}

impl Reach {
    fn has(&self, file: &str) -> bool {
        self.files.contains(file) || self.names.iter().any(|name| named(name, file))
    }
}

/// Could this path, address or module name mean the file?
fn named(name: &str, file: &str) -> bool {
    let mut parts = file.rsplit('/');
    let last = parts.next().unwrap_or(file);
    let stem = last.split('.').next().unwrap_or(last);
    let stem = match stem {
        "index" | "__init__" | "route" | "page" | "main" | "mod" => parts.next().unwrap_or(stem),
        _ => stem,
    };
    name.split(['/', '.', ':', '#']).any(|part| part == stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_shows_that_code_only_helps_tests() {
        for file in [
            "apps/server/testkit/Adapter.ts",
            "src/Adapter.testkit.ts",
            "src/updatesTestHarness.ts",
            "src/fakeStore.ts",
            "src/store.mock.ts",
            "src/StubAdapter.ts",
            "packages/db-testing/src/index.ts",
            "app/db_fixtures.py",
        ] {
            assert!(support(file), "{file}");
        }
        for file in [
            "src/latest.ts",
            "src/contest/index.ts",
            "src/attestation.ts",
            "src/testimonials.tsx",
            "src/smocks.ts",
            "src/fakery.ts",
            "src/fäke.ts",
            "",
        ] {
            assert!(!support(file), "{file}");
        }
    }
}
