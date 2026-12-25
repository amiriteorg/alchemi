//! Code of another package in the same workspace that only some features have.
use super::{
    Named, When,
    features::{Shared, built_in, issue, one_of},
    links::{Link, On, turned_on},
    manifest::Part,
    targets::{Crates, Kind},
};
use alchemi_core::audit::Issue;
use std::collections::{BTreeMap, BTreeSet};

/// A place and a scope in its file, or a module in it.
type Spot = (usize, usize);

/// Looking at the conditions of one declaration costs as much as many simple
/// steps.
const CONDITION: usize = 100;

/// Which build of a package has some code.
struct Code {
    package: usize,
    part: Part,
    /// It runs while others compile, with features of its own.
    during: bool,
}

pub(super) struct Lookup<'a> {
    crates: &'a Crates<'a>,
    shared: &'a Shared<'a>,
    /// What only some builds declare in each file, by its module and name.
    declared: BTreeMap<&'a str, BTreeMap<(usize, &'a str), Vec<usize>>>,
    /// The features that the builds of a package have, without and with its
    /// tests. `None` if it takes too long to tell.
    on: BTreeMap<(usize, bool), Option<On<'a>>>,
}

impl<'a> Lookup<'a> {
    pub fn new(crates: &'a Crates<'a>, shared: &'a Shared<'a>) -> Self {
        Self {
            crates,
            shared,
            declared: BTreeMap::new(),
            on: BTreeMap::new(),
        }
    }

    /// A use of something that a build of this package alone does not have.
    pub fn find(&mut self, id: usize, used: &Named) -> Option<Issue> {
        let crates = self.crates;
        let from = crates.root(id).package;
        let mut path = used.name.split("::");
        let krate = path.next()?;
        let links = &crates.packages[from].links;
        let named = |link: &Link| link.name.as_str().cmp(krate);
        let links = &links[links.partition_point(|link| named(link).is_lt())..];
        let links = &links[..links.partition_point(|link| named(link).is_eq())];
        let library = *self.shared.libraries.get(links.first()?.folder.as_str())?;
        let owner = crates.root(library).package;
        if crates.packages[owner].patched
            || self.shared.scripts.contains(&owner)
            || self.shared.modules[&from].contains(krate)
        {
            return None;
        }
        // Few names need to know this.
        let mut code = None;
        let mut spot = (library, 0);
        let mut whole = krate.to_owned();
        for (step, name) in path.enumerate() {
            whole = format!("{whole}::{name}");
            let key = (crates.places[library].root, name);
            let macros = self.shared.exported.get(&key).filter(|_| step == 0);
            let macros = macros.map_or(&[][..], Vec::as_slice);
            let found = self.declaring(spot, name, macros)?;
            if !found.is_empty() && code.is_none() {
                let one = self.code(id, used.scope, links)?;
                self.prepare(from, one.part == Part::Tests);
                code = Some(one);
            }
            let code = code.as_ref().filter(|_| !found.is_empty());
            let on = match code {
                Some(code) => Some(self.on(code, code.part == Part::Tests, owner)?),
                None => None,
            };
            if let (Some(code), Some(on)) = (code, on)
                && let Some(wanted) = self.absent(&found, on)
            {
                self.prepare(from, true);
                let tests = self.on(code, true, owner);
                let tests = tests.is_some_and(|on| wanted.iter().any(|name| on.contains(name)));
                let known = &crates.packages[owner].features;
                let known = wanted.iter().any(|name| known.declared(name));
                let who = match code.part {
                    _ if !known => "its own manifest does not declare",
                    Part::Script => "no build dependency here turns on",
                    Part::Code if tests => "only the tests of this package turn on",
                    _ => "only other packages can turn on",
                };
                let texts = [
                    "Code needs a feature that its own package never turns on".into(),
                    format!(
                        "{whole} is only there with {} of {}, which {who}.",
                        one_of(&wanted),
                        crates.packages[owner].folder.trim_end_matches('/')
                    ),
                    format!(
                        "{} Then run cargo check for this package alone.",
                        if known {
                            "Add the feature to this dependency in Cargo.toml."
                        } else {
                            "Declare the feature there or correct its name."
                        }
                    ),
                ];
                let file = crates.places[id].file;
                return Some(issue("cargo.missing-feature", file, used.line, texts));
            }
            spot = self.inside(spot, name, on)?;
        }
        None
    }

    /// The build with some code, if it is an ordinary one that has the crate.
    fn code(&self, id: usize, scope: usize, links: &[Link]) -> Option<Code> {
        let root = self.crates.root(id);
        let file = self.crates.places[id].file;
        let (known, all) = self.crates.conditions(file, scope, Some(id));
        let ordinary = |tests: bool| {
            let holds = |name: &When| match name {
                When::Other(name) if name == "test" && tests => None,
                When::Other(name) => (built_in(name) != Some(true)).then_some(false),
                _ => None,
            };
            known.iter().all(|when| when.holds(&holds) != Some(false))
        };
        let part = match root.kind {
            Kind::Script => Part::Script,
            Kind::Library | Kind::Macro | Kind::Program if all && ordinary(false) => Part::Code,
            _ => Part::Tests,
        };
        let has = |link: &Link| match part {
            Part::Tests => link.part != Part::Script,
            part => link.part == part,
        };
        let during = matches!(root.kind, Kind::Script | Kind::Macro);
        let judged = links.iter().any(has) && (part != Part::Tests || ordinary(true));
        judged.then_some(Code {
            package: root.package,
            part,
            during: during && self.crates.packages[root.package].apart,
        })
    }

    /// Find out what the builds of a package have.
    fn prepare(&mut self, package: usize, tests: bool) {
        let crates = self.crates;
        let on = || turned_on(&crates.packages, package, tests, &crates.work);
        self.on.entry((package, tests)).or_insert_with(on);
    }

    /// The features of a library in a build with some code.
    fn on(&self, code: &Code, tests: bool, library: usize) -> Option<&BTreeSet<&'a str>> {
        let all = self.on.get(&(code.package, tests))?.as_ref()?;
        all.get(&(library, code.during))
    }

    /// Where a module declares a name for some features only, with the macros
    /// of that name. `None` if something there can bring in names that nobody
    /// sees.
    fn declaring(
        &mut self,
        (place, within): Spot,
        name: &str,
        macros: &[Spot],
    ) -> Option<Vec<Spot>> {
        let file = self.crates.places[place].file;
        let source = self.crates.sources[file];
        let declared = self.declared.entry(file).or_insert_with(|| {
            let mut all: BTreeMap<_, Vec<_>> = BTreeMap::new();
            for one in &source.declared {
                let key = (one.within, one.name.as_str());
                all.entry(key).or_default().push(one.scope);
            }
            all
        });
        if declared.contains_key(&(within, "")) {
            return None;
        }
        let scopes = declared.get(&(within, name));
        let scopes = scopes.map_or(&[][..], Vec::as_slice);
        let steps = CONDITION * (1 + scopes.len() + macros.len());
        self.crates.work.on(steps).then_some(())?;
        let scopes = scopes.iter().map(|&scope| (place, scope));
        Some(scopes.chain(macros.iter().copied()).collect())
    }

    /// A condition of some code that does not hold with these features.
    fn off(&self, (place, scope): Spot, on: &BTreeSet<&str>) -> Option<&'a When> {
        let holds = |name: &When| match name {
            When::Feature(name) => Some(on.contains(name.as_str())),
            // Only its own tests have the parts for tests.
            When::Other(name) => built_in(name).filter(|real| !real),
            _ => None,
        };
        let file = self.crates.places[place].file;
        let (known, _) = self.crates.conditions(file, scope, Some(place));
        let mut known = known.into_iter();
        known.find(|when| when.holds(&holds) == Some(false))
    }

    /// The features that a name needs if a build does not have it at all.
    fn absent(&self, found: &[Spot], on: &BTreeSet<&str>) -> Option<Vec<&'a str>> {
        let mut wanted = BTreeSet::new();
        for &spot in found {
            let names = self.off(spot, on)?.features();
            wanted.extend(names.into_iter().filter(|name| !on.contains(name)));
        }
        (!wanted.is_empty()).then(|| wanted.into_iter().collect())
    }

    /// The module that a name in another module stands for. `None` if that is
    /// something else, or if there can be more than one.
    fn inside(
        &self,
        (place, within): Spot,
        name: &str,
        on: Option<&BTreeSet<&str>>,
    ) -> Option<Spot> {
        let crates = self.crates;
        let at = &crates.places[place];
        let source = crates.sources[at.file];
        let steps = source.modules.len() + source.inline.len();
        crates.work.on(steps).then_some(())?;
        let there = |scope: usize| on.is_none_or(|on| self.off((place, scope), on).is_none());
        let files = source.modules.iter();
        let files = files.filter(|one| one.within == within && one.name == name);
        let mut files = files.filter(|one| there(one.scope));
        let inline = source.inline.iter().enumerate().skip(1);
        let inline = inline.filter(|(_, one)| one.within == within && one.name == name);
        let mut inline = inline.filter(|(_, one)| there(one.scope));
        let (file, block) = (files.next(), inline.next());
        if files.next().is_some() || inline.next().is_some() {
            return None;
        }
        match (file, block) {
            (Some(module), None) => {
                let file = crates.file(at, module)?;
                let mut places = crates.of.get(file)?.as_ref()?.iter();
                let place = places.find(|&&next| crates.places[next].root == at.root)?;
                Some((*place, 0))
            }
            (None, Some((module, _))) => Some((place, module)),
            _ => None,
        }
    }
}
