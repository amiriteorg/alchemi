//! The targets of every package and the files that each of them has.
use super::{
    DEPTH, Module, Source, When, Work,
    features::Package,
    links::links,
    manifest::{Build, Manifest, Part, Target},
};
use crate::imports::relative;
use alchemi_core::audit::Issue;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Bound,
};

/// How often one file can be part of builds.
const PLACES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Library,
    /// A library that runs while others compile.
    Macro,
    Program,
    /// A test, an example or a benchmark.
    Test,
    Script,
}

pub(super) struct Root<'a> {
    pub package: usize,
    pub kind: Kind,
    file: &'a str,
    /// Cargo skips the target without these features.
    pub required: Vec<When>,
}

/// One way in which a file is part of a target.
pub(super) struct Place<'a> {
    pub file: &'a str,
    pub root: usize,
    /// The files of its modules are in a folder with its name, as for all but
    /// the first file, `mod.rs` and those with a `path` attribute.
    named: bool,
    /// The place of the file that names this one, and the scope there.
    parent: Option<(usize, usize)>,
    depth: usize,
}

pub struct Crates<'a> {
    pub(super) sources: &'a BTreeMap<&'a str, &'a Source>,
    pub(super) packages: Vec<Package<'a>>,
    pub(super) roots: Vec<Root<'a>>,
    pub(super) places: Vec<Place<'a>>,
    /// The places of each file. `None` if there are too many.
    pub(super) of: BTreeMap<&'a str, Option<Vec<usize>>>,
    /// Packages that only help with tests or with build scripts.
    helpers: BTreeMap<usize, Part>,
    pub(super) work: Work,
}

impl<'a> Crates<'a> {
    /// `manifests` has the text of every Cargo.toml by its folder.
    pub fn new(
        manifests: &'a BTreeMap<&'a str, &'a str>,
        sources: &'a BTreeMap<&'a str, &'a Source>,
    ) -> Self {
        let read: BTreeMap<&str, Manifest> = manifests
            .iter()
            .filter_map(|(folder, text)| Some((*folder, Manifest::read(text)?)))
            .collect();
        let mut crates = Self {
            sources,
            packages: Vec::new(),
            roots: Vec::new(),
            places: Vec::new(),
            of: BTreeMap::new(),
            helpers: BTreeMap::new(),
            work: Work(Work::ALL.into()),
        };
        let mut patched = BTreeSet::new();
        for (folder, manifest) in &read {
            let from = format!("{folder}Cargo.toml");
            let paths = manifest.patched();
            patched.extend(paths.filter_map(|to| relative(&from, &format!("{to}/Cargo.toml"))));
        }
        for (folder, manifest) in &read {
            if let Some(package) = &manifest.package {
                crates.targets(folder, manifest);
                crates.packages.push(Package {
                    folder,
                    builds: package.name.ends_with("-build"),
                    features: manifest.features(),
                    expected: manifest.expected(folder, &read),
                    links: links(folder, &read),
                    compiles: manifest.lib.as_ref().is_some_and(Target::compiles),
                    apart: manifest.apart(folder, &read),
                    patched: patched.contains(&format!("{folder}Cargo.toml")),
                });
            }
        }
        crates.helpers = crates.helpers();
        crates.walk();
        crates
    }

    /// Every problem that the files and the manifests show together.
    pub fn check(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        self.features(&mut issues);
        self.doubts(&mut issues);
        issues
    }

    fn known(&self, path: &str) -> Option<&'a str> {
        self.sources.get_key_value(path).map(|(path, _)| *path)
    }

    /// Find the first file of each target, as Cargo does.
    fn targets(&mut self, folder: &'a str, manifest: &Manifest) {
        let package = self.packages.len();
        let at = |path: &str| self.known(&relative(&format!("{folder}Cargo.toml"), path)?);
        let mut roots: BTreeMap<(&'a str, bool), Root<'a>> = BTreeMap::new();
        let mut add = |kind: Kind, file: Option<&'a str>, required: &[String]| {
            if let Some(file) = file {
                roots.entry((file, kind == Kind::Library)).or_insert(Root {
                    package,
                    kind,
                    file,
                    required: required.iter().cloned().map(When::Feature).collect(),
                });
            }
        };
        let settings = manifest.package.as_ref().expect("a package");
        let library = manifest.lib.as_ref();
        if library.is_some() || settings.autolib {
            let path = library.and_then(|lib| lib.path.as_deref());
            let kind = match library {
                Some(lib) if lib.compiles() => Kind::Macro,
                _ => Kind::Library,
            };
            add(kind, at(path.unwrap_or("src/lib.rs")), &[]);
        }
        match &settings.build {
            Some(Build::Used(false)) => {}
            Some(Build::Path(path)) => add(Kind::Script, at(path), &[]),
            Some(Build::Paths(paths)) => {
                paths
                    .iter()
                    .for_each(|path| add(Kind::Script, at(path), &[]));
            }
            _ => add(Kind::Script, at("build.rs"), &[]),
        }
        let groups: [(&[Target], bool, &str, Kind); 4] = [
            (&manifest.bin, settings.autobins, "src/bin/", Kind::Program),
            (
                &manifest.example,
                settings.autoexamples,
                "examples/",
                Kind::Test,
            ),
            (&manifest.test, settings.autotests, "tests/", Kind::Test),
            (
                &manifest.bench,
                settings.autobenches,
                "benches/",
                Kind::Test,
            ),
        ];
        for (targets, auto, dir, kind) in groups {
            for target in targets {
                let mut paths: Vec<String> = target.path.iter().cloned().collect();
                if let (None, Some(name)) = (&target.path, &target.name) {
                    paths = vec![format!("{dir}{name}.rs"), format!("{dir}{name}/main.rs")];
                    paths.extend((kind == Kind::Program).then(|| "src/main.rs".into()));
                }
                let first = paths.iter().find_map(|path| at(path));
                add(kind, first, &target.required_features);
            }
            if !auto {
                continue;
            }
            if kind == Kind::Program {
                add(kind, at("src/main.rs"), &[]);
            }
            let start = format!("{folder}{dir}");
            let below = (Bound::Included(start.as_str()), Bound::Unbounded);
            let below = self.sources.range::<str, _>(below);
            for (file, _) in below.take_while(|(file, _)| file.starts_with(&start)) {
                let name = &file[start.len()..];
                let name = name.strip_suffix("/main.rs").unwrap_or(name);
                add(kind, (!name.contains('/')).then_some(*file), &[]);
            }
        }
        self.roots.extend(roots.into_values());
    }

    /// Follow the modules of every target.
    fn walk(&mut self) {
        let first = self.roots.iter().enumerate().map(|(root, target)| Place {
            file: target.file,
            root,
            named: false,
            parent: None,
            depth: 0,
        });
        let mut open: VecDeque<_> = first.collect();
        while let Some(place) = open.pop_front() {
            let places = self
                .of
                .entry(place.file)
                .or_insert_with(|| Some(Vec::new()));
            if places.as_ref().is_some_and(|list| list.len() == PLACES) {
                *places = None;
            }
            let Some(places) = places else {
                continue;
            };
            let id = self.places.len();
            places.push(id);
            let modules = &self.sources[place.file].modules;
            if place.depth < DEPTH && self.work.on(100 * modules.len()) {
                for module in modules {
                    open.extend(self.file(&place, module).map(|file| Place {
                        file,
                        root: place.root,
                        named: module.path.is_none() && !file.ends_with("/mod.rs"),
                        parent: Some((id, module.scope)),
                        depth: place.depth + 1,
                    }));
                }
            }
            self.places.push(place);
        }
    }

    /// The file with the code of a module.
    pub(super) fn file(&self, place: &Place, module: &Module) -> Option<&'a str> {
        let (path, below) = self.sources[place.file].path(module)?;
        let own = place
            .file
            .strip_suffix(".rs")
            .filter(|_| place.named && below);
        // The last part of this only stands for a file.
        let from = own.map_or_else(|| place.file.to_owned(), |own| format!("{own}/x"));
        let known = |end: &str| self.known(&relative(&from, &format!("{path}{end}"))?);
        if module.path.is_some() {
            return known("");
        }
        known(".rs").or_else(|| known("/mod.rs"))
    }

    /// The conditions of a scope and of what is around it, and whether these
    /// are all of them. Those that always hold are left out.
    pub(super) fn conditions(
        &self,
        file: &str,
        scope: usize,
        place: Option<usize>,
    ) -> (Vec<&'a When>, bool) {
        let mut found = Vec::new();
        let mut all = true;
        let mut at = (file, scope, place);
        while found.len() <= DEPTH {
            let (file, mut scope, place) = at;
            let scopes = self.sources.get(file).map_or(&[][..], |one| &one.scopes);
            for step in 0.. {
                let Some(one) = scopes.get(scope).filter(|_| step <= DEPTH) else {
                    return (found, false);
                };
                all &= one.when.is_some();
                found.extend(one.when.as_ref().filter(|when| **when != When::ALWAYS));
                if scope == 0 {
                    break;
                }
                scope = one.parent;
            }
            let Some((parent, scope)) = place.and_then(|place| self.places[place].parent) else {
                return (found, all);
            };
            at = (self.places[parent].file, scope, Some(parent));
        }
        (found, false)
    }

    pub(super) fn root(&self, place: usize) -> &Root<'a> {
        &self.roots[self.places[place].root]
    }

    /// Whether some code only exists where a condition holds.
    fn needs(&self, file: &str, scope: usize, place: Option<usize>, name: &When) -> bool {
        let none = |one: &When| (one == name).then_some(false);
        let (known, _) = self.conditions(file, scope, place);
        known.iter().any(|when| when.holds(&none) == Some(false))
    }

    /// Whether a library has some code for more than build scripts, which have no
    /// better way to report an error than to panic.
    pub(super) fn library(&self, file: &str, scope: usize) -> bool {
        let script = When::Feature("build".into());
        let places = self.of.get(file).and_then(Option::as_ref);
        let mut places = places.into_iter().flatten();
        places.any(|&place| {
            let root = self.root(place);
            root.kind == Kind::Library
                && self.helpers.get(&root.package) != Some(&Part::Script)
                && !self.needs(file, scope, Some(place), &script)
        })
    }

    /// Whether some code is only there to test, as far as anybody can tell.
    pub(super) fn tests(&self, file: &str, scope: usize) -> bool {
        let test = When::test();
        match self.of.get(file) {
            Some(Some(places)) => places.iter().all(|&place| {
                let root = self.root(place);
                let helps = self.helpers.get(&root.package) == Some(&Part::Tests);
                match root.kind {
                    Kind::Test | Kind::Script => true,
                    Kind::Library | Kind::Macro if helps => true,
                    _ => self.needs(file, scope, Some(place), &test),
                }
            }),
            _ => self.needs(file, scope, None, &test),
        }
    }

    /// Find the libraries that only help with tests, such as "dev-utils", or
    /// with build scripts, such as "tonic-build".
    fn helpers(&self) -> BTreeMap<usize, Part> {
        let mut only = BTreeMap::new();
        for one in &self.packages {
            let tests = said(one.folder, TESTS);
            for link in &one.links {
                let part = if tests { Part::Tests } else { link.part };
                let all = only.entry(link.folder.as_str()).or_insert(Some(part));
                *all = all.filter(|all| *all == part);
            }
        }
        let packages = self.packages.iter().enumerate();
        let packages = packages.filter_map(|(at, one)| {
            let part = match only.get(one.folder).copied().flatten() {
                _ if one.builds => Part::Script,
                // Another product can also be good for a test.
                Some(Part::Tests) if !said(one.folder, HELPERS) => return None,
                part => part?,
            };
            Some((at, part))
        });
        packages.collect()
    }
}

/// Words in a path to code that is only there for tests.
pub(super) const TESTS: &[&str] = &[
    "test",
    "tests",
    "testing",
    "testkit",
    "testlib",
    "testutil",
    "testutils",
    "bench",
    "benches",
    "examples",
    "fuzz",
];
const HELPERS: &[&str] = &[
    "dev", "util", "utils", "helper", "helpers", "mock", "mocks", "fixture", "fixtures", "support",
    "harness",
];

pub(super) fn said(path: &str, words: &[&str]) -> bool {
    let mut parts = path.split(|c: char| !c.is_ascii_alphanumeric());
    parts.any(|part| words.contains(&part))
}
