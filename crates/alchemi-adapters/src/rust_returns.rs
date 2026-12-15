//! Mark the two exits from a simple opening guard in a native Rust test.
//! Only the disposable copy changes. Never expand attributes or macros.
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

pub(super) fn test_body<'a>(function: Node<'a>, source: &str) -> Option<Node<'a>> {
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

fn site(function: Node<'_>, source: &str) -> Option<(usize, usize, usize)> {
    let body = test_body(function, source)?;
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
    Some((
        exit.start_position().row + 1,
        exit.start_byte(),
        first.end_byte(),
    ))
}

pub fn instrument(source: &str) -> Result<(String, Vec<usize>)> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    let tree = parser.parse(source, None).context("Rust parse cancelled")?;
    ensure!(
        !tree.root_node().has_error(),
        "unsupported Rust syntax for return probe"
    );
    let mut sites = vec![];
    crate::visit(tree.root_node(), |node| {
        if node.kind() == "function_item"
            && let Some(s) = site(node, source)
        {
            sites.push(s)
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
