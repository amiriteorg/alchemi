//! Public names that a change took away. A name is still there if an import of
//! its old path finds it, whatever file that leads to now.
use super::{
    Tree, base, graph,
    moved::{self, Lines},
    unused,
};
use alchemi_adapters::offers::Reader;
use alchemi_core::audit::{Issue, Priority};
use alchemi_graph::build::Build;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Nobody looks through more files than this for the names of one.
const FILES: usize = 1_000;

pub(super) struct Sides<'a> {
    pub before: &'a Tree<'a>,
    pub after: &'a Tree<'a>,
    /// Where the imports of the new side lead.
    pub build: &'a Build,
    pub known: &'a BTreeSet<String>,
    /// The imports of both sides.
    pub graphs: [&'a graph::Graph; 2],
    /// What the old side has besides the files that somebody read.
    pub links: &'a base::Links,
    pub unread: &'a BTreeSet<String>,
    pub whole: Option<base::Whole<'a>>,
}

impl Sides<'_> {
    /// A finding for each name that a changed file no longer offers.
    pub fn removed(&self, changed: &[String]) -> Vec<Issue> {
        let mut names = moved::Names::default();
        let mut reach = Reach::new(self);
        let mut added = None;
        let mut all = vec![];
        for file in changed.iter().filter(|path| !graph::test_path(path)) {
            let Some(old) = self.before.get(file) else {
                continue;
            };
            let prior = names.read(file, old).filter(|names| !names.is_empty());
            let Some(mut lost) = prior.and_then(|names| reach.lost(file, names)) else {
                continue;
            };
            // Only a file that is gone can have moved, and its names with it.
            let gone = !self.after.contains_key(file) && !self.build.links.contains_key(file);
            if gone && !lost.is_empty() {
                let new = || moved::Added::new(&mut names, self.before, self.after, changed);
                lost = added.get_or_insert_with(new).lost(file, old, lost);
            }
            all.push((file, lost));
        }
        unused::drop(self, &mut all);
        let issues = |(file, lost): (&String, Lines)| {
            let lines = lost.into_values();
            lines.map(|line| issue(file, line)).collect::<Vec<_>>()
        };
        all.into_iter().flat_map(issues).collect()
    }
}

fn issue(file: &str, line: usize) -> Issue {
    Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        rule: "change.removed-export".into(),
        file: file.into(),
        line,
        title: "A public declaration disappeared".into(),
        evidence: "This public name from the base tree is no longer declared here.".into(),
        action: "Check consumers and re-exports before removing the old name.".into(),
    }
}

/// What a file offers now.
struct Module {
    names: BTreeSet<String>,
    /// The files that it hands on as a whole.
    next: Vec<String>,
}

/// Follows the names that one file hands on from another.
struct Reach<'a> {
    sides: &'a Sides<'a>,
    reader: Reader,
    known: BTreeMap<String, Option<Rc<Module>>>,
}

impl<'a> Reach<'a> {
    fn new(sides: &'a Sides<'a>) -> Self {
        Self {
            sides,
            reader: Reader::default(),
            known: BTreeMap::new(),
        }
    }

    /// The names that an import of this path does not find any more. `None` if
    /// it leads to something that nobody can read here. What only a star from
    /// elsewhere or a running program could offer counts as lost.
    fn lost(&mut self, path: &str, mut names: Lines) -> Option<Lines> {
        let after = self.sides.after;
        let start = match self.sides.build.links.get(path) {
            Some(end) => end.clone().filter(|end| after.contains_key(end))?,
            None if after.contains_key(path) => path.to_owned(),
            None => match self.successor(path) {
                Some(next) => next,
                None => return Some(names),
            },
        };
        self.module(&start)?;
        let mut seen = BTreeSet::from([start.clone()]);
        let mut next = vec![start.clone()];
        while let Some(file) = next.pop() {
            let Some(module) = self.module(&file) else {
                continue;
            };
            // A star never hands on a default.
            let default = |name: &str| name == "default" && file != start;
            names.retain(|name, _| !module.names.contains(name) || default(name));
            if names.is_empty() || seen.len() > FILES {
                break;
            }
            for end in &module.next {
                if seen.insert(end.clone()) {
                    next.push(end.clone());
                }
            }
        }
        Some(names)
    }

    fn module(&mut self, file: &str) -> Option<Rc<Module>> {
        if let Some(module) = self.known.get(file) {
            return module.clone();
        }
        let Sides { after, build, .. } = self.sides;
        let text = after.get(file)?;
        let module = self.reader.offers(file, text).map(|offers| {
            let follow = |module: &String| build.resolve(file, module, self.sides.known);
            let next = offers.from.iter().filter_map(follow);
            Rc::new(Module {
                next: next.filter(|end| after.contains_key(end)).collect(),
                names: offers.names,
            })
        });
        self.known.insert(file.to_owned(), module.clone());
        module
    }

    /// Where an import that led to this file leads now that it is gone, such as
    /// to the index of a folder with its name.
    fn successor(&self, file: &str) -> Option<String> {
        let split = |path| str::rsplit_once(path, '/').unwrap_or(("", path));
        let (path, end) = file.rsplit_once('.')?;
        let python = end == "py";
        let path = path.strip_suffix(".d").filter(|_| !python).unwrap_or(path);
        let (folder, name) = split(path);
        // A folder is imported by its own name.
        let entry = if python { "__init__" } else { "index" };
        let outer = (name == entry && !folder.is_empty()).then(|| split(folder));
        let mut places = [Some((folder, name)), outer].into_iter().flatten();
        places.find_map(|(folder, name)| {
            let (from, import) = match python {
                true => ("_.py", format!(".{name}")),
                false => ("_.ts", format!("./{name}")),
            };
            let from = match folder {
                "" => from.to_owned(),
                _ => format!("{folder}/{from}"),
            };
            let build = self.sides.build;
            let end = build.resolve(&from, &import, self.sides.known)?;
            self.sides.after.contains_key(&end).then_some(end)
        })
    }
}
