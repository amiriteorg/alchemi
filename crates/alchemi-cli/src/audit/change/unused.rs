//! Public names that nobody can miss. Only the project itself could use them, it
//! did, and nothing is left that could still mean them.
use super::{base::WORDS, exports::Sides, graph::Graph, moved::Lines};
use alchemi_adapters::uses::Reader;
use alchemi_graph::build::{installable, packaging};
use std::collections::{BTreeMap, BTreeSet};

/// A review reads no more files than this to see who used the names.
const FILES: usize = 1_000;
/// It searches no more text than this for modules that hand a name on.
const BYTES: usize = 500_000_000;

/// The words of a list that each file has.
type Places<'w> = BTreeMap<String, BTreeSet<&'w str>>;

/// A file that lost names, and those of them that the project has used.
struct Case<'a, 'l> {
    file: &'a str,
    names: &'l mut Lines,
    used: BTreeSet<String>,
}

/// Drops each name that nobody can miss from the lost names of some files.
pub(super) fn drop<'a>(sides: &'a Sides<'a>, lost: &mut [(&'a String, Lines)]) {
    let Some(whole) = &sides.whole else { return };
    let mut manifests = Manifests::default();
    let mut lost: Vec<_> = lost.iter_mut().collect();
    lost.retain(|(file, names)| !names.is_empty() && manifests.private(sides, file));
    let words = lost.iter().flat_map(|(_, names)| names.keys().cloned());
    let words: BTreeSet<_> = words.collect();
    if words.is_empty() || words.len() > WORDS {
        return;
    }
    let mut users = Users::new(sides, &words);
    let cases = lost.into_iter().map(|(file, names)| Case {
        used: users.of(file, names),
        file,
        names,
    });
    let mut cases: Vec<_> = cases.collect();
    let used = cases.iter().flat_map(|case| case.used.iter().cloned());
    let used = used.collect();
    let Some(left) = whole.find(&used) else {
        return;
    };
    let all: BTreeSet<_> = left.values().flatten().copied().collect();
    for case in &mut cases {
        case.keep(&all);
    }
    // An index, an alias or a package can stand for a script, so whatever still
    // has the word can mean the name. Whoever loads a Python module has to name
    // it, or another one that hands the name on.
    cases.retain(|case| !case.used.is_empty() && module(case.file).is_some());
    if cases.is_empty() {
        return;
    }
    let givers = Givers::new(sides, &used);
    let mut bytes = BYTES;
    let givers = cases.iter().map(|case| givers.of(case, &mut bytes));
    let Some(givers) = givers.collect::<Option<Vec<_>>>() else {
        return;
    };
    let modules = givers.iter().flatten();
    let modules = modules.map(|name| (*name).to_owned()).collect();
    let Some(named) = whole.find(&modules) else {
        return;
    };
    for (mut case, givers) in cases.into_iter().zip(givers) {
        let reach = reach(sides.graphs, case.file);
        let names = |file| named.get(file).is_some_and(|all| !all.is_disjoint(&givers));
        let left = left
            .iter()
            .filter(|(file, _)| reach.contains(*file) || names(*file));
        case.keep(&left.flat_map(|(_, words)| words).copied().collect());
    }
}

impl Case<'_, '_> {
    /// Keeps each used name only if it is one of these.
    fn keep(&mut self, names: &BTreeSet<&str>) {
        self.used.retain(|name| {
            let keep = names.contains(&**name);
            if !keep {
                self.names.remove(name);
            }
            keep
        });
    }
}

/// How others have to name a Python module to load it.
fn module(file: &str) -> Option<&str> {
    let path = file.strip_suffix(".py")?;
    let path = path.strip_suffix("/__init__").unwrap_or(path);
    let name = path.rsplit('/').next();
    name.filter(|name| *name != "__init__")
}

/// The file, every one whose imports led to it, and every one that leads to any
/// of these now. A package that handed its names on can have a new user.
fn reach(graphs: [&Graph; 2], file: &str) -> BTreeSet<String> {
    let file = BTreeSet::from([file.to_owned()]);
    graphs.iter().fold(file, |reach, graph| {
        let found = graph.affected(reach);
        let all = [found.changed, found.dependents, found.tests];
        all.into_iter().flatten().collect()
    })
}

/// Can a name have this character?
fn part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// The words of a list that a text has.
fn find<'w>(text: &str, list: &'w BTreeSet<String>) -> BTreeSet<&'w str> {
    let words = text.split(|c| !part(c));
    words
        .filter_map(|word| Some(list.get(word)?.as_str()))
        .collect()
}

/// Does this text have the word?
fn has(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + word.len()..]);
        !before.ends_with(part) && !after.starts_with(part)
    })
}

/// The modules whose names a Python file takes with a star.
fn stars(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("import").filter_map(|(at, word)| {
        let list = text[at + word.len()..].trim_start();
        let from = text[..at].trim_end().rsplit(|c| !part(c)).next()?;
        (list.starts_with('*') && !from.is_empty()).then_some(from)
    })
}

/// The Python modules that can hand a name on. Whoever wants the name from one of
/// them has to name it, wherever the project keeps its packages.
struct Givers<'a> {
    /// The modules on either side that have some of the names, and their text.
    some: Vec<(&'a str, &'a str, BTreeSet<&'a str>)>,
    /// A module, and another one that takes all of its names.
    all: Vec<(&'a str, &'a str)>,
}

impl<'a> Givers<'a> {
    fn new(sides: &'a Sides<'a>, names: &'a BTreeSet<String>) -> Self {
        let (mut some, mut all) = (vec![], vec![]);
        let new = sides.after.all().into_iter();
        let new = new.filter(|(file, text)| sides.before.get(file) != Some(*text));
        for (file, text) in sides.before.all().into_iter().chain(new) {
            if let Some(module) = module(file) {
                all.extend(stars(text).map(|from| (from, module)));
                some.push((module, text.as_str(), find(text, names)));
            }
        }
        some.retain(|(_, _, names)| !names.is_empty());
        Self { some, all }
    }

    /// The module itself and all that can hand one of its names on. `None` if
    /// there is too much to look at.
    fn of(&self, case: &Case<'a, '_>, bytes: &mut usize) -> Option<BTreeSet<&'a str>> {
        let has_some = |list: &BTreeSet<&str>| list.iter().any(|name| case.used.contains(*name));
        let some: Vec<_> = self
            .some
            .iter()
            .filter(|(.., list)| has_some(list))
            .collect();
        let size = some.iter().map(|(_, text, _)| text.len()).sum::<usize>() + self.all.len();
        let (mut found, mut open) = (BTreeSet::new(), vec![module(case.file)?]);
        while let Some(module) = open.pop() {
            if found.insert(module) {
                *bytes = bytes.checked_sub(size)?;
                let all = self.all.iter().filter(|(from, _)| *from == module);
                open.extend(all.map(|(_, by)| *by));
                let some = some.iter().filter(|(_, text, _)| has(text, module));
                open.extend(some.map(|(by, ..)| *by));
            }
        }
        Some(found)
    }
}

/// Whether each manifest of the base leaves its package to the project.
#[derive(Default)]
struct Manifests(BTreeMap<String, Option<bool>>);

impl Manifests {
    /// Can nobody outside of the project install this file? For a script, a
    /// manifest has to say so.
    fn private(&mut self, sides: &Sides, file: &str) -> bool {
        let mut said = file.ends_with(".py");
        let mut folder = file;
        while !folder.is_empty() {
            folder = folder.rfind('/').map_or("", |end| &folder[..end]);
            for name in packaging(file) {
                let path = match folder {
                    "" => (*name).to_owned(),
                    _ => format!("{folder}/{name}"),
                };
                let answer = self.0.entry(path);
                let answer = answer.or_insert_with_key(|path| {
                    if sides.unread.contains(path) || sides.links.contains_key(path) {
                        return Some(false);
                    }
                    let text = sides.before.get(path);
                    text.map(|text| !installable(path, text))
                });
                match answer {
                    Some(false) => return false,
                    Some(true) => said = true,
                    None => {}
                }
            }
        }
        said
    }
}

/// Finds out who used a name before the change.
struct Users<'a> {
    sides: &'a Sides<'a>,
    reader: Reader,
    names: BTreeSet<&'a str>,
    places: Places<'a>,
    /// What each file has used that somebody read.
    read: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Users<'a> {
    fn new(sides: &'a Sides<'a>, names: &'a BTreeSet<String>) -> Self {
        let all = sides.before.all().into_iter();
        let all = all.map(|(file, text)| (file.clone(), find(text, names)));
        Self {
            sides,
            reader: Reader::default(),
            names: names.iter().map(String::as_str).collect(),
            places: all.filter(|(_, names)| !names.is_empty()).collect(),
            read: BTreeMap::new(),
        }
    }

    /// The names that the project's own code used, without the ones that a
    /// framework can know. A test alone doesn't show who needs a name.
    fn of(&mut self, file: &str, names: &Lines) -> BTreeSet<String> {
        let [graph, _] = self.sides.graphs;
        let mut users = graph.affected(BTreeSet::from([file.to_owned()])).dependents;
        let has = |list: &BTreeSet<&str>| list.iter().any(|name| names.contains_key(*name));
        users.retain(|user| self.places.get(user).is_some_and(has));
        let new = users.iter().filter(|user| !self.read.contains_key(*user));
        if new.count() + self.read.len() > FILES {
            return BTreeSet::new();
        }
        let mut used = BTreeSet::new();
        for user in users {
            let names = self.read.entry(user).or_insert_with_key(|user| {
                let text = self.sides.before.get(user);
                let uses = text.and_then(|text| self.reader.uses(user, text, &self.names, false));
                uses.unwrap_or_default().names
            });
            used.extend(names.iter().cloned());
        }
        let own = names.keys().map(String::as_str).collect();
        let text = self.sides.before.get(file);
        let own = text.and_then(|text| self.reader.uses(file, text, &own, true));
        let own = own.unwrap_or_default();
        used.extend(own.names);
        used.retain(|name| names.contains_key(name) && !own.decorated.contains(name));
        used
    }
}

#[cfg(test)]
mod tests {
    use super::{Case, Givers, Lines, has, module, stars};
    use std::collections::BTreeSet;

    #[test]
    fn a_python_module_has_the_name_that_others_import() {
        for (file, name) in [
            ("a.py", Some("a")),
            ("a/b.c.py", Some("b.c")),
            ("a/b/__init__.py", Some("b")),
            ("a/__main__.py", Some("__main__")),
            // Only the folder of the project could tell.
            ("__init__.py", None),
            ("a/b.ts", None),
            ("a/index.js", None),
        ] {
            assert_eq!(module(file), name, "{file}");
        }
    }

    #[test]
    fn a_word_is_no_part_of_another_one() {
        for text in ["ring", "a.ring()", "'ring'", "string, ring", "ring\nring_"] {
            assert!(has(text, "ring"), "{text}");
        }
        for text in ["", "string", "rings", "ring_", "$ring", "ringö", "Ring"] {
            assert!(!has(text, "ring"), "{text}");
        }
    }

    #[test]
    fn whoever_hands_a_name_on_gives_it_to_the_next_one() {
        let ring = BTreeSet::from(["ring"]);
        let givers = Givers {
            some: vec![
                ("draw", "from page import ring", ring.clone()),
                ("api", "from draw import ring", ring),
                ("math", "from web import ring; page = 1", ["logo"].into()),
            ],
            all: vec![("api", "app"), ("web", "site")],
        };
        let find = |mut bytes: usize| {
            let case = Case {
                file: "src/page.py",
                names: &mut Lines::new(),
                used: ["ring".to_owned()].into(),
            };
            let found = givers.of(&case, &mut bytes)?;
            Some((found.into_iter().collect::<Vec<_>>().join(" "), bytes))
        };
        // Four modules, each with 42 characters and two stars.
        let all = "api app draw page".to_owned();
        assert_eq!(find(177), Some((all.clone(), 1)));
        assert_eq!(find(176), Some((all, 0)));
        assert_eq!(find(175), None);
    }

    #[test]
    fn a_star_takes_all_names_of_one_module() {
        for (text, from) in [
            ("from a import *", "a"),
            ("from .a.b import  *  # c", "b"),
            (
                "from ..a import*\nfrom c import (d)\nfrom e import *",
                "a e",
            ),
            // An import graph always knows these.
            ("from . import *", ""),
            ("from a import b\nc = 2 * d\nimport e", ""),
        ] {
            assert_eq!(stars(text).collect::<Vec<_>>().join(" "), from, "{text}");
        }
    }
}
