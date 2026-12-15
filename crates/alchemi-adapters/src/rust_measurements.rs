//! Look for paired measurements in a single test block. A missing second
//! reading can make the apparent reduction as large as the entire baseline.
use alchemi_core::{
    audit::{Issue, Priority},
    fingerprint,
};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

#[derive(Clone, Copy)]
struct Reading<'a> {
    expression: &'a str,
    closure: Option<usize>,
    fallback: Option<usize>,
    offset: usize,
}

#[derive(Clone, Copy)]
enum Binding<'a> {
    Reader(Reading<'a>),
    Sample(Reading<'a>),
    Decrease(Reading<'a>),
}

fn method(call: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let field = call.child_by_field_name("function")?;
    let name = field.child_by_field_name("field")?;
    (field.kind() == "field_expression").then_some((field.child_by_field_name("value")?, name))
}

// Keep the full input expression for equality only. Matching the method name
// alone would pair measurements of unrelated quantities on the same object.
fn reading<'a>(node: Node, src: &'a str) -> Option<Reading<'a>> {
    let (value, fallback) = if node.kind() == "try_expression" {
        (node.named_child(0)?, None)
    } else {
        let (value, name) = method(node)?;
        let args = node.child_by_field_name("arguments")?;
        let mut cursor = args.walk();
        let mut items = args.named_children(&mut cursor).filter(|n| !n.is_extra());
        let line = name.start_position().row + 1;
        let fallback = match (&src[name.byte_range()], items.next(), items.next()) {
            ("unwrap_or", Some(n), None)
                if matches!(n.kind(), "float_literal" | "integer_literal")
                    && matches!(
                        &src[n.byte_range()],
                        "0" | "0.0" | "0." | "0.0_f64" | "0.0_f32"
                    ) =>
            {
                Some(line)
            }
            ("unwrap_or_default", None, None) => Some(line),
            ("unwrap" | "expect", _, _) => None,
            _ => return None,
        };
        (value, fallback)
    };
    (value.kind() == "call_expression" && value.byte_range().len() <= 1024).then_some(Reading {
        expression: &src[value.byte_range()],
        fallback,
        offset: node.start_byte(),
        closure: None,
    })
}

type Locals<'a> = BTreeMap<&'a str, Binding<'a>>;

fn sample<'a>(value: Node, src: &'a str, locals: &Locals<'a>) -> Option<Reading<'a>> {
    if value.kind() == "identifier" {
        let Binding::Sample(reading) = locals.get(&src[value.byte_range()])? else {
            return None;
        };
        return Some(*reading);
    }
    if let Some(callee) = value.child_by_field_name("function")
        && callee.kind() == "identifier"
        && let Some(Binding::Reader(reader)) = locals.get(&src[callee.byte_range()])
    {
        return Some(Reading {
            offset: value.start_byte(),
            ..*reader
        });
    }
    reading(value, src)
}

fn decrease<'a>(left: Node, right: Node, src: &'a str, locals: &Locals<'a>) -> Option<Reading<'a>> {
    let a = sample(left, src, locals)?;
    let b = sample(right, src, locals)?;
    // A gain (later minus earlier), or the same reading twice, is a different check.
    (a.offset < b.offset
        && a.expression == b.expression
        && a.closure == b.closure
        && b.fallback.is_some())
    .then_some(b)
}

// Only follow the outer arithmetic path. Never join separate control-flow scopes.
fn binding<'a>(mut value: Node, src: &'a str, locals: &Locals<'a>) -> Option<Binding<'a>> {
    if value.kind() == "identifier" {
        return locals.get(&src[value.byte_range()]).copied();
    }
    if value.kind() == "closure_expression" {
        let mut body = value.child_by_field_name("body")?;
        if body.kind() == "block" && body.named_child_count() == 1 {
            body = body.named_child(0)?;
        }
        let mut reader = reading(body, src)?;
        reader.closure = Some(value.start_byte());
        return Some(Binding::Reader(reader));
    }
    if let Some(reading) = sample(value, src, locals) {
        return Some(Binding::Sample(reading));
    }
    loop {
        value = match value.kind() {
            "parenthesized_expression" => value.named_child(0)?,
            "binary_expression" => {
                let left = value.child_by_field_name("left")?;
                match value.child_by_field_name("operator")?.kind() {
                    "-" => {
                        return decrease(left, value.child_by_field_name("right")?, src, locals)
                            .map(Binding::Decrease);
                    }
                    "/" | "*" => left,
                    _ => return None,
                }
            }
            _ => return None,
        };
    }
}

fn bound<'a>(mut node: Node, src: &'a str, locals: &Locals<'a>) -> Option<Reading<'a>> {
    if node.kind() == "expression_statement" {
        node = node.named_child(0)?;
    }
    let checked = match node.kind() {
        "if_expression" => {
            let test = node.child_by_field_name("condition")?;
            if !matches!(test.child_by_field_name("operator")?.kind(), "<" | "<=") {
                return None;
            }
            let mut failure = node.child_by_field_name("consequence")?.named_child(0)?;
            for wrapper in ["expression_statement", "return_expression"] {
                if failure.kind() == wrapper {
                    failure = failure.named_child(0)?;
                }
            }
            if &src[failure.child_by_field_name("function")?.byte_range()] != "Err" {
                return None;
            }
            test.child_by_field_name("left")?
        }
        "macro_invocation" if &src[node.child_by_field_name("macro")?.byte_range()] == "assert" => {
            // assert! has tokens rather than an expression tree. Require a simple
            // comparison as its first argument. Never interpret a format string.
            let args = node.named_child(1)?;
            let first = args.child(1)?;
            let pair = args.child(2)?.kind() == "-";
            let op = if pair { 4 } else { 2 };
            if first.kind() != "identifier"
                || !matches!(args.child(op)?.kind(), ">" | ">=")
                || !matches!(
                    args.child(op + 1)?.kind(),
                    "integer_literal" | "float_literal" | "identifier"
                )
                || !matches!(args.child(op + 2)?.kind(), "," | ")" | "]" | "}")
            {
                return None;
            }
            if pair {
                return decrease(first, args.child(3)?, src, locals);
            }
            first
        }
        _ => return None,
    };
    match binding(checked, src, locals)? {
        Binding::Decrease(read) => Some(read),
        _ => None,
    }
}

pub(super) fn check(function: Node, file: &str, src: &str, issues: &mut Vec<Issue>) {
    let Some(body) = crate::rust_returns::test_body(function, src) else {
        return;
    };
    let Some(name) = function.child_by_field_name("name") else {
        return;
    };
    // Bind to the test and enclosing modules, independent of line shifts.
    let mut path = vec![&src[name.byte_range()]];
    let mut parent = function.parent();
    while let Some(node) = parent {
        if node.kind() == "mod_item"
            && let Some(id) = node.child_by_field_name("name")
        {
            path.push(&src[id.byte_range()]);
        }
        parent = node.parent();
    }
    let test_id = fingerprint(path);
    let mut locals = Locals::new();
    let mut seen = BTreeSet::new();
    for statement in body
        .named_children(&mut body.walk())
        .filter(|n| !n.is_extra())
    {
        let declaration = statement.kind() == "let_declaration";
        let value = statement
            .child_by_field_name("value")
            .filter(|_| declaration)
            .unwrap_or(statement);
        if let Some(read) = bound(statement, src, &locals)
            && let Some(line) = read.fallback
            && seen.insert(line)
        {
            let site = fingerprint(["testing.zero-fallback", &test_id, read.expression]);
            issues.push(Issue {
                dependency: None,
                end_line: None,
                priority: Priority::Review,
                rule: "testing.zero-fallback".into(),
                file: file.into(),
                line,
                title: "A missing reading can inflate a measured decrease".into(),
                evidence: format!(
                    "A Rust test checks a minimum decrease. The second reading has a zero or default fallback. Site {site}"
                ),
                action: "Require both readings to succeed. Force the second read to fail and check that the test rejects it.".into(),
            });
        }
        if declaration {
            let Some(pattern) = statement
                .child_by_field_name("pattern")
                .filter(|p| p.kind() == "identifier")
            else {
                locals.clear();
                continue;
            };
            let key = &src[pattern.byte_range()];
            if !statement
                .children(&mut statement.walk())
                .any(|n| n.kind() == "mutable_specifier")
                && let Some(found) = binding(value, src, &locals)
            {
                locals.insert(key, found);
            } else {
                locals.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::index::Indexer;

    fn lines(code: &str) -> Vec<usize> {
        Indexer::default()
            .review_rust("src/lib.rs", code)
            .unwrap()
            .1
            .into_iter()
            .map(|i| i.line)
            .collect()
    }

    #[test]
    fn follows_two_readings_and_a_scaled_lower_bound() {
        let src = r#"#[cfg(unix)]
        #[test]
        fn metric() -> Result<(),Error> {
            let read=|ctx:&mut Device| -> f64 {
                ctx.run().ok().and_then(decode).unwrap_or(0.0)
            };
            let before=read(&mut device);
            change()?;
            let units=(before-read(&mut device))/(PI * 3.0);
            if units < 10.0 { Err(failed()) } else { Ok(()) }
        }"#;
        assert_eq!(lines(src), [5]);
        for replacement in [
            "unwrap_or(1.0)",
            "unwrap()",
            "expect(\"missing\")",
            "ok_or(missing())?",
        ] {
            assert!(lines(&src.replace("unwrap_or(0.0)", replacement)).is_empty());
        }
        assert!(
            lines(&src.replace("before-read(&mut device)", "read(&mut device)-before")).is_empty()
        );
        assert!(lines(&src.replace("units <", "units >")).is_empty());
    }

    #[test]
    fn paired_calls_only_in_the_same_test_and_scope() {
        let src = r#"#[test] fn sample() {
            let a = meter.read().unwrap_or_default();
            step();
            let b = meter.read().unwrap_or_default();
            assert!(a - b >= 2, "message");
        }"#;
        assert_eq!(lines(src), [4]);
        assert_eq!(lines(&src.replacen(".unwrap_or_default()", "?", 1)), [4]);
        assert_eq!(
            lines(&src.replacen(".unwrap_or_default()", ".expect(\"missing\")", 1)),
            [4]
        );
        assert!(lines(&src.replace("b = meter.read()", "b = meter.read(42)")).is_empty());
        for (old, new) in [
            ("#[test]", ""),
            ("#[test]", "#[test] #[ignore]"),
            ("let b = meter", "let b = other"),
            ("let b", "let mut b"),
            ("assert!", "let b = checked()?; assert!"),
            ("a - b", "a - a"),
            ("a - b", "b - a"),
            ("a - b", "a - b * 3"),
            (">=", "<="),
            ("assert!", "trace!"),
            (">= 2", "> 1 || true"),
        ] {
            assert!(lines(&src.replace(old, new)).is_empty(), "{new}");
        }
    }

    #[test]
    fn gains_and_range_checks_are_separate() {
        let src = r#"#[test] fn sample() {
            let read = || probe().unwrap_or(0);
            let before = read();
            change();
            let gain = read() - before;
            if !(9..12).contains(&gain) { return Err(error()); }
            Ok(())
        }"#;
        assert!(lines(src).is_empty());
        let reduction = src.replace("read() - before", "before - read()");
        assert!(lines(&reduction).is_empty());
        assert_eq!(
            lines(&reduction.replace("!(9..12).contains(&gain)", "gain < 9")),
            [2]
        );
    }

    #[test]
    fn distinct_closures_and_comments_are_not_paired() {
        let src = r#"#[test] fn sample(){
            let read=|| device().unwrap_or(0);
            let start=read();
            let read=|| device().unwrap_or(0);
            let stop=read();
            // assert!(start - stop > 1);
            let _s="assert!(start - stop > 1);";
            assert!(start - stop > 1);
        }"#;
        assert!(lines(src).is_empty());
    }
}
