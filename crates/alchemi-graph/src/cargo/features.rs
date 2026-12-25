//! Conditions and dependencies that do not fit the features of a package.
use super::{
    Named, When, Work,
    builds::{Builds, Known, NAMES},
    links::Link,
    manifest::Features,
    missing::Lookup,
    targets::{Crates, Kind},
};
use alchemi_core::audit::{Issue, Priority};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Package<'a> {
    pub folder: &'a str,
    /// Its name says that it is for build scripts, such as "tonic-build".
    pub builds: bool,
    pub features: Features,
    /// Features that need no declaration. `None` if any name can be one.
    pub expected: Option<BTreeSet<String>>,
    /// In the order of their names.
    pub links: Vec<Link>,
    /// A library that runs while others compile.
    pub compiles: bool,
    /// Tests and what runs during a build have features of their own.
    pub apart: bool,
    /// Packages from elsewhere use it too, and nobody sees what they ask for.
    pub patched: bool,
}

/// Whether an ordinary build can have a condition that the compiler itself
/// decides. `None` for all others.
pub(super) fn built_in(name: &str) -> Option<bool> {
    let word = name.split(['=', '(']).next().unwrap_or(name);
    match word {
        "test" | "doc" | "doctest" | "miri" => Some(false),
        "unix" | "windows" | "debug_assertions" | "overflow_checks" | "panic" | "proc_macro"
        | "target" => Some(true),
        _ => word.starts_with("target_").then_some(true),
    }
}

/// What the files of each package have in common.
#[derive(Default)]
pub(super) struct Shared<'a> {
    /// Packages with a script that can turn on more than anybody sees,
    pub scripts: BTreeSet<usize>,
    /// and those with one that can refuse a build because of its features.
    strict: BTreeSet<usize>,
    /// The names of the modules in each package.
    pub modules: BTreeMap<usize, BTreeSet<&'a str>>,
    /// The builds of each target that end with an error on purpose.
    refused: BTreeMap<usize, Vec<Vec<&'a When>>>,
    /// The place of the first file in each library.
    pub libraries: BTreeMap<&'a str, usize>,
    /// The macros that each library exports, with the place and the scope of
    /// each. All are in its first module, wherever their code is.
    pub exported: BTreeMap<(usize, &'a str), Vec<(usize, usize)>>,
}

impl<'a> Crates<'a> {
    fn shared(&'a self) -> Shared<'a> {
        let mut shared = Shared::default();
        for (id, place) in self.places.iter().enumerate() {
            let root = self.root(id);
            let source = self.sources[place.file];
            if source.script {
                shared.scripts.insert(root.package);
            }
            if root.kind == Kind::Script && (source.strict || !source.refused.is_empty()) {
                shared.strict.insert(root.package);
            }
            let names = shared.modules.entry(root.package).or_default();
            names.extend(source.modules.iter().map(|module| module.name.as_str()));
            names.extend(source.inline.iter().map(|module| module.name.as_str()));
            for &scope in &source.refused {
                let (known, _) = self.conditions(place.file, scope, Some(id));
                shared.refused.entry(place.root).or_default().push(known);
            }
            if root.kind == Kind::Library {
                let folder = self.packages[root.package].folder;
                shared.libraries.entry(folder).or_insert(id);
                for one in &source.exported {
                    let all = shared.exported.entry((place.root, one.name.as_str()));
                    all.or_default().push((id, one.scope));
                }
            }
        }
        shared
    }

    pub(super) fn features(&'a self, issues: &mut Vec<Issue>) {
        let shared = self.shared();
        let mut lookup = Lookup::new(self, &shared);
        for (file, places) in &self.of {
            let Some(places) = places else {
                continue;
            };
            let source = self.sources[file];
            for feature in &source.features {
                if let Some(folder) = self.undeclared(places, &feature.name, &shared) {
                    issues.push(undeclared_issue(file, feature, folder));
                }
            }
            // A build that already fails here does not fail any more with a
            // second use of the same thing.
            let mut told = BTreeSet::new();
            for used in &source.crates {
                let issue = places.iter().find_map(|&place| {
                    let ungated = self.ungated(place, used, &shared);
                    ungated.or_else(|| lookup.find(place, used))
                });
                issues.extend(issue.filter(|one| told.insert(one.evidence.clone())));
            }
        }
    }

    /// The package of a file if nobody declares a feature that it asks for.
    fn undeclared(&self, places: &[usize], name: &str, shared: &Shared) -> Option<&'a str> {
        // An old way to ask whether Clippy is running.
        if name == "cargo-clippy" {
            return None;
        }
        let mut packages = places.iter().map(|&place| self.root(place).package);
        let unknown = packages.clone().all(|package| {
            let one = &self.packages[package];
            let expected = one.expected.as_ref();
            !shared.scripts.contains(&package)
                && !one.features.declared(name)
                && expected.is_some_and(|names| !names.contains(name))
        });
        let first = packages.next().filter(|_| unknown)?;
        Some(self.packages[first].folder)
    }

    /// An optional dependency that some build has to do without here.
    fn ungated(&self, id: usize, used: &Named, shared: &Shared) -> Option<Issue> {
        let krate = used.name.split("::").next()?;
        let place = &self.places[id];
        let root = self.root(id);
        let features = &self.packages[root.package].features;
        let name = features.optional.get(krate)?;
        if !matches!(root.kind, Kind::Library | Kind::Macro | Kind::Program)
            || shared.scripts.contains(&root.package)
            || shared.strict.contains(&root.package)
            || shared.modules[&root.package].contains(krate)
        {
            return None;
        }
        let (mut known, all) = self.conditions(place.file, used.scope, Some(id));
        known.extend(&root.required);
        let entry = format!("dep:{name}");
        let on = features.turning_on(&entry, &self.work).filter(|_| all)?;
        let refused = shared.refused.get(&place.root);
        let refused = refused.map_or(&[][..], Vec::as_slice);
        without(features, &on, &known, refused, &self.work)
            .then(|| ungated_issue(place.file, used, name, &on, &known))
    }
}

/// Whether some build without a dependency has code with all of these
/// conditions. Be sure of it: nobody knows the names that a build script or a
/// flag turns on.
fn without(
    features: &Features,
    dependency: &BTreeSet<&str>,
    conditions: &[&When],
    refused: &[Vec<&When>],
    work: &Work,
) -> bool {
    let mut names = Vec::new();
    conditions.iter().for_each(|when| when.names(&mut names));
    let mentioned: BTreeSet<&str> = names.iter().filter_map(|name| name.feature()).collect();
    let relevant = refused.iter().filter(|all| {
        let mut names = all.iter().flat_map(|when| when.features());
        names.any(|name| mentioned.contains(name) || dependency.contains(name))
    });
    let relevant: Vec<_> = relevant.collect();
    let all = relevant.iter().copied().flatten();
    all.for_each(|when| when.names(&mut names));
    // Every part of a condition costs one operation on all builds.
    let steps = refused.len() + 100 * names.len();
    if !work.on(steps) {
        return false;
    }
    // What can turn each name on: names that a build is free to choose.
    let mut on: BTreeMap<&When, BTreeSet<&str>> = BTreeMap::new();
    for name in names {
        if on.contains_key(name) {
            continue;
        }
        let mut choices = BTreeSet::new();
        match name {
            // The names of a private feature start with a line. Others turn
            // it on.
            When::Feature(one) if one.starts_with('_') => {
                let Some(all) = features.turning_on(one, work) else {
                    return false;
                };
                choices.extend(all.into_iter().filter(|name| !name.starts_with('_')));
            }
            When::Feature(one) => {
                choices.extend(features.declared(one).then_some(one.as_str()));
            }
            When::Other(one) if built_in(one) == Some(true) => {
                choices.insert(one);
            }
            _ => {}
        }
        if name.feature().is_some() {
            choices.retain(|name| !dependency.contains(name));
        }
        on.insert(name, choices);
    }
    // A feature and a system can have the same name.
    let free: BTreeSet<(bool, &str)> = on
        .iter()
        .flat_map(|(name, all)| all.iter().map(|one| (name.feature().is_some(), *one)))
        .collect();
    let free: Vec<_> = free.into_iter().collect();
    if free.len() > NAMES {
        return false;
    }
    let mut left = Builds::ALL;
    for (at, (feature, name)) in free.iter().enumerate().filter(|(_, (one, _))| *one) {
        let Some(also) = features.with(name, work) else {
            return false;
        };
        for (other, _) in free
            .iter()
            .enumerate()
            .filter(|(_, (kind, one))| kind == feature && also.contains(one))
        {
            left = left.and(Builds::with(at).not().or(Builds::with(other)));
        }
    }
    let known = |name: &When| {
        if let When::Other(one) = name
            && built_in(one).is_none()
        {
            return Known::NOTHING;
        }
        let chosen = on.get(name).into_iter().flatten().filter_map(|one| {
            let key = (name.feature().is_some(), *one);
            free.iter().position(|other| *other == key)
        });
        Known::exactly(chosen.fold(Builds::NONE, |all, at| all.or(Builds::with(at))))
    };
    for when in conditions {
        left = left.and(Known::new(when, &known).yes);
    }
    for all in relevant {
        let gone = all.iter().map(|when| Known::new(when, &known).no);
        left = left.and(gone.fold(Builds::NONE, Builds::or));
    }
    left != Builds::NONE
}

/// Such as "the feature a or b".
pub(super) fn one_of(names: &[&str]) -> String {
    match names {
        [] => "any feature".to_owned(),
        [one] => format!("the feature {one}"),
        [a, b] => format!("the feature {a} or {b}"),
        [first, ..] => format!("the feature {first} or another one"),
    }
}

pub(super) fn issue(
    rule: &str,
    file: &str,
    line: usize,
    [title, evidence, action]: [String; 3],
) -> Issue {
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

fn undeclared_issue(file: &str, feature: &Named, folder: &str) -> Issue {
    let texts = [
        "A condition asks for a feature that does not exist".into(),
        format!(
            "{folder}Cargo.toml declares no feature {}, so no build turns it on.",
            feature.name
        ),
        "Declare the feature or correct its name. Then build and test with it.".into(),
    ];
    issue("cargo.undeclared-feature", file, feature.line, texts)
}

fn ungated_issue(
    file: &str,
    used: &Named,
    dependency: &str,
    on: &BTreeSet<&str>,
    conditions: &[&When],
) -> Issue {
    let names: Vec<_> = on.iter().copied().collect();
    let asked: BTreeSet<_> = conditions.iter().flat_map(|when| when.features()).collect();
    let asked = match asked.into_iter().collect::<Vec<_>>().as_slice() {
        [] => "no condition here asks for that".to_owned(),
        all if all.iter().any(|name| on.contains(name)) => {
            "the conditions here also hold without that".to_owned()
        }
        [a] => format!("the conditions here only name {a}"),
        [a, b] => format!("the conditions here only name {a} and {b}"),
        [a, b, ..] => format!("the conditions here only name {a}, {b} and others"),
    };
    let texts = [
        "Code needs an optional dependency that some builds do not have".into(),
        format!("{dependency} is only there with {}, and {asked}.", one_of(&names)),
        "Put the feature's cfg on this code or make the dependency a required one. Then run cargo check without the feature.".into(),
    ];
    issue("cargo.ungated-dependency", file, used.line, texts)
}
