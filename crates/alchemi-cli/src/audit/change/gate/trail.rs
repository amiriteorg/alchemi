//! Follow findings through the listed commits between the base and the head.
use super::super::{
    Baseline, Ends, Rules, Selection, StaticOptions, Tree, base, delta, graph,
    identity::{self, Change},
    parts::{About, Duty},
};
use alchemi_adapters::contracts;
use alchemi_core::{
    audit::{Budgets, Issue},
    gate::Place,
    plan::Plan,
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    rc::Rc,
};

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
}

impl<'a> Reader<'a> {
    pub fn commit(&mut self, id: &str) -> Result<Rc<Commit<'a>>> {
        if let Some(commit) = self.commits.get(id) {
            return Ok(commit.clone());
        }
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
            ..Default::default()
        };
        let (commit, graph) = Commit::new(id, self.base, next, &mut rules, options)?;
        let commit = Rc::new(commit);
        if id == self.head {
            self.graph = Some(graph);
        }
        self.commits.insert(id.into(), commit.clone());
        Ok(commit)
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

/// More would not fit the set of ancestors below.
pub(super) const MAX_NODES: usize = 128;

pub(super) struct Trail<'a> {
    /// The listed commits in the operator's order, then the head.
    pub nodes: Vec<Node<'a>>,
    /// The listed commit of the step that already passed.
    since: Option<usize>,
    /// Every new finding at the head with its source.
    pub found: Vec<(usize, Source)>,
    /// How many the base already had, seen in small steps.
    pub inherited: usize,
    /// Who answers for a finding instead of the owner of its commit.
    pub answers: BTreeMap<Source, String>,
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
        // One bit per listed commit that a commit builds on.
        let mut below = HashMap::<&str, u128>::new();
        let mut order = Vec::new();
        for (id, parents) in history {
            let mut set = parents
                .iter()
                .filter_map(|parent| below.get(parent.as_str()))
                .fold(0, |all, one| all | one);
            // Two owners of one commit are read in the listed order.
            for (n, _) in nodes.iter().enumerate().filter(|(_, x)| x.commit.id == *id) {
                order.push((n, set));
                set |= 1 << n;
            }
            below.insert(id, set);
        }
        let ancestors: BTreeMap<_, _> = order.iter().copied().collect();
        // A new finding without an entry here is inherited from the base in
        // small steps, although a direct comparison no longer shows it.
        let mut sources = vec![BTreeMap::<usize, Source>::new(); nodes.len()];
        for (n, set) in order {
            let listed = |set: u128| (0..nodes.len()).filter(move |m| set & (1 << m) != 0);
            // Ask only the nearest commits. They already know what came before.
            let covered = listed(set).fold(0, |all, m| all | ancestors[&m]);
            let near: Vec<_> = listed(set & !covered)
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
            since,
            found,
            answers: BTreeMap::new(),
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
                // What a common step before the parts added is for everybody,
                // and the one after them has to join them.
                About::Import(file, names) => {
                    let common = |node: &Node| {
                        let now = node.commit.files.get(file);
                        plan.part(&node.owner).is_none()
                            && now.is_some_and(|now| match (base.get(file), names) {
                                (None, None) => true,
                                (None, Some(names)) => contracts::offers(file, now, names),
                                (Some(_), None) => false,
                                (Some(old), Some(names)) => contracts::added(old, now, names),
                            })
                    };
                    let others = duty.part.as_ref() != Some(&author);
                    (part && others && !self.nodes[..last].iter().any(common)).then_some(author)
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
    fn a_finding_of_the_base_stays_there_through_small_steps() {
        let history: &[(&str, &[&str])] = &[("s1", &["b"]), ("s2", &["s1"])];
        // The base calls it "old", the first step renames it and the direct
        // comparison of the base with the head no longer recognizes it.
        let first = commit("s1", &["new"], &["new"]);
        let head = commit("s2", &["new"], &[]);
        assert!(owners(history, vec![("one", first), ("two", head)]).is_empty());
    }
}
