//! What the tests of a part run, as far as imports show it.
use super::{Sides, folder, linked, support};
use crate::audit::{layer::Tree, syntax::Facts};
use alchemi_adapters::contracts::{Load, Reader, Uses};
use alchemi_core::plan::{Part, covers};
use alchemi_graph::imports::relative;
use serde_json::Value;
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
            let hidden = self.unread.iter().any(|file| covers(own, file));
            if hidden || !entry.ends_with('/') && !linked(entry) {
                return None;
            }
        }
        let own = |file: &&String| covers(&part.scope, file) && self.test(file);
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
}

/// What runs with a file.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Next {
    File(String),
    /// Every module whose path starts like this, in Python or in a script.
    Below(String, bool),
}

/// Follows the imports of tests. A file leads to the same ones from every test.
pub(super) struct Walker<'a> {
    sides: &'a Sides<'a>,
    names: Names<'a>,
    edges: BTreeMap<String, Option<Rc<[Next]>>>,
}

impl<'a> Walker<'a> {
    pub fn new(sides: &'a Sides<'a>) -> Self {
        Self {
            sides,
            names: Names::read(sides),
            edges: BTreeMap::new(),
        }
    }

    /// What the tests of a part run, as far as imports show it. `None` if
    /// they can run code that no import shows.
    pub fn reach(&mut self, part: &Part, reader: &mut Reader) -> Option<Reach> {
        let tests = self.sides.tests(part)?;
        let mut names = BTreeSet::new();
        // The files that each test starts from, by what it replaces.
        let mut starts = BTreeMap::<BTreeSet<String>, BTreeSet<String>>::new();
        for test in &tests {
            let uses = self.uses(test, reader)?;
            let lead = |name: &String| self.sides.lead(test, name);
            let replaced = uses.replaced.iter().filter_map(lead).collect();
            let start = starts.entry(replaced).or_default();
            start.insert((*test).to_owned());
            start.extend(uses.actual.iter().chain(&uses.names).filter_map(lead));
            names.extend(uses.names);
        }
        let mut files = BTreeSet::new();
        for (replaced, start) in starts {
            files.extend(self.walk(start, &replaced, reader)?);
        }
        // What helps a test can start a program as well.
        let help = |file: &&String| {
            !tests.contains(file.as_str()) && (self.sides.test(file) || support(file))
        };
        for file in files.iter().filter(help) {
            names.extend(self.uses(file, reader)?.names);
        }
        Some(Reach { files, names })
    }

    /// How a test runs other code. `None` if nobody can tell.
    fn uses(&self, test: &str, reader: &mut Reader) -> Option<Uses> {
        let imports = &self.sides.facts.get(test)?.imports;
        let uses = reader.uses(test, self.sides.after.get(test)?)?;
        let mut run = imports.iter().filter(|import| !import.types);
        let hidden = uses.asks || run.any(|import| outside(&import.name));
        (!hidden).then_some(uses)
    }

    /// Follow imports, but not into what a test replaces.
    fn walk(
        &mut self,
        start: BTreeSet<String>,
        replaced: &BTreeSet<String>,
        reader: &mut Reader,
    ) -> Option<BTreeSet<String>> {
        let mut stack: Vec<_> = start.iter().cloned().collect();
        let mut seen = start;
        let mut folders = BTreeSet::new();
        while let Some(file) = stack.pop() {
            let next = match self.edges.get(&file) {
                Some(next) => next.clone(),
                None => {
                    let next = self.edges(&file, reader);
                    self.edges.insert(file, next.clone());
                    next
                }
            };
            let mut visit = |target: &String| {
                if !replaced.contains(target) && seen.insert(target.clone()) {
                    stack.push(target.clone());
                }
            };
            for next in next?.iter() {
                match next {
                    Next::File(target) => visit(target),
                    // Many files can lead to the same large folder.
                    Next::Below(..) if !folders.insert(next.clone()) => {}
                    Next::Below(start, python) => self.below(start, *python).for_each(&mut visit),
                }
            }
        }
        Some(seen)
    }

    /// What runs with this file. `None` if it could run a file of the project,
    /// but nobody can tell which one.
    fn edges(&self, file: &str, reader: &mut Reader) -> Option<Rc<[Next]>> {
        if !self.sides.readable(file) {
            return None;
        }
        let python = file.ends_with(".py");
        let imports = self.sides.facts.get(file)?.imports.iter();
        let mut names: Vec<_> = imports
            .filter(|import| !import.types)
            .map(|import| (import.line, import.name.clone()))
            .collect();
        if let Some(jsx) = self.sides.after.get(file).and_then(|text| jsx(text)) {
            names.extend(
                ["jsx-runtime", "jsx-dev-runtime"].map(|name| (0, format!("{jsx}/{name}"))),
            );
        }
        let (mut next, mut lost) = (vec![], vec![]);
        for (line, name) in names {
            match self.sides.lead(file, &name) {
                Some(target) => next.push((line, target)),
                None if self.unclear(file, &name) => lost.push(line),
                None => {}
            }
        }
        // "from app.store import save" names a module and something in it.
        let clear = |line: &usize| python && next.iter().any(|(at, _)| at == line);
        if !lost.iter().all(clear) {
            return None;
        }
        // Python also runs every package that a module is in.
        let packages = file.match_indices('/').filter(|_| python);
        let packages = packages.map(|(n, _)| format!("{}__init__.py", &file[..=n]));
        let packages = packages.filter(|package| self.sides.known.contains(package));
        let next = next.into_iter().map(|(_, target)| target);
        let mut next: Vec<_> = next.chain(packages).map(Next::File).collect();
        for load in reader.loads(file, self.sides.after.get(file)?)? {
            next.extend(self.loaded(file, &load)?);
        }
        Some(next.into())
    }

    /// What code can load without an import statement. The outer `None` means
    /// that nobody can tell.
    fn loaded(&self, file: &str, load: &Load) -> Option<Option<Next>> {
        let python = file.ends_with(".py");
        let start = match load {
            Load::Any => return None,
            // A path need not lead to code.
            Load::Named(path) if !python => {
                let target = self.sides.lead(file, &format!("./{path}"));
                return Some(target.filter(|_| linked(path)).map(Next::File));
            }
            Load::Named(name) => {
                let target = self.sides.lead(file, name);
                let clear = target.is_some() || !self.unclear(file, name);
                return clear.then(|| target.map(Next::File));
            }
            Load::Starts(start) => start,
        };
        let path = if python && start.starts_with('.') {
            let name = start.trim_start_matches('.');
            let mut package = folder(file);
            for _ in name.len() + 1..start.len() {
                package = folder(package.strip_suffix('/')?);
            }
            format!("{package}{}", name.replace('.', "/"))
        } else if python {
            let (package, rest) = start.rsplit_once('.')?;
            let Some(target) = self.sides.lead(file, package) else {
                return (!self.unclear(file, package)).then_some(None);
            };
            format!("{}{rest}", target.strip_suffix("__init__.py")?)
        } else if start.starts_with('.') {
            let (path, rest) = start.rsplit_once('/')?;
            let folder = relative(file, path)?;
            let end = if folder.is_empty() { "" } else { "/" };
            format!("{folder}{end}{rest}")
        } else {
            return self.names.foreign(file, start).then_some(None);
        };
        Some(Some(Next::Below(path, python)))
    }

    /// The modules whose path starts like this. A test is none.
    fn below(&self, start: &str, python: bool) -> impl Iterator<Item = &'a String> {
        let sides = self.sides;
        let known = sides.known.range(start.to_owned()..);
        let below = known.take_while(move |file| file.starts_with(start));
        let code = below.filter(move |file| linked(file) && file.ends_with(".py") == python);
        code.filter(|file| !sides.test(file))
    }

    /// Could this name lead to something of the project's own?
    fn unclear(&self, file: &str, name: &str) -> bool {
        let sides = self.sides;
        if sides.build.named(file, name, sides.unread).is_some() {
            return true;
        }
        if file.ends_with(".py") {
            // Nothing comes first in a relative name. If that leads to no file,
            // a build writes a version or compiled code there.
            let module = name.rsplit(':').next().unwrap_or(name);
            let first = module.split('.').next().unwrap_or(module);
            return self.names.python.contains(first) || first == "django";
        }
        !data(name) && (name.starts_with('.') || !self.names.foreign(file, name))
    }
}

/// What a name in an import can mean in this project.
struct Names<'a> {
    /// The folders and modules with Python code.
    python: BTreeSet<&'a str>,
    /// What each manifest takes from elsewhere, by its folder.
    packages: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Names<'a> {
    fn read(sides: &'a Sides) -> Self {
        let python = sides.known.iter().chain(sides.unread);
        let python = python.filter_map(|file| file.strip_suffix(".py"));
        Self {
            python: python.flat_map(|file| file.split('/')).collect(),
            packages: packages(sides.after),
        }
    }

    /// Does this name certainly lead out of the project? Any other one can be
    /// an alias, a package of a workspace or a folder.
    fn foreign(&self, file: &str, name: &str) -> bool {
        if let Some((scheme, _)) = name.split_once(':') {
            return matches!(
                scheme,
                "node" | "bun" | "npm" | "jsr" | "http" | "https" | "cloudflare"
            );
        }
        let mut ends = name.match_indices('/').map(|(n, _)| n);
        let end = ends.nth(usize::from(name.starts_with('@')));
        let package = &name[..end.unwrap_or(name.len())];
        let folders = file.match_indices('/').map(|(n, _)| &file[..=n]);
        let mut manifests = folders.chain([""]).filter_map(|f| self.packages.get(f));
        let node = NODE.split_whitespace().any(|name| name == package);
        node || manifests.any(|names| names.contains(package))
    }
}

fn packages(files: &Tree) -> BTreeMap<String, BTreeSet<String>> {
    let mut own = BTreeSet::new();
    let mut packages = BTreeMap::<_, BTreeSet<_>>::new();
    for (path, text) in files.all() {
        let folder = path.strip_suffix("package.json");
        let Some(folder) = folder.filter(|folder| folder.is_empty() || folder.ends_with('/'))
        else {
            continue;
        };
        let data: Value = serde_json::from_str(text).unwrap_or_default();
        own.extend(data["name"].as_str().map(str::to_owned));
        let lists = [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ];
        let entries = lists.iter().filter_map(|list| data[list].as_object());
        let local = ["workspace:", "file:", "link:", "portal:", ".", "/"];
        let taken = entries.flatten().filter(|(_, version)| {
            let version = version.as_str();
            version.is_some_and(|version| !local.iter().any(|kind| version.starts_with(kind)))
        });
        let names = taken.map(|(name, _)| name.clone()).collect();
        packages.insert(folder.to_owned(), names);
    }
    for names in packages.values_mut() {
        names.retain(|name| !own.contains(name));
    }
    packages
}

/// The module that JSX calls, if a comment names it.
fn jsx(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("@jsxImportSource")?;
    rest.split_whitespace().next()
}

/// Files that run nothing.
const DATA: &str = "css scss sass less json yaml yml toml csv xml sql graphql md txt html pdf \
    svg png jpg jpeg gif webp avif ico woff woff2 ttf otf mp3 mp4 wav webm ogg wasm node";

/// Is this no code? Any other file that is not here can come from a build or
/// from a language that this review does not read.
fn data(name: &str) -> bool {
    let path = name.split(['?', '#']).next().unwrap_or(name);
    let last = path.rsplit('/').next().unwrap_or(path);
    let end = last.rsplit_once('.').map(|(_, end)| end);
    end.is_some_and(|end| DATA.split_whitespace().any(|data| data == end))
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

/// Modules of Node that need no prefix.
const NODE: &str = "assert async_hooks buffer child_process cluster console constants crypto \
    dgram diagnostics_channel dns domain events fs http http2 https inspector module net os \
    path perf_hooks process punycode querystring readline repl stream string_decoder sys timers \
    tls trace_events tty url util v8 vm wasi worker_threads zlib";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_declared_package_certainly_leads_out_of_the_project() {
        let files = Tree::alone(&[
            (
                "package.json",
                r#"{"name":"root","devDependencies":{"vitest":"^4.0.0","@a/b":"npm:b@1"}}"#,
            ),
            (
                "web/package.json",
                r#"{"name":"@app/web","dependencies":{"react":"catalog:","@app/db":"1.0.0","root":"*"}}"#,
            ),
            (
                "db/package.json",
                r#"{"name":"@app/db","dependencies":{"x":"link:../x","y":"../y","z":"portal:../z","w":"/w"}}"#,
            ),
            (
                "kit/package.json",
                r#"{"peerDependencies":{"react":">=18"},"optionalDependencies":{"fsevents":"^2.0.0"}}"#,
            ),
            ("bad/package.json", "{"),
        ]);
        let names = Names {
            python: BTreeSet::new(),
            packages: packages(&files),
        };
        for (file, name, foreign) in [
            ("web/src/a.ts", "react", true),
            ("web/src/a.ts", "react/jsx-runtime", true),
            ("web/a.ts", "vitest", true),
            ("web/a.ts", "@a/b", true),
            ("web/a.ts", "@a/b/c/d", true),
            ("bad/a.ts", "vitest", true),
            ("a.ts", "node:sqlite", true),
            ("a.ts", "fs", true),
            ("a.ts", "fs/promises", true),
            ("a.ts", "https://esm.sh/x", true),
            ("a.ts", "react", false),
            ("db/a.ts", "react", false),
            ("web/a.ts", "@app/db", false),
            ("web/a.ts", "root/src/a", false),
            ("web/a.ts", "@a", false),
            ("web/a.ts", "@a/c", false),
            ("db/a.ts", "x", false),
            ("db/a.ts", "y", false),
            ("db/a.ts", "z", false),
            ("db/a.ts", "w", false),
            ("kit/a.ts", "react", true),
            ("kit/a.ts", "fsevents", true),
            ("a.ts", "virtual:pages", false),
            ("a.ts", "file:///a.ts", false),
            ("a.ts", "", false),
        ] {
            assert_eq!(names.foreign(file, name), foreign, "{name} in {file}");
        }
    }

    #[test]
    fn a_file_of_data_runs_nothing() {
        for name in [
            "./a.json",
            "../a/b.css?inline",
            "./x.test.svg#icon",
            "./.md",
        ] {
            assert!(data(name), "{name}");
        }
        for name in [
            "./a",
            "./a.js",
            "./a.vue",
            "./json",
            "./a.json/b",
            "./a.gen",
            ".",
            "..",
            "./a?x=.css",
        ] {
            assert!(!data(name), "{name}");
        }
    }

    #[test]
    fn a_comment_names_the_module_for_jsx() {
        assert_eq!(jsx("/** @jsxImportSource ../../jsx */"), Some("../../jsx"));
        assert_eq!(jsx("// @jsxImportSource preact\n"), Some("preact"));
        assert_eq!(jsx("<p />"), None);
    }
}
