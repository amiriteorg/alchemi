//! Recognize one finding across two snapshots of a project.
//!
//! A line number moves with every edit above it, and a count per file hides a
//! defect that replaces another. So two findings of one rule are the same when
//! two of these three agree: the line survived the edit, the enclosing
//! declaration kept its name, and the statement kept its text.
use super::{Tree, lines, parts};
use alchemi_adapters::sites::{Anchor, Locator};
use alchemi_core::{audit::Issue, fingerprint};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

/// The lines whose statement an earlier version of the file had too, wherever
/// it was.
pub(super) fn older(
    file: &str,
    lines: &BTreeSet<usize>,
    before: &str,
    after: &str,
) -> BTreeSet<usize> {
    if before == after {
        return lines.clone();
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
    let then: BTreeSet<_> = then.values().map(|anchor| &anchor.statement).collect();
    let same = now
        .iter()
        .filter(|(_, anchor)| then.contains(&anchor.statement));
    same.map(|(line, _)| *line).collect()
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
    /// Continue each new finding from the first unused old one that `same` accepts.
    fn join(
        &mut self,
        pairs: &mut [Option<(usize, Change)>],
        mut same: impl FnMut(usize, usize) -> Option<Change>,
    ) {
        self.new.retain(|&j| {
            let found = self
                .old
                .iter()
                .enumerate()
                .find_map(|(at, &i)| Some((at, i, same(i, j)?)));
            if let Some((at, i, change)) = found {
                self.old.remove(at);
                pairs[j] = Some((i, change));
            }
            found.is_none()
        });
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

fn matches(
    old: &[Issue],
    new: &[Issue],
    before: &Tree,
    after: &Tree,
) -> Vec<Option<(usize, Change)>> {
    let mut pairs = vec![None; new.len()];
    let mut rest = Vec::new();
    for mut group in groups(old, new) {
        let rule = old[group.old[0]].rule.as_str();
        // Most findings sit in files nobody touched. Settle those by position.
        let mut places = HashMap::<(&str, usize), Vec<usize>>::new();
        for &i in group.old.iter().rev() {
            let issue = &old[i];
            if in_base(rule) || before.get(&issue.file) == after.get(&issue.file) {
                places.entry((&issue.file, issue.line)).or_default().push(i);
            }
        }
        let mut used = BTreeSet::new();
        group.new.retain(|&j| {
            let place = (new[j].file.as_str(), new[j].line);
            let found = places.get_mut(&place).and_then(Vec::pop);
            if let Some(i) = found {
                pairs[j] = Some((i, Change::Same));
                used.insert(i);
            }
            found.is_none()
        });
        group.old.retain(|i| !used.contains(i));
        if whole(rule) {
            group.join(&mut pairs, |i, j| {
                (old[i].file == new[j].file).then_some(Change::Same)
            });
            group.join(&mut pairs, |i, j| {
                let (from, to) = (&old[i].file, &new[j].file);
                (!after.contains_key(from)
                    && !before.contains_key(to)
                    && before.get(from) == after.get(to))
                .then_some(Change::Moved)
            });
            continue;
        }
        if !group.done() && own_site(&old[group.old[0]]) {
            group.join(&mut pairs, |i, j| {
                (old[i].file == new[j].file).then_some(if old[i].line == new[j].line {
                    Change::Same
                } else {
                    Change::Moved
                })
            });
        }
        if !in_base(rule) && !group.done() {
            rest.push(group);
        }
    }
    if rest.is_empty() {
        return pairs;
    }
    let every = |side: fn(&Group) -> &Vec<usize>| rest.iter().flat_map(side).copied().collect();
    let from = anchors(before, old, &every(|g| &g.old));
    let to = anchors(after, new, &every(|g| &g.new));
    let mut maps = HashMap::<&str, Vec<Option<usize>>>::new();
    for mut group in rest {
        // The line of an earlier finding, if it survived the edit.
        let mut survived = |i: usize, j: usize| {
            let (a, b) = (&old[i], &new[j]);
            if a.file != b.file {
                return None;
            }
            let kept = maps.entry(&b.file).or_insert_with(|| {
                before
                    .get(&b.file)
                    .zip(after.get(&b.file))
                    .map_or_else(Vec::new, |(a, b)| lines::kept(a, b))
            });
            let line = kept.get(b.line.checked_sub(1)?)?.map(|line| line + 1);
            (line == Some(a.line)).then_some(if a.line == b.line {
                Change::Same
            } else {
                Change::Moved
            })
        };
        // The declaration and the statement are both the same. A repeated
        // statement can survive as a line in the wrong function, so names
        // come before lines. Lines only tell equal statements apart here.
        let equal = |i: usize, j: usize| {
            let (x, y) = (from.get(&i)?, to.get(&j)?);
            (x.scope == y.scope && x.statement == y.statement).then_some(x)
        };
        group.join(&mut pairs, |i, j| {
            equal(i, j)?;
            survived(i, j)
        });
        group.join(&mut pairs, |i, j| {
            equal(i, j)?;
            (old[i].file == new[j].file).then_some(Change::Moved)
        });
        // The line survived, and so did its declaration or its statement.
        group.join(&mut pairs, |i, j| {
            let moved = survived(i, j)?;
            let (Some(x), Some(y)) = (from.get(&i), to.get(&j)) else {
                return Some(moved);
            };
            match (x.statement == y.statement, x.scope == y.scope) {
                (true, _) => Some(moved),
                (false, true) => Some(Change::Edited),
                (false, false) => None,
            }
        });
        // Unnamed code can only follow a file that moved.
        group.join(&mut pairs, |i, j| {
            let anchor = equal(i, j)?;
            (anchor.named || !after.contains_key(&old[i].file)).then_some(Change::Moved)
        });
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
        assert_eq!(old(before, &[1, 2, 6, 9]), [1]);
        let before =
            "import {\n  b,\n  c,\n} from 'b'; // Moved.\nimport a from 'x';\nimport e from 'e';\n";
        assert_eq!(old(before, &[1, 2, 6, 9]), [2, 9]);
        assert_eq!(old(after, &[1, 9]), [1, 9]);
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
