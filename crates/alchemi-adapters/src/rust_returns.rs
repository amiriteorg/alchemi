//! Review the opening guard of a native Rust test and support opt-in probing.
//! Only the disposable copy changes. Never expand attributes or macros.
use alchemi_core::{
    audit::{Issue, Priority},
    fingerprint,
};
use anyhow::{Context, Result, ensure};
use tree_sitter::{Node, Parser};

fn expression(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() == "expression_statement" {
        node.named_children(&mut node.walk())
            .find(|n| !n.is_extra())
    } else {
        Some(node)
    }
}

fn test_body<'a>(function: Node<'a>, source: &str) -> Option<Node<'a>> {
    let mut sibling = function.prev_named_sibling();
    let mut test = false;
    while let Some(node) = sibling {
        match node.kind() {
            "line_comment" | "block_comment" => (),
            "attribute_item" => {
                let attr = node.named_child(0)?;
                match &source[attr.byte_range()] {
                    "test" => test = true,
                    s if s.starts_with("cfg(") => (),
                    _ => return None,
                }
            }
            _ => break,
        }
        sibling = node.prev_named_sibling();
    }
    if !test {
        return None;
    }
    function.child_by_field_name("body")
}

struct Guard<'a> {
    opening: Node<'a>,
    line: usize,
    exit: usize,
    after: usize,
}

fn site<'a>(body: Node<'a>, source: &str) -> Option<Guard<'a>> {
    let mut cursor = body.walk();
    let mut statements = body.named_children(&mut cursor).filter(|n| !n.is_extra());
    let first = statements.next()?;
    // Only probe branches that bypass at least one later statement.
    statements.next()?;
    let guard = expression(first)?;
    let branch = match guard.kind() {
        "let_declaration" => guard.child_by_field_name("alternative")?,
        "if_expression" if guard.child_by_field_name("alternative").is_none() => {
            guard.child_by_field_name("consequence")?
        }
        _ => return None,
    };
    let mut cursor = branch.walk();
    let mut items = branch.named_children(&mut cursor).filter(|n| !n.is_extra());
    let exit = expression(items.next()?)?;
    if exit.kind() != "return_expression" || items.next().is_some() {
        return None;
    }
    let text = source[exit.byte_range()]
        .split_whitespace()
        .collect::<String>();
    if !matches!(text.as_str(), "return" | "return()" | "returnOk(())") {
        return None;
    }
    Some(Guard {
        opening: guard,
        line: exit.start_position().row + 1,
        exit: exit.start_byte(),
        after: first.end_byte(),
    })
}

fn returns_error(exit: Node, source: &str) -> bool {
    exit.kind() == "return_expression"
        && exit
            .named_child(0)
            .filter(|call| call.kind() == "call_expression")
            .and_then(|call| call.child_by_field_name("function"))
            .is_some_and(|name| &source[name.byte_range()] == "Err")
}

// Follow ordinary control flow, never a nested item, closure, async
// block or macro argument. Look for explicit assertions or a conditional error return.
fn later_check(body: Node, source: &str, after: usize) -> bool {
    let mut cursor = body.walk();
    loop {
        let node = cursor.node();
        if node.start_byte() >= after {
            if node.kind() == "macro_invocation"
                && let Some(name) = node.child_by_field_name("macro")
                && matches!(
                    &source[name.byte_range()],
                    "assert" | "assert_eq" | "assert_ne"
                )
            {
                return true;
            }
            if node.kind() == "if_expression"
                && let Some(branch) = node.child_by_field_name("consequence")
                && branch
                    .named_children(&mut branch.walk())
                    .filter_map(expression)
                    .any(|exit| returns_error(exit, source))
            {
                return true;
            }
        }
        if node.end_byte() > after
            && matches!(
                node.kind(),
                "block"
                    | "expression_statement"
                    | "for_expression"
                    | "while_expression"
                    | "loop_expression"
                    | "if_expression"
                    | "else_clause"
                    | "match_expression"
                    | "match_block"
                    | "match_arm"
            )
            && cursor.goto_first_child()
        {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

pub(super) fn review(function: Node, file: &str, src: &str, issues: &mut Vec<Issue>) {
    let Some(body) = test_body(function, src) else {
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
    if let Some(guard) = site(body, src)
        && !guard
            .opening
            .child_by_field_name("condition")
            .is_some_and(|c| &src[c.byte_range()] == "false")
        && later_check(body, src, guard.after)
    {
        let id = fingerprint([
            "testing.early-success",
            &test_id,
            src[guard.opening.start_byte()..guard.exit].trim_end(),
        ]);
        issues.push(Issue {
            dependency: None,
            end_line: None,
            priority: Priority::Review,
            rule: "testing.early-success".into(),
            file: file.into(),
            line: guard.line,
            title: "A Rust test can return success before checking its result".into(),
            evidence: format!("The opening guard returns success before a later check. The branch taken at runtime is unknown. Site {id}"),
            action: "Make missing prerequisites visible. Exercise both paths and confirm a deliberately wrong result fails the test.".into(),
        });
    }
    crate::rust_measurements::check(body, &test_id, file, src, issues);
}

pub fn instrument(source: &str) -> Result<(String, Vec<usize>)> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    let tree = crate::parse(&mut parser, source.as_bytes(), crate::TIME)
        .context("Rust parse cancelled")?;
    ensure!(
        !tree.root_node().has_error(),
        "unsupported Rust syntax for return probe"
    );
    let mut sites = vec![];
    crate::visit(tree.root_node(), |node| {
        if node.kind() == "function_item"
            && let Some(body) = test_body(node, source)
            && let Some(s) = site(body, source)
        {
            sites.push((s.line, s.exit, s.after))
        }
    });
    ensure!(
        (1..=128).contains(&sites.len()),
        "expected 1 to 128 Rust test guards"
    );
    let mut output = String::new();
    let mut lines = Vec::new();
    let mut offset = 0;
    for (index, (line, exit, after)) in sites.into_iter().enumerate() {
        ensure!(
            exit >= offset && lines.last() != Some(&line),
            "overlapping or ambiguous Rust test guards"
        );
        lines.push(line);
        for (pos, kind) in [(exit, "return"), (after, "body")] {
            output.push_str(&source[offset..pos]);
            output.push_str(&format!(
                r#" ::std::fs::create_dir("/tmp/alchemi-{kind}-{index}").expect("probe"); "#
            ));
            offset = pos;
        }
    }
    output.push_str(&source[offset..]);
    Ok((output, lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guard_review_preserves_measurements_dependencies_and_probe_selection() {
        let src = r#"mod helper;
#[test] fn PRIVATE_same() {
    if !ready() { return; }
    let before = read().expect("initial");
    apply();
    let after = read().unwrap_or(0);
    assert!(before - after > 1);
}
mod nested {
    #[test] fn PRIVATE_same() {
        if !ready() { return; }
        assert!(ok());
    }
}
#[test] fn literal() { if false { return; } assert!(ok()); }
#[test] fn no_check() { if !ready() { return; } work(); }
"#;
        let mut indexer = crate::index::Indexer::default();
        let plain = indexer.extract("lib.rs", src).unwrap();
        let (facts, issues) = indexer.review_rust("lib.rs", src).unwrap();
        assert_eq!(
            serde_json::to_value(facts).unwrap(),
            serde_json::to_value(plain).unwrap()
        );
        assert_eq!(
            issues
                .iter()
                .map(|i| (i.rule.as_str(), i.line))
                .collect::<Vec<_>>(),
            [
                ("testing.early-success", 3),
                ("testing.zero-fallback", 6),
                ("testing.early-success", 11)
            ]
        );
        assert_ne!(issues[0].evidence, issues[2].evidence);
        assert!(issues.iter().all(|i| !i.evidence.contains("PRIVATE_")));
        assert_eq!(instrument(src).unwrap().1, [3, 11, 15, 16]);
    }

    #[test]
    fn only_direct_return_guards_in_tests_are_marked() {
        let src = r#"
        #[test] fn a() -> Result<(), ()> {
            let Some(_) = Some(42) else { return Ok(()) };
            Ok(())
        }
        #[test] fn b() { /* comment */ if true { return; } panic!() }
        fn helper() { if true { return; } panic!() }
        #[test] fn c() { let _f=||{if true {return;} panic!()}; }
        #[test] #[should_panic] fn d(){ if true {return;} panic!() }
        #[test] fn e(){ if true {return;} else {panic!()} panic!() }
        #[test] fn f(){ if true {return;} }
        #[test] fn g(){ if true {return Err(());} panic!() }
        #[test] fn h(){ if true {assert!(true);return;} panic!() }
        "#;
        let (modified, lines) = instrument(src).unwrap();
        assert_eq!(lines, [3, 6]);
        assert_eq!(modified.matches("::std::fs::create_dir").count(), 4);
        assert!(instrument("fn broken(").is_err());
        assert!(instrument("#[test] fn body(){assert!(true);}").is_err());
        assert!(instrument(&"#[test] fn a(){if true{return;} panic!()}\n".repeat(129)).is_err());
    }
}
