//! List a file's test cases and assertions, so a repair can show it kept them.
//! Titles and assertions are hashed for comparison in memory, never exported.
use crate::{callee, sites};
use alchemi_core::fingerprint;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use tree_sitter::{Node, Parser};

/// One assertion, with the lines it spans.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Check {
    id: String,
    pub line: usize,
    end: usize,
}

/// One test, one suite, or the code outside both.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Case {
    id: String,
    pub line: usize,
    skipped: bool,
    checks: Vec<Check>,
}

impl Case {
    /// Equal for two cases with the same titles and the same assertions. Code
    /// outside every case has nothing to compare without an assertion.
    pub fn key(&self) -> Option<String> {
        let checks = self.checks.iter().map(|check| check.id.as_str());
        let parts = [self.id.as_str()].into_iter().chain(checks);
        (!self.id.is_empty() || !self.checks.is_empty()).then(|| fingerprint(parts))
    }

    pub fn skipped(&self) -> bool {
        self.skipped
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Loss {
    /// The case is gone. The line refers to the earlier file.
    Case,
    /// The case no longer always runs. The line refers to the current file.
    Skipped,
    /// The assertion was removed or edited. The line refers to the earlier file.
    Check,
}

#[derive(Default)]
pub struct Reader(Parser);

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn tokens(node: Node, source: &str) -> String {
    let mut parts = Vec::new();
    crate::visit(node, |part| {
        if part.child_count() == 0 && !part.is_extra() {
            parts.push(text(part, source));
        }
    });
    fingerprint(parts)
}

/// What a node means for the inventory.
enum Mark {
    /// Opens a case or suite. Its title and whether it can be left out of a run.
    Open(String, bool),
    /// An assertion. Nothing inside it counts again.
    Check,
    /// Leaves the current case out of a run.
    Skip,
}

const SUITES: [&str; 8] = [
    "test",
    "it",
    "describe",
    "suite",
    "context",
    "specify",
    "fit",
    "fdescribe",
];
const DISABLED: [&str; 4] = ["xit", "xtest", "xdescribe", "xcontext"];

struct Chain<'a> {
    root: &'a str,
    names: Vec<&'a str>,
}

// Follow test.each(rows).skip('title') or expect(x).not.toBe(1) to its first name.
fn chain<'a>(call: Node, source: &'a str) -> Option<Chain<'a>> {
    let mut names = Vec::new();
    let mut node = callee(call)?;
    loop {
        match node.kind() {
            "member_expression" => {
                names.push(text(node.child_by_field_name("property")?, source));
                node = node.child_by_field_name("object")?;
            }
            "call_expression" => node = callee(node)?,
            "await_expression" | "parenthesized_expression" | "non_null_expression" => {
                node = node.named_child(0)?;
            }
            _ => break,
        }
    }
    matches!(node.kind(), "identifier" | "this").then(|| Chain {
        root: text(node, source),
        names,
    })
}

fn callback(node: Node) -> bool {
    matches!(
        node.kind(),
        "arrow_function" | "function_expression" | "generator_function"
    )
}

fn off(name: &str) -> bool {
    matches!(
        name,
        "skip" | "skipIf" | "runIf" | "todo" | "fixme" | "fails" | "failing" | "xfail"
    )
}

fn web(node: Node, source: &str, imported: &HashSet<&str>) -> Option<Mark> {
    if node.kind() != "call_expression" {
        return None;
    }
    let chain = chain(node, source)?;
    let arguments = node.child_by_field_name("arguments")?;
    let mut cursor = arguments.walk();
    let list: Vec<_> = arguments
        .named_children(&mut cursor)
        .filter(|n| !n.is_extra())
        .collect();
    let runs = list.iter().any(|n| callback(*n));
    let suite = SUITES.contains(&chain.root) || DISABLED.contains(&chain.root);
    let nested = matches!(chain.names.first(), Some(&("test" | "it" | "step")));
    let titled = list
        .first()
        .is_some_and(|n| matches!(n.kind(), "string" | "template_string"));
    if (suite && (runs || titled)) || (nested && runs) {
        let option = |object: &Node| {
            object.kind() == "object"
                && object.named_children(&mut object.walk()).any(|pair| {
                    pair.child_by_field_name("key").is_some_and(|key| {
                        off(text(key, source).trim_matches(['\'', '"']))
                            && pair
                                .child_by_field_name("value")
                                .is_none_or(|value| text(value, source) != "false")
                    })
                })
        };
        let skipped = DISABLED.contains(&chain.root)
            || chain.names.iter().any(|name| off(name))
            || list.iter().any(option);
        return Some(Mark::Open(
            list.first().map(|n| tokens(*n, source)).unwrap_or_default(),
            skipped,
        ));
    }
    let assertion = matches!(
        chain.root,
        "expect" | "assert" | "expectTypeOf" | "assertType" | "chai" | "should"
    ) || imported.contains(chain.root)
        || chain
            .names
            .iter()
            .any(|name| name.starts_with("assert") || matches!(*name, "should" | "expect"))
        || (matches!(chain.root, "t" | "tap")
            && matches!(
                chain.names.first(),
                Some(
                    &("is"
                        | "not"
                        | "true"
                        | "false"
                        | "truthy"
                        | "falsy"
                        | "deepEqual"
                        | "notDeepEqual"
                        | "like"
                        | "throws"
                        | "throwsAsync"
                        | "notThrows"
                        | "regex"
                        | "snapshot"
                        | "plan"
                        | "fail"
                        | "equal"
                        | "same"
                        | "ok"
                        | "notOk"
                        | "match")
                )
            ));
    if assertion {
        return Some(Mark::Check);
    }
    // ctx.skip(), this.skip() and Playwright's test.skip(condition).
    chain
        .names
        .first()
        .is_some_and(|name| off(name) && (suite || !runs))
        .then_some(Mark::Skip)
}

fn python(node: Node, source: &str) -> Option<Mark> {
    match node.kind() {
        "function_definition" | "class_definition" => {
            let name = text(node.child_by_field_name("name")?, source);
            if !name.starts_with("test") && !name.starts_with("Test") {
                return None;
            }
            let decorators = node.parent().filter(|p| p.kind() == "decorated_definition");
            let skipped = decorators.is_some_and(|parent| {
                parent.children(&mut parent.walk()).any(|n| {
                    n.kind() == "decorator" && {
                        let mark = text(n, source).to_ascii_lowercase();
                        ["skip", "xfail", "expectedfailure"]
                            .iter()
                            .any(|word| mark.contains(word))
                    }
                })
            });
            Some(Mark::Open(name.to_owned(), skipped))
        }
        "assert_statement" => Some(Mark::Check),
        "assignment" if text(node.child_by_field_name("left")?, source) == "pytestmark" => {
            text(node, source).contains("skip").then_some(Mark::Skip)
        }
        "call" => {
            let function = node.child_by_field_name("function")?;
            let name = function
                .child_by_field_name("attribute")
                .map_or_else(|| text(function, source), |n| text(n, source));
            match name {
                "skip" | "skipTest" | "xfail" | "importorskip" | "SkipTest" => Some(Mark::Skip),
                "fail" | "raises" | "warns" | "deprecated_call" => Some(Mark::Check),
                _ => name.starts_with("assert").then_some(Mark::Check),
            }
        }
        _ => None,
    }
}

fn rust(node: Node, source: &str) -> Option<Mark> {
    if node.kind() == "macro_invocation" {
        let name = text(node.child_by_field_name("macro")?, source);
        return name
            .rsplit("::")
            .next()?
            .contains("assert")
            .then_some(Mark::Check);
    }
    if !matches!(node.kind(), "function_item" | "mod_item") {
        return None;
    }
    let mut test = false;
    let mut skipped = false;
    let mut sibling = node.prev_sibling();
    while let Some(attribute) = sibling.filter(|n| {
        matches!(
            n.kind(),
            "attribute_item" | "line_comment" | "block_comment"
        )
    }) {
        if let Some(body) = attribute
            .named_child(0)
            .filter(|_| attribute.kind() == "attribute_item")
        {
            let body = text(body, source);
            let name = body.split(['(', '=', ' ']).next().unwrap_or_default();
            match name.rsplit("::").next().unwrap_or_default() {
                "test" | "rstest" | "test_case" | "wasm_bindgen_test" | "quickcheck" => test = true,
                "ignore" | "cfg_attr" => skipped = true,
                "cfg" if body != "cfg(test)" => skipped = true,
                _ => {}
            }
        }
        sibling = attribute.prev_sibling();
    }
    (test || node.kind() == "mod_item").then(|| {
        let name = node.child_by_field_name("name");
        Mark::Open(
            name.map(|n| text(n, source).to_owned()).unwrap_or_default(),
            skipped,
        )
    })
}

// Names bound to an assertion module, such as import { equal } from 'node:assert'.
fn imported<'a>(root: Node, source: &'a str) -> HashSet<&'a str> {
    let mut names = HashSet::new();
    for statement in root.named_children(&mut root.walk()) {
        if statement.kind() != "import_statement"
            || !statement
                .child_by_field_name("source")
                .is_some_and(|module| {
                    let module = text(module, source).trim_matches(['\'', '"']);
                    matches!(
                        module.trim_start_matches("node:"),
                        "assert" | "assert/strict" | "chai" | "uvu/assert"
                    )
                })
        {
            continue;
        }
        crate::visit(statement, |node| {
            if node.kind() == "identifier" {
                names.insert(text(node, source));
            }
        });
    }
    names
}

impl Reader {
    /// The code outside every case comes first. `None` means this file cannot
    /// be read, so nobody can tell whether it kept its checks.
    pub fn cases(&mut self, file: &str, source: &str) -> Option<Vec<Case>> {
        // No matcher knows Swift tests yet. An empty list would look complete.
        if file.ends_with(".swift") {
            return None;
        }
        let tree = sites::parse(&mut self.0, file, source)?;
        let root = tree.root_node();
        let (py, rs) = (file.ends_with(".py"), file.ends_with(".rs"));
        let names = if py || rs {
            HashSet::new()
        } else {
            imported(root, source)
        };
        let mut cases = vec![Case {
            id: String::new(),
            line: 1,
            skipped: false,
            checks: vec![],
        }];
        // Open cases as depth, position and title path.
        let mut open = vec![(0, 0, Vec::<String>::new())];
        let mut cursor = root.walk();
        loop {
            let (node, depth) = (cursor.node(), cursor.depth());
            while open.len() > 1 && open.last().is_some_and(|(at, _, _)| *at >= depth) {
                open.pop();
            }
            let (_, current, path) = open.last().unwrap();
            // In test.each(rows)('title', run) the inner call is not a case.
            let mark = if cursor.field_name() == Some("function") {
                None
            } else if py {
                python(node, source)
            } else if rs {
                rust(node, source)
            } else {
                web(node, source, &names)
            };
            // The case below a decorator already reads it.
            let mut descend = node.kind() != "decorator";
            match mark {
                Some(Mark::Open(title, skipped)) => {
                    let mut path = path.clone();
                    path.push(title);
                    let case = Case {
                        id: fingerprint(path.iter().map(String::as_str)),
                        line: node.start_position().row + 1,
                        skipped: skipped || cases[*current].skipped,
                        checks: vec![],
                    };
                    open.push((depth, cases.len(), path));
                    cases.push(case);
                }
                Some(Mark::Check) => {
                    cases[*current].checks.push(Check {
                        id: tokens(node, source),
                        line: node.start_position().row + 1,
                        end: node.end_position().row + 1,
                    });
                    descend = false;
                }
                Some(Mark::Skip) => cases[*current].skipped = true,
                None => {}
            }
            if descend && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    // A skip outside every case applies to all of them.
                    if cases[0].skipped {
                        cases.iter_mut().for_each(|case| case.skipped = true);
                    }
                    return Some(cases);
                }
            }
        }
    }
}

/// Compare every test file a repair changed. Moving a case to another file or
/// giving it another title is fine. Losing it, skipping it or losing one of its
/// assertions is not. `own` holds the lines of the findings under repair, whose
/// assertions may change. Returns the file, the line and what was lost.
pub fn weakened<'a>(
    before: &[(&'a str, Vec<Case>)],
    after: &[(&'a str, Vec<Case>)],
    own: &BTreeSet<(&str, usize)>,
) -> BTreeSet<(&'a str, usize, Loss)> {
    let mut lost = BTreeSet::new();
    // Every current assertion, minus the ones an earlier assertion accounts for.
    let mut spare = BTreeMap::<&str, usize>::new();
    for check in after
        .iter()
        .flat_map(|(_, cases)| cases)
        .flat_map(|c| &c.checks)
    {
        *spare.entry(&check.id).or_default() += 1;
    }
    let mut used = BTreeSet::new();
    let current: Vec<_> = after
        .iter()
        .flat_map(|(file, cases)| cases.iter().map(move |case| (*file, case)))
        .collect();
    let same = |a: &Case, b: &Case| {
        a.checks.len() == b.checks.len()
            && a.checks.iter().zip(&b.checks).all(|(x, y)| x.id == y.id)
    };
    for (file, cases) in before {
        for case in cases {
            let mut find = |accept: &dyn Fn(&str, &Case) -> bool| {
                let at = (0..current.len())
                    .find(|i| !used.contains(i) && accept(current[*i].0, current[*i].1))?;
                used.insert(at);
                Some(current[at])
            };
            let outside = case.id.is_empty();
            let next = find(&|name, other| name == *file && other.id == case.id)
                .or_else(|| find(&|_, other| !outside && other.id == case.id))
                .or_else(|| {
                    find(&|_, other| !outside && !case.checks.is_empty() && same(case, other))
                });
            match next {
                Some((name, other)) => {
                    if other.skipped && !case.skipped {
                        lost.insert((name, other.line, Loss::Skipped));
                    }
                }
                None if !outside => {
                    lost.insert((*file, case.line, Loss::Case));
                }
                None => {}
            }
            for check in &case.checks {
                if let Some(count) = spare.get_mut(check.id.as_str()).filter(|n| **n > 0) {
                    *count -= 1;
                } else if next.is_some() || outside {
                    let under_repair = own.iter().any(|(name, line)| {
                        name == file && (check.line..=check.end).contains(line)
                    });
                    if !under_repair {
                        lost.insert((*file, check.line, Loss::Check));
                    }
                }
            }
        }
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;

    fn losses(file: &str, before: &str, after: &str) -> Vec<(usize, Loss)> {
        let mut reader = Reader::default();
        let old = [(file, reader.cases(file, before).unwrap())];
        let new = [(file, reader.cases(file, after).unwrap())];
        weakened(&old, &new, &BTreeSet::new())
            .into_iter()
            .map(|(_, line, loss)| (line, loss))
            .collect()
    }

    const WEB: &str = "import { equal } from 'node:assert/strict';\ndescribe('cart', () => {\n  test('adds', () => {\n    expect(add(1, 2)).toBe(3);\n    equal(add(0, 0), 0);\n  });\n  it('removes', async () => {\n    await expect(remove()).resolves.toBe(1);\n  });\n});\n";

    #[test]
    fn additions_formatting_and_new_titles_keep_a_suite() {
        for after in [
            WEB.to_owned(),
            WEB.replace("add(1, 2)", "add(\n      1,\n      2\n    )"),
            WEB.replace("'adds'", "'adds two numbers'"),
            WEB.replace("equal(", "expect(ready).toBe(true);\n    equal("),
            WEB.replace("test('adds'", "// note\n  test('adds'"),
            format!("{WEB}test('new', () => {{ expect(1).toBe(1); }});\n"),
        ] {
            assert_eq!(losses("a.test.ts", WEB, &after), [], "{after}");
        }
    }

    #[test]
    fn a_lost_case_skip_or_assertion_is_named_by_line() {
        for (after, expected) in [
            (
                WEB.replace("  it('removes', async () => {\n    await expect(remove()).resolves.toBe(1);\n  });\n", ""),
                vec![(7, Loss::Case)],
            ),
            (WEB.replace("it('removes'", "it.skip('removes'"), vec![(7, Loss::Skipped)]),
            (WEB.replace("it('removes'", "xit('removes'"), vec![(7, Loss::Skipped)]),
            (
                WEB.replace("it('removes',", "it('removes', { skip: true },"),
                vec![(7, Loss::Skipped)],
            ),
            (
                WEB.replace("async () => {\n", "async (t) => {\n    t.skip();\n"),
                vec![(7, Loss::Skipped)],
            ),
            (
                WEB.replace("describe('cart'", "describe.skip('cart'"),
                vec![(2, Loss::Skipped), (3, Loss::Skipped), (7, Loss::Skipped)],
            ),
            (WEB.replace(".toBe(3)", ".toBe(4)"), vec![(4, Loss::Check)]),
            (WEB.replace("    equal(add(0, 0), 0);\n", ""), vec![(5, Loss::Check)]),
            (
                WEB.replace(".resolves.toBe(1)", ".resolves.toBeDefined()"),
                vec![(8, Loss::Check)],
            ),
        ] {
            assert_eq!(losses("a.test.ts", WEB, &after), expected, "{after}");
        }
        // Not a case, whatever its name says.
        let regex = "const ok = /x/.test('a');\n";
        assert_eq!(losses("a.test.ts", regex, "const ok = 1;\n"), []);
    }

    #[test]
    fn table_tests_nested_tests_and_playwright_skips_are_cases() {
        let table = "test.each([1, 2])('n %d', (n) => { expect(n).toBeGreaterThan(0); });\n";
        assert_eq!(
            losses(
                "a.test.ts",
                table,
                &table.replace("each([1, 2])", "skip.each([1, 2])")
            ),
            [(1, Loss::Skipped)]
        );
        assert_eq!(losses("a.test.ts", table, ""), [(1, Loss::Case)]);
        let nested = "test('outer', async (t) => {\n  await t.test('inner', () => { t.assert.ok(1); });\n});\n";
        assert_eq!(
            losses("a.test.mjs", nested, "test('outer', async (t) => {});\n"),
            [(2, Loss::Case)]
        );
        let page =
            "test('opens', async ({ page }) => {\n  await expect(page).toHaveTitle('x');\n});\n";
        assert_eq!(
            losses(
                "a.spec.ts",
                page,
                &page.replace("{\n  await", "{\n  test.skip(slow);\n  await")
            ),
            [(1, Loss::Skipped)]
        );
    }

    #[test]
    fn python_cases_decorators_and_assertions() {
        let source = "import pytest\n\nclass TestCart:\n    def test_add(self):\n        assert add(1, 2) == 3\n\n    def test_bad(self):\n        with pytest.raises(ValueError):\n            add(None)\n";
        let run = |after: &str| losses("test_cart.py", source, after);
        assert_eq!(run(source), []);
        assert_eq!(run(&source.replace("== 3", ">= 0")), [(5, Loss::Check)]);
        assert_eq!(
            run(&source.replace(
                "    def test_add",
                "    @pytest.mark.skip(reason='x')\n    def test_add"
            )),
            [(5, Loss::Skipped)]
        );
        assert_eq!(
            run(&source.replace(
                "        assert add",
                "        pytest.skip('x')\n        assert add"
            )),
            [(4, Loss::Skipped)]
        );
        assert_eq!(
            run(&source.replace("ValueError", "Exception")),
            [(8, Loss::Check)]
        );
        assert_eq!(run(&source.replace("test_bad", "check_bad")).len(), 1);
        let all = run(&source.replace(
            "import pytest\n",
            "import pytest\npytestmark = pytest.mark.skip\n",
        ));
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn rust_cases_attributes_and_assertion_macros() {
        let source = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(add(1, 2), 3);\n    }\n    #[tokio::test]\n    async fn loads() {\n        assert!(load().await.is_ok(), \"load\");\n    }\n}\n";
        let run = |after: &str| losses("src/lib.rs", source, after);
        assert_eq!(run(source), []);
        assert_eq!(run(&source.replace("2), 3", "2), 4")), [(5, Loss::Check)]);
        assert_eq!(
            run(&source.replace("    #[test]\n", "    #[test]\n    #[ignore]\n")),
            [(5, Loss::Skipped)]
        );
        assert_eq!(
            run(&source.replace("cfg(test)", "cfg(all(test, feature = \"slow\"))")).len(),
            3
        );
        assert_eq!(run(&source.replace("    #[test]\n", "")), [(4, Loss::Case)]);
    }

    #[test]
    fn a_case_may_move_and_the_finding_under_repair_may_change() {
        let mut reader = Reader::default();
        let mut read = |file, text| (file, reader.cases(file, text).unwrap());
        let one = "test('a', () => { expect(1).toBe(1); });\n";
        let before = [read("a.test.ts", one), read("b.test.ts", "")];
        let after = [read("a.test.ts", ""), read("b.test.ts", one)];
        assert_eq!(weakened(&before, &after, &BTreeSet::new()), BTreeSet::new());
        let after = [read("a.test.ts", &one.replace("toBe(1)", "toBe(2)"))];
        let lost = weakened(&before, &after, &BTreeSet::new());
        assert_eq!(lost, BTreeSet::from([("a.test.ts", 1, Loss::Check)]));
        let own = BTreeSet::from([("a.test.ts", 1)]);
        assert_eq!(weakened(&before, &after, &own), BTreeSet::new());
        assert!(reader.cases("a.test.ts", "test('a', () =>").is_none());
        assert!(reader.cases("a.go", "package a").is_none());
        assert!(reader.cases("tests/a.swift", "let a = 1\n").is_none());
    }
}
