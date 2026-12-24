//! What the tests of a part run, as far as imports show it.
use super::{Sides, linked, test};
use crate::audit::syntax::Facts;
use alchemi_adapters::contracts::Reader;
use alchemi_core::plan::{Part, covers};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// What the tests of one part run.
pub(super) struct Reach {
    pub files: BTreeSet<String>,
    /// Words of the tests that can name a file, such as a program to start.
    names: BTreeSet<String>,
}

impl Reach {
    pub fn has(&self, file: &str) -> bool {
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

impl Sides<'_> {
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
    pub(super) fn reach(&self, part: &Part, reader: &mut Reader) -> Option<Reach> {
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
