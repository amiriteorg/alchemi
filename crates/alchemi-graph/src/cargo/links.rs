//! Which features of the other packages in its own workspace a build of one
//! package has. A build of the whole workspace also has those that others ask
//! for, so this is where a package alone can fail.
use super::{
    Work,
    features::Package,
    manifest::{Manifest, Part, workspace},
};
use crate::imports::relative;
use std::collections::{BTreeMap, BTreeSet};

/// A dependency on another package of the same snapshot.
pub(super) struct Link {
    /// The name that the code uses.
    pub name: String,
    /// The name that the features use.
    key: String,
    /// The folder of the package, such as "crates/a/".
    pub folder: String,
    /// The features that the manifest asks for in every build.
    on: BTreeSet<String>,
    /// Only there if a feature asks for it.
    optional: bool,
    pub part: Part,
}

/// The dependencies of one package that `all` has too.
pub(super) fn links(folder: &str, all: &BTreeMap<&str, Manifest>) -> Vec<Link> {
    let shared = workspace(folder, all).and_then(|(at, root)| Some((at, root.workspace.as_ref()?)));
    let mut found = Vec::new();
    for (key, dependency, part) in all[folder].dependencies() {
        let Some(own) = dependency.table() else {
            continue;
        };
        let above = shared.filter(|_| own.workspace);
        let above = above.and_then(|(at, root)| Some((at, root.dependencies.get(key)?.table()?)));
        let (at, source) = above.unwrap_or((folder, own));
        let path = source.path.as_ref().and_then(|path| {
            let path = relative(&format!("{at}Cargo.toml"), &format!("{path}/Cargo.toml"))?;
            path.strip_suffix("Cargo.toml").map(str::to_owned)
        });
        let Some(path) = path else {
            continue;
        };
        let Some(target) = all.get(path.as_str()) else {
            continue;
        };
        let library = target.lib.as_ref().and_then(|lib| lib.name.as_ref());
        let name = library.filter(|_| source.package.is_none()).unwrap_or(key);
        let asked = own.features.iter().chain(&source.features);
        let mut on: BTreeSet<String> = asked.cloned().collect();
        // Nobody can turn off below what the workspace leaves on.
        if source.default_features != Some(false) || own.default_features == Some(true) {
            on.insert("default".into());
        }
        found.push(Link {
            name: name.replace('-', "_"),
            key: key.clone(),
            folder: path,
            on,
            optional: own.optional,
            part,
        });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The features of every package in one build. A package can be there twice:
/// for the program, and for what runs while others compile.
pub(super) type On<'a> = BTreeMap<(usize, bool), BTreeSet<&'a str>>;

/// Follow Cargo from one package, with all of its own features because anybody
/// can ask for these. `None` if that takes too long.
pub(super) fn turned_on<'a>(
    packages: &'a [Package<'a>],
    from: usize,
    tests: bool,
    work: &Work,
) -> Option<On<'a>> {
    let apart = packages[from].apart;
    let mut on = On::new();
    let mut open = Vec::new();
    // The tests of a macro are ordinary programs.
    for during in [false, true] {
        if !during || apart && packages[from].compiles {
            on.insert((from, during), packages[from].features.names().collect());
            open.push((from, during));
        }
    }
    while let Some(at) = open.pop() {
        let (package, during) = (&packages[at.0], at.1);
        let mut asked: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut there = BTreeSet::new();
        for name in &on[&at] {
            there.extend(package.features.needs(name));
            for (key, feature) in package.features.asks(name) {
                asked.entry(key).or_default().push(feature);
            }
        }
        work.on(on[&at].len() + package.links.len()).then_some(())?;
        for link in &package.links {
            // A build of one package leaves the tests of all others out.
            let counts = link.part != Part::Tests || at.0 == from && (tests || !apart);
            if !counts || link.optional && !there.contains(link.key.as_str()) {
                continue;
            }
            let folder = |one: &Package| one.folder.cmp(&link.folder);
            let Ok(next) = packages.binary_search_by(folder) else {
                continue;
            };
            let during = during || apart && (link.part == Part::Script || packages[next].compiles);
            let also = asked.get(link.key.as_str()).into_iter().flatten().copied();
            let names = link.on.iter().map(String::as_str).chain(also);
            let mut fresh = false;
            let set = on.entry((next, during)).or_insert_with(|| {
                fresh = true;
                BTreeSet::new()
            });
            let before = set.len();
            for name in names {
                work.on(1).then_some(())?;
                if !set.contains(name) {
                    set.extend(packages[next].features.with(name, work)?);
                }
            }
            if fresh || set.len() > before {
                open.push((next, during));
            }
        }
    }
    Some(on)
}
