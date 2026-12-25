//! Recognize one finding across two snapshots of a project.
//!
//! A line number moves with every edit above it, and a count per file hides a
//! defect that replaces another. So two findings of one rule are the same when
//! two of these three agree: the line survived the edit, the enclosing
//! declaration kept its name, and the statement kept its text.
use super::{Tree, lines, parts};
use alchemi_adapters::sites::{Anchor, Locator};
use alchemi_core::{audit::Issue, fingerprint};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    hash::Hash,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Change {
    /// Same statement in the same place.
    Same,
    /// Same statement on another line or in another file.
    Moved,
    /// Same place, but the statement itself was edited.
    Edited,
    /// Same place, but further over its size budget than before.
    Grown,
}

// These describe a file, not a statement in it.
fn whole(rule: &str) -> bool {
    matches!(
        rule,
        "testing.no-import"
            | "syntax.parse"
            | "budget.module-bytes"
            | "policy.disabled"
            | "cargo.ungated-dependency"
            | "cargo.missing-feature"
            | parts::UNTESTED
    )
}

/// The line of a removal refers to the comparison base, not to the head.
pub(super) fn in_base(rule: &str) -> bool {
    rule.starts_with("change.removed-")
}

// Some rules name their own site in the evidence and choose what it is bound
// to, such as the test. Two findings that agree on it need no second opinion.
fn own_site(issue: &Issue) -> bool {
    issue.evidence.len() != evidence(issue).len()
}

/// The evidence without a rule's own site. That one may be a hash of literal
/// source text, which somebody could use to test a guess.
pub(super) fn evidence(issue: &Issue) -> &str {
    issue
        .evidence
        .rsplit_once(" Site ")
        .filter(|(_, id)| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or(&issue.evidence, |(text, _)| text)
}

// A size budget puts its measurement in the evidence. An oversized function
// stays one finding whatever it measures now.
fn measured(issue: &Issue) -> Option<usize> {
    let size = issue.evidence.split(' ').next()?;
    size.parse()
        .ok()
        .filter(|_| issue.rule.starts_with("budget."))
}

fn key(issue: &Issue) -> (&str, &str) {
    let evidence = match measured(issue) {
        Some(_) => "",
        None => &issue.evidence,
    };
    (&issue.rule, evidence)
}

/// Parse each file once, and only if one of its findings needs an anchor.
fn anchors(files: &Tree, issues: &[Issue], wanted: &BTreeSet<usize>) -> HashMap<usize, Anchor> {
    let mut lines = BTreeMap::<&str, BTreeSet<usize>>::new();
    for &i in wanted {
        let issue = &issues[i];
        lines.entry(&issue.file).or_default().insert(issue.line);
    }
    let mut locator = Locator::default();
    let found: HashMap<_, _> = lines
        .into_iter()
        .filter_map(|(file, lines)| Some((file, locator.anchors(file, files.get(file)?, &lines))))
        .collect();
    wanted
        .iter()
        .filter_map(|&i| {
            let anchor = found.get(issues[i].file.as_str())?.get(&issues[i].line)?;
            Some((i, anchor.clone()))
        })
        .collect()
}

/// The lines whose statement an earlier version of the file had too, and where
/// it was then.
pub(super) fn older(
    file: &str,
    lines: &BTreeSet<usize>,
    before: &str,
    after: &str,
) -> BTreeMap<usize, usize> {
    if before == after {
        return lines.iter().map(|&line| (line, line)).collect();
    }
    let mut locator = Locator::default();
    let now = locator.anchors(file, after, lines);
    // Only a line with the same text can start the same statement.
    let rows = || (1..).zip(after.lines().map(str::trim));
    let texts: BTreeSet<_> = rows()
        .filter(|(n, _)| lines.contains(n))
        .map(|(_, row)| row)
        .collect();
    let places = (1..)
        .zip(before.lines())
        .filter(|(_, row)| texts.contains(row.trim()));
    let then = locator.anchors(file, before, &places.map(|(n, _)| n).collect());
    let mut first = BTreeMap::new();
    for (&line, anchor) in &then {
        let at = first.entry(&anchor.statement).or_insert(line);
        *at = line.min(*at);
    }
    now.iter()
        .filter_map(|(&line, anchor)| Some((line, *first.get(&anchor.statement)?)))
        .collect()
}

/// An exportable identity for each wanted finding. It covers the rule, the file
/// and the shape of the code, never a line number or a value from the source.
/// Equal code in one place has an equal site.
pub(super) fn sites(
    issues: &[Issue],
    wanted: &BTreeSet<usize>,
    base: &Tree,
    files: &Tree,
) -> BTreeMap<usize, String> {
    let (removed, current): (BTreeSet<_>, _) = wanted
        .iter()
        .filter(|&&i| !whole(&issues[i].rule))
        .partition(|&&i| in_base(&issues[i].rule));
    let mut shapes = anchors(base, issues, &removed);
    shapes.extend(anchors(files, issues, &current));
    let site = |i: usize| {
        let issue = &issues[i];
        let text = measured(issue).map_or_else(|| evidence(issue), |_| "");
        let shape = shapes.get(&i).map_or("", |anchor| &anchor.shape);
        fingerprint(["site/v1", &issue.rule, &issue.file, text, shape])
    };
    wanted.iter().map(|&i| (i, site(i))).collect()
}

/// Findings of one rule with the same evidence, by position in the two inputs.
struct Group {
    old: Vec<usize>,
    new: Vec<usize>,
}

impl Group {
    /// Continue each new finding from the first unused old one that has the same
    /// key and that `same` accepts. A large change can move thousands of files,
    /// so nothing may compare every old finding with every new one.
    fn join<K: Hash + Eq>(
        &mut self,
        pairs: &mut [Option<(usize, Change)>],
        from: impl Fn(usize) -> Option<K>,
        to: impl Fn(usize) -> Option<K>,
        same: impl Fn(usize, usize) -> Option<Change>,
    ) {
        let mut places = HashMap::<K, VecDeque<usize>>::new();
        for &i in &self.old {
            if let Some(key) = from(i) {
                places.entry(key).or_default().push_back(i);
            }
        }
        let mut used = BTreeSet::new();
        self.new.retain(|&j| {
            let Some(list) = to(j).and_then(|key| places.get_mut(&key)) else {
                return true;
            };
            let mut places = list.iter().enumerate();
            let found = places.find_map(|(at, &i)| Some((at, i, same(i, j)?)));
            if let Some((at, i, change)) = found {
                list.remove(at);
                used.insert(i);
                pairs[j] = Some((i, change));
            }
            found.is_none()
        });
        self.old.retain(|i| !used.contains(i));
    }

    fn done(&self) -> bool {
        self.old.is_empty() || self.new.is_empty()
    }
}

fn groups(old: &[Issue], new: &[Issue]) -> Vec<Group> {
    let mut groups = BTreeMap::<(&str, &str), Group>::new();
    for (i, issue) in old.iter().enumerate() {
        groups
            .entry(key(issue))
            .or_insert_with(|| Group {
                old: vec![],
                new: vec![],
            })
            .old
            .push(i);
    }
    for (j, issue) in new.iter().enumerate() {
        if let Some(group) = groups.get_mut(&key(issue)) {
            group.new.push(j);
        }
    }
    groups.into_values().filter(|g| !g.done()).collect()
}

/// For each current finding, the earlier finding it continues. An earlier
/// finding is used once, so a copy of a defect is still new.
pub(super) fn pair(
    old: &[Issue],
    new: &[Issue],
    before: &Tree,
    after: &Tree,
) -> Vec<Option<(usize, Change)>> {
    let mut pairs = matches(old, new, before, after);
    for (pair, issue) in pairs.iter_mut().zip(new) {
        if let Some((i, change)) = pair
            && measured(&old[*i]) < measured(issue)
        {
            *change = Change::Grown;
        }
    }
    pairs
}

/// The declaration around a finding and its statement.
fn names(anchor: &Anchor) -> (&str, &str) {
    (&anchor.scope, &anchor.statement)
}

fn matches(
    old: &[Issue],
    new: &[Issue],
    before: &Tree,
    after: &Tree,
) -> Vec<Option<(usize, Change)>> {
    let mut pairs = vec![None; new.len()];
    let mut rest = Vec::new();
    let mut touched = HashMap::<&str, bool>::new();
    let from = |i: usize| old[i].file.as_str();
    let to = |j: usize| new[j].file.as_str();
    // The same place in both versions, or another one.
    let place = |i: usize, j: usize| match (from(i), old[i].line) == (to(j), new[j].line) {
        true => Change::Same,
        false => Change::Moved,
    };
    for mut group in groups(old, new) {
        let rule = old[group.old[0]].rule.as_str();
        // Most findings sit in files nobody touched. Settle those by position.
        let mut places = HashMap::<(&str, usize), Vec<usize>>::new();
        for &i in group.old.iter().rev() {
            let edited = || before.get(from(i)) != after.get(from(i));
            if in_base(rule) || !*touched.entry(from(i)).or_insert_with(edited) {
                places.entry((from(i), old[i].line)).or_default().push(i);
            }
        }
        let mut used = BTreeSet::new();
        group.new.retain(|&j| {
            let found = places.get_mut(&(to(j), new[j].line)).and_then(Vec::pop);
            if let Some(i) = found {
                pairs[j] = Some((i, Change::Same));
                used.insert(i);
            }
            found.is_none()
        });
        group.old.retain(|i| !used.contains(i));
        let files = (|i| Some(from(i)), |j| Some(to(j)));
        if whole(rule) {
            group.join(&mut pairs, files.0, files.1, |_, _| Some(Change::Same));
            // A file that moved without a change to its text.
            let gone = |i| (!after.contains_key(from(i))).then(|| before.get(from(i)));
            let added = |j| (!before.contains_key(to(j))).then(|| after.get(to(j)));
            group.join(&mut pairs, gone, added, |_, _| Some(Change::Moved));
            continue;
        }
        if !group.done() && own_site(&old[group.old[0]]) {
            group.join(&mut pairs, files.0, files.1, |i, j| Some(place(i, j)));
        }
        if !in_base(rule) && !group.done() {
            rest.push(group);
        }
    }
    if rest.is_empty() {
        return pairs;
    }
    let every = |side: fn(&Group) -> &Vec<usize>| rest.iter().flat_map(side).copied().collect();
    let (earlier, later) = (every(|g| &g.old), every(|g| &g.new));
    let was = anchors(before, old, &earlier);
    let is = anchors(after, new, &later);
    // The line of an earlier finding, if it survived the edit.
    let files: BTreeSet<_> = earlier.iter().map(|&i| from(i)).collect();
    let mut maps = HashMap::<&str, Vec<Option<usize>>>::new();
    let mut survived = HashMap::<usize, usize>::new();
    for &j in later.iter().filter(|&&j| files.contains(to(j))) {
        let kept = maps.entry(to(j)).or_insert_with(|| {
            let texts = before.get(to(j)).zip(after.get(to(j)));
            texts.map_or_else(Vec::new, |(a, b)| lines::kept(a, b))
        });
        let line = new[j].line.checked_sub(1).and_then(|line| *kept.get(line)?);
        survived.extend(line.map(|line| (j, line + 1)));
    }
    let row = |i: usize| (from(i), old[i].line);
    let kept = |j| Some((to(j), *survived.get(&j)?));
    let (was_in, is_in) = (|i| was.get(&i).map(names), |j| is.get(&j).map(names));
    for mut group in rest {
        // The declaration and the statement are both the same. A repeated
        // statement can survive as a line in the wrong function, so names
        // come before lines. Lines only tell equal statements apart here.
        group.join(
            &mut pairs,
            |i| Some((was_in(i)?, row(i))),
            |j| Some((is_in(j)?, kept(j)?)),
            |i, j| Some(place(i, j)),
        );
        group.join(
            &mut pairs,
            |i| Some((was_in(i)?, from(i))),
            |j| Some((is_in(j)?, to(j))),
            |_, _| Some(Change::Moved),
        );
        // The line survived, and so did its declaration or its statement.
        group.join(
            &mut pairs,
            |i| Some(row(i)),
            kept,
            |i, j| match was.get(&i).zip(is.get(&j)) {
                Some((x, y)) if x.statement != y.statement => {
                    (x.scope == y.scope).then_some(Change::Edited)
                }
                _ => Some(place(i, j)),
            },
        );
        // Unnamed code can only follow a file that moved.
        let follows = |i| was[&i].named || !after.contains_key(from(i));
        group.join(
            &mut pairs,
            |i| was_in(i).filter(|_| follows(i)),
            is_in,
            |_, _| Some(Change::Moved),
        );
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::audit::Priority;

    fn issue(file: &str, line: usize, evidence: &str) -> Issue {
        Issue {
            dependency: None,
            end_line: None,
            priority: Priority::Review,
            rule: "quality.empty-catch".into(),
            file: file.into(),
            line,
            title: String::new(),
            evidence: evidence.into(),
            action: String::new(),
        }
    }

    fn files(list: &[(&str, &str)]) -> Tree<'static> {
        Tree::alone(list)
    }

    const A: &str = "function a() {\n  try { one(); } catch {}\n}\n";
    const B: &str = "function b() {\n  try { one(); } catch {}\n}\n";

    #[test]
    fn a_statement_is_as_old_as_the_first_version_that_had_it() {
        let after = "import a from 'a';\nimport {\n  b,\n  c,\n} from 'b';\nimport {\n  d,\n} from 'd';\n  import e from 'e';\n";
        let old = |before: &str, lines: &[usize]| {
            let lines = lines.iter().copied().collect();
            Vec::from_iter(older("a.ts", &lines, before, after))
        };
        // The order doesn't matter, and an equal first line is not enough.
        let before = "import {\n  b,\n  c\n} from 'b';\n\nimport {\n  x,\n} from 'd';\n  import a from 'a';\n";
        assert_eq!(old(before, &[1, 2, 6, 9]), [(1, 9)]);
        // The first one counts if there were several.
        let before = "import {\n  b,\n  c,\n} from 'b'; // Moved.\nimport a from 'x';\nimport e from 'e';\nimport e from 'e';\n";
        assert_eq!(old(before, &[1, 2, 6, 9]), [(2, 1), (9, 6)]);
        assert_eq!(old(after, &[1, 9]), [(1, 1), (9, 9)]);
        assert!(old("", &[1, 9]).is_empty());
        // A line without a statement is no older than its own version.
        assert!(old("\n", &[40]).is_empty());
    }

    #[test]
    fn two_of_line_scope_and_statement_must_agree() {
        let run = |old: &str, new: &str, from: usize, to: usize| {
            pair(
                &[issue("a.js", from, "x")],
                &[issue("a.js", to, "x")],
                &files(&[("a.js", old)]),
                &files(&[("a.js", new)]),
            )[0]
            .map(|(_, change)| change)
        };
        assert_eq!(run(A, A, 2, 2), Some(Change::Same));
        assert_eq!(run(A, &format!("\n{A}"), 2, 3), Some(Change::Moved));
        // Line and statement survive a rename of the function.
        assert_eq!(run(A, B, 2, 2), Some(Change::Same));
        // Line and scope survive an edit inside a multi-line statement.
        let long = "function a() {\n  try {\n    one();\n  } catch {}\n}\n";
        assert_eq!(
            run(long, &long.replace("one", "two"), 4, 4),
            Some(Change::Edited)
        );
        // Scope and statement survive a move past another function.
        let other = "function other() {\n  work();\n}\n";
        assert_eq!(
            run(&format!("{A}{other}"), &format!("{other}{A}"), 2, 5),
            Some(Change::Moved)
        );
        // Only one of the three agrees.
        assert_eq!(
            run(
                long,
                &long
                    .replace("one", "two")
                    .replace("function a", "function b"),
                4,
                4
            ),
            None
        );
        let fixed = "function a() {\n  one();\n}\n";
        assert_eq!(run(&format!("{A}{B}"), &format!("{fixed}{B}"), 2, 5), None);
    }

    #[test]
    fn a_repeated_statement_stays_with_its_function() {
        let named = |names: &[&str]| -> String {
            names
                .iter()
                .map(|name| A.replace("a()", &format!("{name}()")))
                .collect()
        };
        let list = |n: usize| -> Vec<_> { (0..n).map(|n| issue("a.js", n * 3 + 2, "x")).collect() };
        let run = |old: &[&str], new: &[&str]| -> Vec<_> {
            pair(
                &list(old.len()),
                &list(new.len()),
                &files(&[("a.js", &named(old))]),
                &files(&[("a.js", &named(new))]),
            )
            .into_iter()
            .map(|pair| pair.map(|(i, _)| i))
            .collect()
        };
        // The last lines of both files are equal, but "y" is in the middle now.
        assert_eq!(run(&["y"], &["x", "y", "z"]), [None, Some(0), None]);
        assert_eq!(run(&["x", "y"], &["y", "z"]), [Some(1), None]);
        assert_eq!(run(&["x", "y"], &["y", "x"]), [Some(1), Some(0)]);
    }

    #[test]
    fn different_evidence_or_a_second_copy_is_never_the_same_finding() {
        let before = files(&[("a.js", A)]);
        let old = [issue("a.js", 2, "x")];
        assert_eq!(
            pair(&old, &[issue("a.js", 2, "y")], &before, &before),
            [None]
        );
        let after = files(&[("a.js", A), ("b.js", A)]);
        assert_eq!(
            pair(
                &old,
                &[issue("a.js", 2, "x"), issue("b.js", 2, "x")],
                &before,
                &after
            ),
            [Some((0, Change::Same)), None]
        );
        let moved = files(&[("b.js", A)]);
        assert_eq!(
            pair(&old, &[issue("b.js", 2, "x")], &before, &moved),
            [Some((0, Change::Moved))]
        );
    }

    #[test]
    fn equal_findings_continue_in_order_and_only_once() {
        let run = |rule: &str, old: &str, from: &[usize], new: &str, to: &[usize]| {
            let list = |lines: &[usize]| -> Vec<_> {
                let one = |&line: &usize| Issue {
                    rule: rule.into(),
                    ..issue("a.js", line, &format!("x Site {}", "a".repeat(64)))
                };
                lines.iter().map(one).collect()
            };
            let (before, after) = (files(&[("a.js", old)]), files(&[("a.js", new)]));
            pair(&list(from), &list(to), &before, &after)
        };
        let moved = |i| Some((i, Change::Moved));
        // Nothing but their order tells these apart.
        let lines = |n: usize| "a();\n".repeat(n);
        let pairs = run("x.guard", &lines(3), &[1, 2], &lines(4), &[3, 4]);
        assert_eq!(pairs, [moved(0), moved(1)]);
        let pairs = run("x.guard", &lines(3), &[1], &lines(4), &[3, 4]);
        assert_eq!(pairs, [moved(0), None]);
    }

    #[test]
    fn lines_tell_equal_statements_in_one_function_apart() {
        let run = |old: &str, from: &[usize], new: &str, to: &[usize]| {
            let list = |lines: &[usize]| -> Vec<_> {
                lines.iter().map(|&line| issue("a.js", line, "x")).collect()
            };
            let (before, after) = (files(&[("a.js", old)]), files(&[("a.js", new)]));
            pair(&list(from), &list(to), &before, &after)
        };
        let code = |parts: &[&str]| format!("function a() {{\n{}}}\n", parts.concat());
        let (empty, one, two) = ("  try { a(); } catch {}\n", "  one();\n", "  two();\n");
        let both = code(&[empty, one, empty, two]);
        // The first of the two is gone.
        let pairs = run(&both, &[2, 4], &code(&[one, empty, two]), &[3]);
        assert_eq!(pairs, [Some((1, Change::Moved))]);
        // Both keep their places next to an edit, and a third one is new.
        let more = code(&[empty, one, empty, two, empty]);
        let pairs = run(&both, &[2, 4], &more, &[2, 4, 6]);
        assert_eq!(
            pairs,
            [Some((0, Change::Same)), Some((1, Change::Same)), None]
        );
    }

    #[test]
    fn a_finding_follows_its_file_only_if_that_one_is_gone() {
        let run = |rule: &str, before: &[(&str, &str)], after: &[(&str, &str)]| {
            let one = |file: &str| Issue {
                rule: rule.into(),
                ..issue(file, 1, "x")
            };
            pair(
                &[one("a.js")],
                &[one("b.js")],
                &files(before),
                &files(after),
            )[0]
        };
        let moved = Some((0, Change::Moved));
        let (code, other) = ("debugger;\n", "other();\n");
        for rule in ["testing.no-import", "quality.debugger"] {
            assert_eq!(run(rule, &[("a.js", code)], &[("b.js", code)]), moved);
            let copied = [("a.js", other), ("b.js", code)];
            assert_eq!(run(rule, &[("a.js", code)], &copied), None, "{rule}");
        }
        // The other file was there before, with a place of its own.
        let both = [("a.js", code), ("b.js", other)];
        assert_eq!(run("testing.no-import", &both, &[("b.js", code)]), None);
    }

    #[test]
    fn thousands_of_findings_find_their_earlier_ones_soon() {
        let count = 20_000;
        let started = std::time::Instant::now();
        let path = |folder: &str, n: usize| format!("{folder}/{n}.js");
        let tree = |folder: &str| {
            let files: Vec<_> = (0..count)
                .map(|n| (path(folder, n), A.replace("one", &format!("f{n}"))))
                .collect();
            let files = files
                .iter()
                .map(|(file, text)| (file.as_str(), text.as_str()));
            Tree::alone(&files.collect::<Vec<_>>())
        };
        let (before, after) = (tree("old"), tree("new"));
        for (rule, line) in [("testing.no-import", 1), ("quality.empty-catch", 2)] {
            let list = |folder: &str| -> Vec<_> {
                let one = |n| Issue {
                    rule: rule.into(),
                    ..issue(&path(folder, n), line, "x")
                };
                (0..count).map(one).collect()
            };
            // The last file comes first now.
            let new: Vec<_> = list("new").into_iter().rev().collect();
            let pairs = pair(&list("old"), &new, &before, &after);
            let expected = (0..count).rev().map(|i| Some((i, Change::Moved)));
            assert!(pairs.into_iter().eq(expected), "{rule}");
        }
        let time = started.elapsed();
        assert!(time < std::time::Duration::from_secs(60), "{time:?}");
    }

    #[test]
    fn an_oversized_function_stays_one_finding_and_growth_is_visible() {
        let body = |n: usize| {
            format!(
                "function big() {{\n{}}}\nfunction other() {{}}\n",
                "  work();\n".repeat(n)
            )
        };
        let big = |line, lines: usize| Issue {
            rule: "budget.function-lines".into(),
            ..issue(
                "a.js",
                line,
                &format!("{lines} lines against a limit of 3."),
            )
        };
        let run = |from: usize, to: usize| {
            pair(
                &[big(1, from + 2)],
                &[big(1, to + 2)],
                &files(&[("a.js", &body(from))]),
                &files(&[("a.js", &body(to))]),
            )[0]
        };
        assert_eq!(run(5, 5), Some((0, Change::Same)));
        assert_eq!(run(5, 4), Some((0, Change::Edited)));
        assert_eq!(run(5, 6), Some((0, Change::Grown)));
        let module = |bytes: usize| Issue {
            rule: "budget.module-bytes".into(),
            ..issue("a.js", 1, &format!("{bytes} bytes against a limit of 9."))
        };
        let (before, after) = (files(&[("a.js", A)]), files(&[("a.js", B)]));
        for (from, to, change) in [(40, 30, Change::Same), (30, 40, Change::Grown)] {
            assert_eq!(
                pair(&[module(from)], &[module(to)], &before, &after),
                [Some((0, change))]
            );
        }
    }

    #[test]
    fn an_exported_site_survives_new_lines_and_never_depends_on_a_value() {
        let run = |text: &str, lines: &[usize]| {
            let list: Vec<_> = lines.iter().map(|&n| issue("a.js", n, "x")).collect();
            let files = files(&[("a.js", text)]);
            sites(&list, &(0..list.len()).collect(), &files, &files)
        };
        let first = run(A, &[2]);
        assert_eq!(first, run(&format!("\n\n{A}"), &[4]));
        assert_ne!(first, run(B, &[2]));
        let twice = "function a() {\n  try { one(); } catch {}\n  try { one(); } catch {}\n}\n";
        let twice = run(twice, &[2, 3]);
        assert_eq!((&twice[&0], &twice[&1]), (&first[&0], &first[&0]));
        let key = |value: &str| run(&format!("const apiKey = '{value}';\n"), &[1]);
        assert_eq!(key("one"), key("two"));
        // A rule's own site can be a hash of literal text. Leave it out.
        let list = |c: &str| [issue("a.js", 2, &format!("x Site {}", c.repeat(64)))];
        let one = BTreeSet::from([0]);
        let source = files(&[("a.js", A)]);
        assert_eq!(evidence(&list("a")[0]), "x");
        assert_eq!(
            sites(&list("a"), &one, &source, &source),
            sites(&list("b"), &one, &source, &source)
        );
        // The line of a removal is a line of the base.
        let gone = Issue {
            rule: "change.removed-export".into(),
            ..issue("a.js", 1, "x")
        };
        let after = files(&[]);
        let named = |text| {
            sites(
                std::slice::from_ref(&gone),
                &one,
                &files(&[("a.js", text)]),
                &after,
            )
        };
        assert_ne!(named(A), named(B));
    }

    #[test]
    fn a_rule_that_names_its_site_decides_what_the_site_is_bound_to() {
        let site = |c: &str| format!("Guard. Site {}", c.repeat(64));
        assert!(own_site(&issue("a", 1, &site("a"))));
        assert!(!own_site(&issue("a", 1, "Guard. Site 12")));
        let (before, after) = (files(&[("a.js", A)]), files(&[("a.js", B)]));
        let run = |old: &str, new: &str| {
            pair(
                &[issue("a.js", 2, &site(old))],
                &[issue("a.js", 2, &site(new))],
                &before,
                &after,
            )[0]
        };
        assert_eq!(run("a", "a"), Some((0, Change::Same)));
        assert_eq!(run("a", "b"), None);
    }
}
