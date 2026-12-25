//! Follow findings through the listed commits between the base and the head.
use super::super::{
    Baseline, Ends, Files, Rules, Selection, StaticOptions, Tree, base, delta, graph,
    identity::{self, Change},
    parts::{About, Duty},
};
use alchemi_adapters::contracts;
use alchemi_core::{
    audit::{Budgets, Issue},
    gate::{Place, Private},
    plan::Plan,
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    rc::Rc,
};

/// What other code may use of a file that belongs to a part.
enum Open {
    /// All that an import takes.
    All,
    /// Anything but these names, or nothing if there are none.
    Not(Vec<String>),
    /// Something, but the import does not show what it takes.
    Unclear,
}

/// The commit that every other one is compared with, read once.
pub(super) struct Base {
    pub id: String,
    pub snapshot: base::Snapshot,
    pub baseline: Baseline,
}
alchemi_core::heap!(Base {
    id,
    snapshot,
    baseline
});

impl Base {
    pub fn tree(&self) -> Tree<'_> {
        Tree::new(&self.snapshot.files)
    }
}

/// One commit with its whole inventory. It shares unchanged files with the base.
pub(super) struct Commit<'a> {
    pub id: String,
    pub files: Tree<'a>,
    pub links: Ends,
    pub issues: Vec<Issue>,
    /// Positions of the findings that the base does not have.
    pub fresh: BTreeSet<usize>,
    pub existing: usize,
    /// What the findings of the plan's rules are about, by position.
    pub duties: BTreeMap<usize, Duty>,
}

impl<'a> Commit<'a> {
    /// Compare one snapshot with the base. Its imports are only of use for the
    /// commit to decide on, so they come separately.
    pub fn new(
        id: &str,
        base: &'a Base,
        (files, links): (Tree<'a>, base::Links),
        rules: &mut Rules,
        options: StaticOptions,
    ) -> Result<(Self, graph::Graph)> {
        let (before, baseline) = (&base.snapshot, &base.baseline);
        let result = delta(before, baseline, (&files, &links), rules, options)?;
        let commit = Self {
            id: id.into(),
            files,
            links: result.links,
            issues: result.issues,
            fresh: result.fresh.into_iter().collect(),
            existing: result.existing,
            duties: result.duties,
        };
        Ok((commit, result.graph))
    }

    pub fn place(&self, issue: usize) -> Place {
        Place {
            commit: self.id.clone(),
            file: self.issues[issue].file.clone(),
            line: self.issues[issue].line,
        }
    }

    /// The new findings of this rule on this line.
    pub fn at(&self, rule: &str, file: &str, line: usize) -> impl Iterator<Item = usize> {
        self.fresh.iter().copied().filter(move |&i| {
            let issue = &self.issues[i];
            issue.rule == rule && issue.file == file && issue.line == line
        })
    }

    /// The file of another part that an import leads to, with its text. There
    /// is none if only another branch has the file.
    pub fn target(&self, issue: usize) -> Option<(&String, Option<&String>)> {
        match &self.duties.get(&issue)?.about {
            About::Import(file, _) => Some((file, self.files.get(file))),
            _ => None,
        }
    }

    /// Does this commit show the finding only next to files of another branch?
    pub fn away(&self, issue: usize) -> bool {
        matches!(self.target(issue), Some((_, None)))
    }

    /// Did the review read the file that a link ends at?
    pub fn read(&self, end: &Option<String>) -> bool {
        end.as_ref().is_some_and(|end| self.files.contains_key(end))
    }

    pub fn unreadable(&self, file: &str) -> bool {
        self.issues
            .iter()
            .any(|i| i.rule == "syntax.parse" && i.file == file)
    }

    /// Where each finding of this commit went, if it is still at `next`.
    pub fn follow(&self, next: &Commit) -> BTreeMap<usize, (usize, Change)> {
        identity::pair(&self.issues, &next.issues, &self.files, &next.files)
            .into_iter()
            .enumerate()
            .filter_map(|(j, pair)| pair.map(|(i, change)| (i, (j, change))))
            .filter(|(_, (_, change))| *change != Change::Grown)
            .collect()
    }
}

/// Where the findings of other commits are at the head. Compares each commit once.
pub(super) struct Paths<'a> {
    head: &'a Commit<'a>,
    known: BTreeMap<String, BTreeMap<usize, (usize, Change)>>,
}

impl<'a> Paths<'a> {
    pub fn new(head: &'a Commit<'a>) -> Self {
        Self {
            head,
            known: BTreeMap::new(),
        }
    }

    pub fn end(&mut self, from: &Commit, issue: usize) -> Option<usize> {
        let paths = self
            .known
            .entry(from.id.clone())
            .or_insert_with(|| from.follow(self.head));
        paths.get(&issue).map(|(end, _)| *end)
    }

    /// Every import at the head that names the same file of another branch,
    /// however it is written. It is no finding of its own, so the earlier one
    /// goes on there.
    pub fn others(&self, from: &Commit, issue: usize) -> Vec<usize> {
        let Some((target, _)) = from.target(issue) else {
            return vec![];
        };
        let same = |j: &usize| matches!(self.head.target(*j), Some((file, None)) if file == target);
        self.head.duties.keys().copied().filter(same).collect()
    }
}

/// Reads each commit once, always against the same base and its rules.
pub(super) struct Reader<'a> {
    pub root: &'a Path,
    pub base: &'a Base,
    pub policy: base::Policy,
    pub selection: Selection,
    pub scope: &'a base::Scope,
    pub excluded: BTreeSet<String>,
    pub plan: Option<Plan>,
    pub commits: BTreeMap<String, Rc<Commit<'a>>>,
    /// The commit to decide on and its imports, once it was read. No other
    /// commit keeps them.
    pub head: &'a str,
    pub graph: Option<graph::Graph>,
    /// Files that earlier findings are about. Another branch can have them.
    pub away: Files,
    /// Commits that lack one of these, read as if they had them all.
    pub beside: BTreeMap<String, Rc<Commit<'a>>>,
}

impl<'a> Reader<'a> {
    /// The commit by itself.
    pub fn commit(&mut self, id: &str) -> Result<Rc<Commit<'a>>> {
        if let Some(commit) = self.commits.get(id) {
            return Ok(commit.clone());
        }
        let commit = self.read(id, None)?;
        self.commits.insert(id.into(), commit.clone());
        Ok(commit)
    }

    /// The commit next to the files that earlier findings are about.
    pub fn beside(&mut self, id: &str) -> Result<Rc<Commit<'a>>> {
        let files = &self.away;
        let whole = |c: &Rc<Commit>| files.keys().all(|file| c.files.contains_key(file));
        let known = self.commits.get(id).filter(|commit| whole(commit));
        if let Some(commit) = known.or_else(|| self.beside.get(id)) {
            return Ok(commit.clone());
        }
        if files.is_empty() {
            return self.commit(id);
        }
        let files = std::mem::take(&mut self.away);
        let commit = self.read(id, Some(&files));
        self.away = files;
        let commit = commit?;
        self.beside.insert(id.into(), commit.clone());
        Ok(commit)
    }

    fn read(&mut self, id: &str, away: Option<&Files>) -> Result<Rc<Commit<'a>>> {
        let snapshot = &self.base.snapshot;
        let next = snapshot.next(self.root, id, self.selection, self.scope)?;
        let mut rules = Rules {
            policy: &mut self.policy,
            budgets: &Budgets::default(),
            scope: self.scope,
            build: self.selection.build,
        };
        let options = StaticOptions {
            excluded: self.excluded.clone(),
            plan: self.plan.as_ref(),
            away,
            whole: Some(base::Whole {
                root: self.root,
                commit: Some(id),
            }),
            ..Default::default()
        };
        let (commit, graph) = Commit::new(id, self.base, next, &mut rules, options)?;
        if id == self.head {
            self.graph = Some(graph);
        }
        Ok(Rc::new(commit))
    }
}

/// A commit and who answers for what it introduced.
pub(super) struct Node<'a> {
    pub owner: String,
    pub commit: Rc<Commit<'a>>,
}

/// The listed commit that introduced a finding and its position there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Source {
    pub node: usize,
    pub issue: usize,
}

/// More would not fit the sets of listed commits below.
pub(super) const MAX_NODES: usize = 128;

fn positions(set: u128) -> impl Iterator<Item = usize> {
    (0..MAX_NODES).filter(move |n| set & (1 << n) != 0)
}

/// The nearest listed commits that one builds on. They already know what came
/// before.
fn nearest(below: &[u128], n: usize) -> impl Iterator<Item = usize> {
    let covered = positions(below[n]).fold(0, |all, m| all | below[m]);
    positions(below[n] & !covered)
}

pub(super) struct Trail<'a> {
    /// The listed commits in the operator's order, then the head.
    pub nodes: Vec<Node<'a>>,
    /// The set of listed commits that each one builds on, one bit per position.
    below: Vec<u128>,
    /// The listed commit of the step that already passed.
    since: Option<usize>,
    /// Every new finding at the head with its source.
    pub found: Vec<(usize, Source)>,
    /// How many the base already had, seen in small steps.
    pub inherited: usize,
    /// Who answers for a finding instead of the owner of its commit.
    pub answers: BTreeMap<Source, String>,
    /// What an import should not have used, if it is clear.
    pub private: BTreeMap<Source, Private>,
    /// Where a part wrote an import that leads somewhere only since a later
    /// listed commit.
    pub written: BTreeMap<Source, Place>,
    /// How many findings this run leaves to whom, and their positions at the head.
    pub waiting: BTreeMap<String, usize>,
    pub left: BTreeSet<usize>,
}

impl<'a> Trail<'a> {
    /// `history` lists the commits after the base, oldest first with parents.
    pub fn new(
        history: &[(String, Vec<String>)],
        nodes: Vec<Node<'a>>,
        since: Option<usize>,
    ) -> Self {
        let mut sets = HashMap::<&str, u128>::new();
        let mut below = vec![0; nodes.len()];
        let mut order = Vec::new();
        for (id, parents) in history {
            let mut set = parents
                .iter()
                .filter_map(|parent| sets.get(parent.as_str()))
                .fold(0, |all, one| all | one);
            // Two owners of one commit are read in the listed order.
            for (n, _) in nodes.iter().enumerate().filter(|(_, x)| x.commit.id == *id) {
                order.push(n);
                below[n] = set;
                set |= 1 << n;
            }
            sets.insert(id, set);
        }
        // A new finding without an entry here is inherited from the base in
        // small steps, although a direct comparison no longer shows it.
        let mut sources = vec![BTreeMap::<usize, Source>::new(); nodes.len()];
        for n in order {
            let near: Vec<_> = nearest(&below, n)
                .map(|m| {
                    let moved = nodes[m].commit.follow(&nodes[n].commit);
                    let source = |i| sources[m].get(&i).copied();
                    moved
                        .into_iter()
                        .map(|(i, (j, _))| (j, source(i)))
                        .collect::<BTreeMap<_, _>>()
                })
                .collect();
            for &issue in &nodes[n].commit.fresh {
                let known: Vec<_> = near.iter().filter_map(|m| m.get(&issue)).collect();
                let source = match known.iter().find_map(|source| **source) {
                    None if !known.is_empty() => continue,
                    None => Source { node: n, issue },
                    Some(source) => source,
                };
                sources[n].insert(issue, source);
            }
        }
        let found: Vec<_> = sources.pop().unwrap_or_default().into_iter().collect();
        let head = nodes.last().map_or(0, |node| node.commit.fresh.len());
        Self {
            inherited: head - found.len(),
            nodes,
            below,
            since,
            found,
            answers: BTreeMap::new(),
            private: BTreeMap::new(),
            written: BTreeMap::new(),
            waiting: BTreeMap::new(),
            left: BTreeSet::new(),
        }
    }

    /// Settle who answers for what the plan's own rules found, and leave out
    /// what is no defect. `listed` names everybody else who delivered.
    pub fn assign(&mut self, plan: &Plan, listed: &BTreeSet<&str>, base: &Tree) {
        let last = self.nodes.len() - 1;
        let joiner = self.nodes[last].owner.clone();
        let listed = |part: &str| part == joiner || listed.contains(part);
        let joined = plan.part(&joiner).is_none() && plan.parts.iter().all(|p| listed(&p.id));
        let head = self.head().clone();
        let writers = self.writers(base);
        for (j, source) in std::mem::take(&mut self.found) {
            let Some(duty) = head.duties.get(&j) else {
                self.found.push((j, source));
                continue;
            };
            let author = self.author(source).to_owned();
            let part = plan.part(&author).is_some();
            let due = duty.part.as_deref().map_or(joined, listed);
            // A part answers for its own code, and so does whoever joins them.
            let own = part || self.last(source) && due;
            let owner = match &duty.about {
                About::Import(file, names) => {
                    let writer = writers[&source].filter(|(n, _)| {
                        let writer = &self.nodes[*n].owner;
                        duty.part.as_ref() != Some(writer) && plan.part(writer).is_some()
                    });
                    if let Some((n, line)) = writer.filter(|(n, _)| *n != source.node) {
                        let file = &self.nodes[source.node].commit.issues[source.issue].file;
                        let place = Place {
                            commit: self.nodes[n].commit.id.clone(),
                            file: file.clone(),
                            line,
                        };
                        self.written.insert(source, place);
                    }
                    let writer = writer.map(|(n, _)| self.nodes[n].owner.clone());
                    match self.open(plan, duty, (file, names.as_ref()), base) {
                        Open::All => None,
                        Open::Unclear => writer,
                        Open::Not(names) => {
                            let file = file.clone();
                            self.private.insert(source, Private { file, names });
                            writer
                        }
                    }
                }
                About::Failure if own => None,
                _ if own => Some(author),
                _ if due => Some(duty.part.as_ref().unwrap_or(&joiner).clone()),
                _ => {
                    let left = duty.part.clone().unwrap_or(author);
                    *self.waiting.entry(left).or_default() += 1;
                    self.left.insert(j);
                    None
                }
            };
            if let Some(owner) = owner {
                self.answers.insert(source, owner);
                self.found.push((j, source));
            }
        }
    }

    /// What a common step added before that part started is for everybody, and
    /// the one after the parts has to join them.
    fn open(
        &self,
        plan: &Plan,
        duty: &Duty,
        (file, names): (&str, Option<&BTreeSet<String>>),
        base: &Tree,
    ) -> Open {
        let started = |n: usize| duty.part.as_ref() == Some(&self.nodes[n].owner);
        let old = base.get(file);
        let mut common = vec![];
        for (n, node) in self.nodes.iter().enumerate() {
            let now = node.commit.files.get(file);
            let early = !positions(self.below[n]).any(started);
            if now != old && early && plan.part(&node.owner).is_none() {
                common.extend(now);
            }
        }
        let Some(names) = names.filter(|_| !common.is_empty()) else {
            return match old {
                _ if common.is_empty() => Open::Not(vec![]),
                None => Open::All,
                Some(_) => Open::Unclear,
            };
        };
        let offered = |name: &str| {
            common.iter().any(|now| match old {
                None => contracts::offers(file, now, name),
                Some(old) => contracts::added(old, now, name),
            })
        };
        let own = names.iter().filter(|name| !offered(name));
        match own.cloned().collect::<Vec<_>>() {
            own if own.is_empty() => Open::All,
            own => Open::Not(own),
        }
    }

    /// Which commit wrote each import that is a finding and on which line,
    /// `None` for the base. It can have led to nothing before the parts came
    /// together.
    fn writers<'t>(&'t self, base: &'t Tree) -> BTreeMap<Source, Option<(usize, usize)>> {
        let import = |duty: &Duty| matches!(duty.about, About::Import(..));
        let duties = &self.head().duties;
        let found = self.found.iter();
        let found = found.filter(|(j, _)| duties.get(j).is_some_and(import));
        let mut read = BTreeMap::new();
        let mut writer = |source: Source| {
            let commit = &self.nodes[source.node].commit;
            let Issue { file, line, .. } = &commit.issues[source.issue];
            let mut had = |files: &'t Tree| {
                let (then, now) = (files.get(file)?, commit.files.get(file)?);
                // One look at a file is enough for all of its imports.
                let older = read.entry((source.node, file, then)).or_insert_with(|| {
                    let all = commit.duties.iter().filter(|(_, duty)| import(duty));
                    let all = all.map(|(&i, _)| &commit.issues[i]);
                    let lines = all.filter(|i| i.file == *file).map(|i| i.line).collect();
                    identity::older(file, &lines, then, now)
                });
                older.get(line).copied()
            };
            let mut writer = (source.node, *line);
            loop {
                let mut near = nearest(&self.below, writer.0);
                match near.find_map(|n| Some((n, had(&self.nodes[n].commit.files)?))) {
                    Some(older) => writer = older,
                    None if self.below[writer.0] == 0 && had(base).is_some() => return None,
                    None => return Some(writer),
                }
            }
        };
        found.map(|&(_, source)| (source, writer(source))).collect()
    }

    /// What the step that already passed was asked about, with how it changed
    /// since. Nobody asked it about what it left to a part.
    pub fn told(&self) -> BTreeMap<usize, Change> {
        let Some(step) = self.since.map(|n| &self.nodes[n]) else {
            return BTreeMap::new();
        };
        let mut told: BTreeMap<_, _> = step
            .commit
            .follow(self.head())
            .into_iter()
            .filter(|(i, _)| step.commit.fresh.contains(i))
            .map(|(_, found)| found)
            .collect();
        for &(j, source) in &self.found {
            let owner = self.owner(source);
            if owner != self.author(source) && owner != step.owner {
                told.remove(&j);
            }
        }
        told
    }

    pub fn head(&self) -> &Rc<Commit<'a>> {
        &self.nodes[self.nodes.len() - 1].commit
    }

    pub fn owner(&self, source: Source) -> &str {
        let answers = self.answers.get(&source);
        answers.map_or_else(|| self.author(source), String::as_str)
    }

    /// Who delivered the commit that introduced this finding.
    pub fn author(&self, source: Source) -> &str {
        &self.nodes[source.node].owner
    }

    pub fn last(&self, source: Source) -> bool {
        source.node + 1 == self.nodes.len()
    }

    /// Where another commit than the head introduced this finding.
    pub fn origin(&self, source: Source) -> Option<Place> {
        (!self.last(source)).then(|| self.nodes[source.node].commit.place(source.issue))
    }

    /// The exportable site of every finding, read where it was introduced.
    pub fn sites(&self, before: &Tree) -> BTreeMap<Source, String> {
        let mut wanted = BTreeMap::<usize, BTreeSet<usize>>::new();
        for (_, source) in &self.found {
            wanted.entry(source.node).or_default().insert(source.issue);
        }
        wanted
            .into_iter()
            .flat_map(|(node, wanted)| {
                let commit = &self.nodes[node].commit;
                identity::sites(&commit.issues, &wanted, before, &commit.files)
                    .into_iter()
                    .map(move |(issue, site)| (Source { node, issue }, site))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::audit::Priority;

    /// A commit whose new findings are the named functions with an empty catch.
    fn commit(id: &str, names: &[&str], base: &[&str]) -> Rc<Commit<'static>> {
        let source: String = names
            .iter()
            .map(|name| format!("function {name}() {{\n  try {{ a(); }} catch {{}}\n}}\n"))
            .collect();
        let issues: Vec<_> = (0..names.len())
            .map(|n| Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                rule: "quality.empty-catch".into(),
                file: "a.js".into(),
                line: n * 3 + 2,
                title: String::new(),
                evidence: "x".into(),
                action: String::new(),
            })
            .collect();
        Rc::new(Commit {
            id: id.into(),
            files: Tree::alone(&[("a.js", &source)]),
            links: BTreeMap::new(),
            fresh: (0..names.len())
                .filter(|&n| !base.contains(&names[n]))
                .collect(),
            issues,
            existing: 0,
            duties: BTreeMap::new(),
        })
    }

    fn owners(history: &[(&str, &[&str])], nodes: Vec<(&str, Rc<Commit<'static>>)>) -> Vec<String> {
        let history: Vec<_> = history
            .iter()
            .map(|(id, parents)| {
                let parents = parents.iter().map(|p| (*p).to_owned()).collect();
                ((*id).to_owned(), parents)
            })
            .collect();
        let nodes = nodes
            .into_iter()
            .map(|(owner, commit)| Node {
                owner: owner.into(),
                commit,
            })
            .collect();
        let trail = Trail::new(&history, nodes, None);
        trail
            .found
            .iter()
            .map(|(_, source)| trail.owner(*source).to_owned())
            .collect()
    }

    #[test]
    fn a_merge_credits_each_branch_and_the_first_of_two_equal_ones() {
        let history: &[(&str, &[&str])] = &[("p1", &["b"]), ("p2", &["b"]), ("m", &["p1", "p2"])];
        let nodes = || {
            vec![
                ("one", commit("p1", &["x"], &[])),
                ("two", commit("p2", &["y"], &[])),
                ("whole", commit("m", &["x", "y", "z"], &[])),
            ]
        };
        assert_eq!(owners(history, nodes()), ["one", "two", "whole"]);
        let same = vec![
            ("one", commit("p1", &["x"], &[])),
            ("two", commit("p2", &["x"], &[])),
            ("whole", commit("m", &["x"], &[])),
        ];
        assert_eq!(owners(history, same), ["one"]);
        // A part that is the head itself still answers for its own findings.
        let only = vec![
            ("one", commit("p1", &["x"], &[])),
            ("whole", commit("p1", &["x"], &[])),
        ];
        assert_eq!(owners(&history[..1], only), ["one"]);
    }

    #[test]
    fn a_step_that_brings_a_repaired_finding_back_answers_for_it() {
        let history: &[(&str, &[&str])] = &[("s1", &["b"]), ("s2", &["s1"]), ("s3", &["s2"])];
        let steps = |second: &[&str]| {
            // The listed order does not matter. The history decides.
            vec![
                ("two", commit("s2", second, &[])),
                ("one", commit("s1", &["x"], &[])),
                ("three", commit("s3", &["x"], &[])),
            ]
        };
        assert_eq!(owners(history, steps(&["x"])), ["one"]);
        assert_eq!(owners(history, steps(&[])), ["three"]);
    }

    #[test]
    fn a_step_was_only_asked_about_what_was_new_then() {
        let history = [
            ("s1".to_owned(), vec!["b".to_owned()]),
            ("s2".to_owned(), vec!["s1".to_owned()]),
            ("s3".to_owned(), vec!["s2".to_owned()]),
        ];
        // The second step repairs what the third one brings back.
        for (base, told) in [(&[][..], 1), (&["x"], 0)] {
            let node = |owner: &str, commit| Node {
                owner: owner.into(),
                commit,
            };
            let nodes = vec![
                node("one", commit("s1", &["x"], base)),
                node("two", commit("s2", &[], &[])),
                node("three", commit("s3", &["x"], &[])),
            ];
            let trail = Trail::new(&history, nodes, Some(0));
            assert_eq!(trail.found.len(), 1);
            assert_eq!(trail.told().len(), told);
        }
    }

    #[test]
    fn an_import_belongs_to_the_last_step_that_wrote_it() {
        const IMPORT: &str = "import { b } from '../db/b';\n";
        const OTHER: &str = "import { c } from '../db/c';\n";
        // Only the numbered lines lead somewhere yet.
        let commit = |id: &str, source: &str, lines: &[usize]| {
            let issue = |&line: &usize| Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                rule: "parts.private-import".into(),
                file: "api/a.js".into(),
                line,
                title: String::new(),
                evidence: "x".into(),
                action: String::new(),
            };
            let duty = || Duty {
                part: Some("db".into()),
                about: About::Import("db/b.js".into(), None),
                plan: Plan::default(),
            };
            Rc::new(Commit {
                id: id.into(),
                files: Tree::alone(&[("api/a.js", source)]),
                links: BTreeMap::new(),
                fresh: (0..lines.len()).collect(),
                issues: lines.iter().map(issue).collect(),
                existing: 0,
                duties: (0..lines.len()).map(|n| (n, duty())).collect(),
            })
        };
        let step = |id: &str, parents: &[&str]| {
            let parents = parents.iter().map(|parent| (*parent).to_owned());
            (id.to_owned(), parents.collect())
        };
        let history = [step("s1", &["b"]), step("s2", &["s1"]), step("s3", &["s2"])];
        let writers = |base: &str, commits: [Rc<Commit<'static>>; 3]| {
            let nodes = commits.map(|commit| Node {
                owner: commit.id.clone(),
                commit,
            });
            let trail = Trail::new(&history, nodes.into(), None);
            let writers = trail.writers(&Tree::alone(&[("api/a.js", base)]));
            writers.into_values().collect::<Vec<_>>()
        };
        let below = format!("\n{IMPORT}");
        for (base, first, second, writer) in [
            ("", "", "", Some((2, 1))),
            ("", "", IMPORT, Some((1, 1))),
            ("", IMPORT, IMPORT, Some((0, 1))),
            ("", &*below, IMPORT, Some((0, 2))),
            // The second step removed it, and the third one wrote it again.
            ("", IMPORT, "", Some((2, 1))),
            (IMPORT, IMPORT, IMPORT, None),
            (IMPORT, "", IMPORT, Some((1, 1))),
        ] {
            let commits = [
                commit("s1", first, &[]),
                commit("s2", second, &[]),
                commit("s3", IMPORT, &[1]),
            ];
            assert_eq!(writers(base, commits), [writer]);
        }
        // The second step wrote the other one, and it led somewhere at once.
        let commits = [
            commit("s1", IMPORT, &[]),
            commit("s2", &format!("{OTHER}{IMPORT}"), &[1]),
            commit("s3", &format!("{IMPORT}{OTHER}"), &[1, 2]),
        ];
        assert_eq!(writers("", commits), [Some((1, 1)), Some((0, 1))]);
    }

    #[test]
    fn a_finding_of_the_base_stays_there_through_small_steps() {
        let history: &[(&str, &[&str])] = &[("s1", &["b"]), ("s2", &["s1"])];
        // The base calls it "old", the first step renames it and the direct
        // comparison of the base with the head no longer recognizes it.
        let first = commit("s1", &["new"], &["new"]);
        let head = commit("s2", &["new"], &[]);
        assert!(owners(history, vec![("one", first), ("two", head)]).is_empty());
    }
}
