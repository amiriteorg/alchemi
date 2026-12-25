//! Rules about what the parts of a team agreed on. One file alone can't show
//! these. They need the plan, the base and where the imports lead.
mod reach;

use super::{Files, Linked, Rules, Tree, graph};
use crate::{
    audit::{layer::Layer, syntax::Facts},
    sources,
};
use alchemi_adapters::{
    AnalyzerAdapter, WebSyntax,
    contracts::{self, Kind, Reader, Shared},
    review::Import,
};
use alchemi_core::{
    audit::{Issue, Priority},
    plan::{Contract, Part, Plan, covers},
};
use alchemi_graph::build::Build;
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const PRIVATE: &str = "parts.private-import";
pub(super) const STUB: &str = "parts.open-stub";
pub(super) const UNTESTED: &str = "parts.untested-contract";

/// What a finding of these rules is about.
pub(super) struct Duty {
    /// The part that has to write the file, or whose own file was imported.
    /// If no part has to write it, whoever joins them does.
    pub part: Option<String>,
    pub about: About,
    /// The plan, as far as this one finding needs it.
    pub plan: Plan,
}

#[derive(PartialEq)]
pub(super) enum About {
    /// Somebody else imported this file of the part, or only these names.
    Import(String, Option<BTreeSet<String>>),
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
            if let Some(entry) = overlap(&part.scope, &other.scope) {
                bail!(
                    "the plan has {entry:?} in the scope of both {:?} and {:?}",
                    other.id,
                    part.id
                );
            }
        }
    }
    for (n, contract) in plan.contracts.iter().enumerate() {
        super::gate::owner(&contract.owner)
            .with_context(|| format!("contract of {:?} in the plan", contract.owner))?;
        contract.files.iter().try_for_each(path)?;
        let earlier = plan.contracts[..n].iter();
        for other in earlier.filter(|other| other.owner != contract.owner) {
            if let Some(entry) = overlap(&contract.files, &other.files) {
                bail!(
                    "the plan has {entry:?} in contracts of both {:?} and {:?}",
                    other.owner,
                    contract.owner
                );
            }
        }
    }
    Ok(plan)
}

/// An entry of one list that the other one covers too.
fn overlap<'a>(one: &'a [String], two: &'a [String]) -> Option<&'a String> {
    let inside = |a: &'a [String], b: &[String]| a.iter().find(|entry| covers(b, entry));
    inside(one, two).or_else(|| inside(two, one))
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

/// Files that only another branch has. An import can name one all the same.
pub(super) struct Away<'a> {
    files: &'a Files,
    facts: BTreeMap<String, Facts>,
    /// Every source file, as if this branch had them too.
    known: BTreeSet<String>,
}

impl<'a> Away<'a> {
    /// `None` if the snapshot has all of these files itself.
    pub fn new(
        files: &'a Files,
        after: &Tree,
        known: &BTreeSet<String>,
        rules: &Rules,
    ) -> Option<Self> {
        let missing = files.iter().filter(|(file, _)| !after.contains_key(file));
        let missing: Vec<_> = missing.collect();
        (!missing.is_empty()).then(|| Self {
            files,
            facts: rules.read(&missing),
            known: known.iter().chain(files.keys()).cloned().collect(),
        })
    }
}

/// Both snapshots of a comparison, as far as these rules look at them.
pub(super) struct Sides<'a> {
    pub plan: &'a Plan,
    pub before: &'a Tree<'a>,
    pub after: &'a Tree<'a>,
    pub away: Option<&'a Away<'a>>,
    pub changed: &'a BTreeSet<String>,
    /// Files that exist after the change, but that nobody read.
    pub unread: &'a BTreeSet<String>,
    pub old: &'a Linked,
    /// What the ordinary rules found after the change.
    pub issues: &'a [Issue],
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

/// Does a package of this name run tests? Only code for tests takes one.
fn runner(name: &str) -> bool {
    let last = name.rsplit(['/', ':']).next().unwrap_or(name);
    let python = name.split('.').next().unwrap_or(name);
    let names = ["test", "vitest", "mocha", "ava", "tape", "uvu", "qunit"];
    names.iter().any(|name| last.eq_ignore_ascii_case(name))
        || name == "@jest/globals"
        || matches!(python, "pytest" | "unittest")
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
        let after = (self.after, self.graph, self.issues);
        let shared = self.placeholders(after, &mut reader, &mut found);
        self.untested(&shared, &mut reader, &mut found);
        let mut old = Found::default();
        let before = (self.before, &self.old.graph, self.old.issues.as_slice());
        self.placeholders(before, &mut reader, &mut old);
        (found, old)
    }

    fn lead(&self, file: &str, name: &str) -> Option<String> {
        self.build.resolve(file, name, self.known)
    }

    /// Is this a test? Settings can choose any name for one, but it takes its
    /// test runner from outside of the project.
    fn test(&self, file: &str) -> bool {
        let runs = |import: &Import| {
            runner(&import.name) && !import.types && self.lead(file, &import.name).is_none()
        };
        let away = || self.away?.facts.get(file);
        let facts = || self.facts.get(file).or_else(away);
        test(file) || facts().is_some_and(|facts| facts.imports.iter().any(runs))
    }

    /// Where an import leads, unless the project offers that under its name.
    /// If it leads nowhere, it can name a file that only another branch has.
    fn reach_in(&self, file: &str, name: &str) -> Option<String> {
        let path = file.ends_with(".py") || name.starts_with('.');
        let lead = |known: &BTreeSet<String>| {
            if path {
                return Some((self.build.resolve(file, name, known)?, false));
            }
            let lead = self.build.lead(file, name, known)?;
            Some((lead.target?, lead.offered))
        };
        let away = || lead(&self.away?.known);
        let (target, offered) = lead(self.known).or_else(away)?;
        (!offered).then_some(target)
    }

    /// Imports of a file that only one part uses and that no contract names.
    fn imports(&self, reader: &mut Reader, found: &mut Found) {
        for file in self.changed.iter().filter(|file| linked(file)) {
            let Some(facts) = self.facts.get(file) else {
                continue;
            };
            let leads: BTreeSet<_> = facts
                .imports
                .iter()
                .filter(|import| !import.types)
                .filter_map(|import| Some((import.line, self.reach_in(file, &import.name)?)))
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
                let help = |file: &str| self.test(file) || support(file);
                if package
                    || covers(&part.scope, file)
                    || self.plan.contract(target).is_some()
                    || help(target) && help(file)
                    || self.old.graph.importers(target).iter().any(used)
                {
                    continue;
                }
                let names = self.taken(file, *line, target, reader);
                let names = names.map(|names| self.values(names, target, reader));
                if names.as_ref().is_some_and(BTreeSet::is_empty) {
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
                        part: Some(part.id.clone()),
                        about: About::Import(target.clone(), names),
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

    /// The names that an import takes from a file. `None` if it takes all of it.
    fn taken(
        &self,
        file: &str,
        line: usize,
        target: &str,
        reader: &mut Reader,
    ) -> Option<BTreeSet<String>> {
        if !file.ends_with(".py") {
            let module = |name: &str| self.reach_in(file, name).as_deref() == Some(target);
            return reader.taken(file, self.after.get(file)?, line, module);
        }
        let imports = self.facts.get(file)?.imports.iter();
        let here = imports.filter(|import| import.line == line);
        let names: Vec<_> = here.map(|import| import.name.as_str()).collect();
        contracts::members(&names, target, |name| self.reach_in(file, name))
    }

    /// The names that are more than a type. TypeScript drops the others, marked
    /// or not.
    fn values(
        &self,
        names: BTreeSet<String>,
        target: &str,
        reader: &mut Reader,
    ) -> BTreeSet<String> {
        let away = || self.away?.files.get(target);
        match self.after.get(target).or_else(away) {
            Some(module) => &names - &reader.types(target, module),
            None => names,
        }
    }

    /// Code that still stands in for an implementation. Returns what each
    /// changed file shows, because the tests need it too.
    fn placeholders<'f>(
        &'f self,
        (files, graph, issues): (&Tree, &graph::Graph, &'f [Issue]),
        reader: &mut Reader,
        found: &mut Found,
    ) -> BTreeMap<&'f str, Shared> {
        let mut all = BTreeMap::new();
        let code = |file: &str| linked(file) || file.ends_with(".rs");
        // An old one goes by the same rule in every commit, or it could pass
        // for a new one that is somewhere else.
        let old = issues.iter().filter(|issue| issue.rule == "quality.stub");
        let old = old.map(|issue| &issue.file);
        let listed: BTreeSet<_> = self.changed.iter().chain(old).collect();
        // Many placeholders can share the files that import them.
        let mut parents = BTreeMap::new();
        for file in listed.into_iter().filter(|file| code(file) && !test(file)) {
            let Some(text) = files.get(file) else {
                continue;
            };
            let writer = self.plan.writer(file);
            let contract = self.plan.contract(file);
            if support(file) && contract.is_none() {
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
                        let parents = parents.entry(user).or_insert_with(|| {
                            let text = files.get(user);
                            text.map_or_else(BTreeSet::new, |text| reader.bases(user, text))
                        });
                        parents.contains(class)
                    })
                });
                let (about, evidence) = match stub.kind {
                    _ if extended => continue,
                    Kind::Abstract => continue,
                    Kind::Said => (
                        About::Placeholder,
                        "This code still says that it is not implemented.",
                    ),
                    // Nobody else had to change it, so it can be meant.
                    Kind::Fails if writer.is_none() => continue,
                    Kind::Fails => (
                        About::Failure,
                        "This function still only fails, as it did before the part started.",
                    ),
                };
                // The evidence recognizes a placeholder that moved, also to a
                // file that somebody else has to write.
                let (title, action) = match writer {
                    Some(part) => (
                        &*format!(
                            "Code that `{}` has to write is still a placeholder",
                            part.id
                        ),
                        "Implement it. Keep the names that the other parts rely on.",
                    ),
                    None => (
                        "Nobody finished a placeholder",
                        "No part has to write this file, so implement it here. Keep the names that the parts rely on.",
                    ),
                };
                let text = [title, evidence, action];
                let file = file.clone();
                let own = writer.filter(|_| contract.is_none());
                let plan = Plan {
                    contracts: contract
                        .map(|contract| Contract {
                            files: vec![file.clone()],
                            owner: contract.owner.clone(),
                        })
                        .into_iter()
                        .collect(),
                    // A plan without any part is not valid.
                    parts: vec![Part {
                        id: writer.unwrap_or(&self.plan.parts[0]).id.clone(),
                        scope: own.map(|_| file.clone()).into_iter().collect(),
                        ..Default::default()
                    }],
                };
                found.list.push((
                    issue(STUB, &file, stub.line, text),
                    Duty {
                        part: writer.map(|part| part.id.clone()),
                        about,
                        plan,
                    },
                ));
            }
            if self.changed.contains(file) {
                all.insert(file.as_str(), shared);
            }
        }
        all
    }

    /// Contracts that no test of their own part runs.
    fn untested(&self, shared: &BTreeMap<&str, Shared>, reader: &mut Reader, found: &mut Found) {
        let mut walker = None;
        for part in &self.plan.parts {
            let mut reach = None;
            for contract in self.plan.contracts.iter().filter(|c| c.owner == part.id) {
                let mut code = shared.iter().filter(|(file, shared)| {
                    let code = shared.code && linked(file) && covers(&contract.files, file);
                    code && !support(file) && !self.test(file)
                });
                let Some((first, _)) = code.next() else {
                    continue;
                };
                let text = self.after.get(first);
                if text.is_some_and(|text| text.contains("import.meta.vitest")) {
                    continue;
                }
                let walker = walker.get_or_insert_with(|| reach::Walker::new(self));
                let reach = reach.get_or_insert_with(|| walker.reach(part, reader));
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
                        part: Some(part.id.clone()),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_code_for_tests_takes_a_test_runner() {
        for name in [
            "vitest",
            "@effect/vitest",
            "@jest/globals",
            "node:test",
            "bun:test",
            "@playwright/test",
            "@alchemy.run/test/Vitest",
            "mocha",
            "pytest",
            "unittest.mock",
        ] {
            assert!(runner(name), "{name}");
        }
        for name in [
            "vitest/config",
            "test-kit",
            "contest",
            "@test/globals",
            "react",
            "os.test",
            "",
        ] {
            assert!(!runner(name), "{name}");
        }
    }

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
