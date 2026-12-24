//! Test shortcuts which accept equal text before parsing either snapshot.
use super::{Node, context, fingerprint};
use alchemi_core::audit::{Issue, Priority};

const RULE: &str = "testing.unchecked-snapshot";

fn first(node: Node) -> Option<Node> {
    node.named_children(&mut node.walk())
        .find(|n| !n.is_extra())
}

fn unwrap(mut node: Node) -> Option<Node> {
    while matches!(
        node.kind(),
        "parenthesized_expression" | "as_expression" | "non_null_expression"
    ) {
        node = first(node)?;
    }
    Some(node)
}

fn next(mut node: Node) -> Option<Node> {
    loop {
        node = node.next_named_sibling()?;
        if !node.is_extra() {
            return Some(node);
        }
    }
}

fn success(node: Node, src: &str) -> bool {
    matches!(
        &src[node.byte_range()],
        "true"
            | "'old'"
            | "\"old\""
            | "'unchanged'"
            | "\"unchanged\""
            | "'same'"
            | "\"same\""
            | "'valid'"
            | "\"valid\""
    )
}

// An assignment is only a shortcut if the other branch is explicit.
// Without an else, parsing below the if still runs after an assignment.
fn accepts(mut node: Node, src: &str, has_else: bool) -> Option<()> {
    if node.kind() == "statement_block" {
        node = first(node)?;
        if next(node).is_some() {
            return None;
        }
    }
    let value = match node.kind() {
        "return_statement" => first(node)?,
        "expression_statement" if has_else => {
            let assign = first(node)?;
            if assign.kind() != "assignment_expression"
                || assign.child_by_field_name("left")?.kind() != "identifier"
            {
                return None;
            }
            assign.child_by_field_name("right")?
        }
        _ => return None,
    };
    success(unwrap(value)?, src).then_some(())
}

fn parse_arg<'a>(node: Node, src: &'a str) -> Option<&'a str> {
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = node.child_by_field_name("function")?;
    if &src[callee.byte_range()] != "JSON.parse" {
        return None;
    }
    let arg = unwrap(first(node.child_by_field_name("arguments")?)?)?;
    (arg.kind() == "identifier").then(|| &src[arg.byte_range()])
}

// One bit per compared input. Follow direct initializers and call
// arguments, never callbacks, catch bodies or short-circuited operands.
fn reads(node: Node, src: &str, names: [&str; 2], depth: u8) -> u8 {
    if depth == 0 {
        return 0;
    }
    if let Some(name) = parse_arg(node, src) {
        return if name == names[0] {
            1
        } else if name == names[1] {
            2
        } else {
            0
        };
    }
    match node.kind() {
        "variable_declarator" => node.child_by_field_name("value"),
        "call_expression" if node.child_by_field_name("optional_chain").is_none() => {
            node.child_by_field_name("arguments")
        }
        "binary_expression"
            if node
                .child_by_field_name("operator")
                .is_some_and(|op| matches!(op.kind(), "===" | "==")) =>
        {
            return ["left", "right"]
                .into_iter()
                .filter_map(|side| node.child_by_field_name(side))
                .fold(0, |mask, n| mask | reads(n, src, names, depth - 1));
        }
        "lexical_declaration"
        | "variable_declaration"
        | "return_statement"
        | "expression_statement"
        | "arguments"
        | "parenthesized_expression"
        | "as_expression"
        | "await_expression" => {
            return node
                .named_children(&mut node.walk())
                .take(12)
                .fold(0, |mask, n| mask | reads(n, src, names, depth - 1));
        }
        _ => None,
    }
    .map_or(0, |n| reads(n, src, names, depth - 1))
}

fn parses_pair(mut node: Node, src: &str, names: [&str; 2]) -> Option<()> {
    if node.kind() == "statement_block" {
        node = first(node)?;
    }
    if node.kind() == "try_statement" {
        node = first(node.child_by_field_name("body")?)?;
    }
    let mut mask = reads(node, src, names, 6);
    if mask == 0 {
        return None;
    }
    if mask != 3
        && matches!(
            node.kind(),
            "lexical_declaration" | "variable_declaration" | "expression_statement"
        )
    {
        mask |= reads(next(node)?, src, names, 6);
    }
    (mask == 3).then_some(())
}

// A direct pair of parses or a rejecting guard immediately above the
// comparison is evidence that equality is deliberate. Do not follow
// validation across scopes or infer the behavior of arbitrary helpers.
fn rejects_invalid(node: Node, src: &str, names: [&str; 2]) -> Option<()> {
    if node.kind() != "if_statement" || node.child_by_field_name("alternative").is_some() {
        return None;
    }
    let mut reject = node.child_by_field_name("consequence")?;
    if reject.kind() == "statement_block" {
        reject = first(reject)?;
    }
    match reject.kind() {
        "throw_statement" => (),
        "return_statement" if !success(unwrap(first(reject)?)?, src) => (),
        _ => return None,
    }
    let guard = unwrap(node.child_by_field_name("condition")?)?;
    if guard.kind() != "binary_expression" || guard.child_by_field_name("operator")?.kind() != "||"
    {
        return None;
    }
    let test = |field: &str| {
        let negated = unwrap(guard.child_by_field_name(field)?)?;
        if negated.kind() != "unary_expression"
            || negated.child_by_field_name("operator")?.kind() != "!"
        {
            return None;
        }
        let call = unwrap(negated.child_by_field_name("argument")?)?;
        let function = call.child_by_field_name("function")?;
        let arg = first(call.child_by_field_name("arguments")?)?;
        if call.kind() != "call_expression"
            || function.kind() != "identifier"
            || arg.kind() != "identifier"
        {
            return None;
        }
        Some((&src[function.byte_range()], &src[arg.byte_range()]))
    };
    let (a, x) = test("left")?;
    let (b, y) = test("right")?;
    (a == b && (names == [x, y] || names == [y, x])).then_some(())
}

// A test may initialize its result flag between validation and comparison.
// Only skip a single binding with a literal value and no destructuring.
fn initializes_flag(node: Node, src: &str, names: [&str; 2]) -> Option<()> {
    if node.kind() != "lexical_declaration" {
        return None;
    }
    let binding = first(node)?;
    let id = binding.child_by_field_name("name")?;
    (binding.kind() == "variable_declarator"
        && next(binding).is_none()
        && id.kind() == "identifier"
        && !names.contains(&&src[id.byte_range()])
        && matches!(
            binding.child_by_field_name("value")?.kind(),
            "string" | "true" | "false"
        ))
    .then_some(())
}

fn already_checked(mut node: Node, src: &str, names: [&str; 2]) -> bool {
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "statement_block" | "program") {
            break;
        }
        if !matches!(
            parent.kind(),
            "return_statement"
                | "parenthesized_expression"
                | "variable_declarator"
                | "lexical_declaration"
        ) {
            return false;
        }
        node = parent;
    }
    let mut mask = 0;
    for previous in
        std::iter::successors(node.prev_named_sibling(), |n| n.prev_named_sibling()).take(8)
    {
        if previous.is_extra() || initializes_flag(previous, src, names).is_some() {
            continue;
        }
        if rejects_invalid(previous, src, names).is_some() {
            return true;
        }
        let parsed = reads(previous, src, names, 6);
        if parsed == 0 {
            break;
        }
        mask |= parsed;
        if mask == 3 {
            return true;
        }
    }
    false
}

fn shortcut<'a>(node: Node<'a>, src: &str) -> Option<(Node<'a>, Node<'a>)> {
    match node.kind() {
        "if_statement" => {
            let alternative = node.child_by_field_name("alternative");
            accepts(
                node.child_by_field_name("consequence")?,
                src,
                alternative.is_some(),
            )?;
            let other = match alternative {
                Some(clause) => first(clause)?,
                None => next(node)?,
            };
            Some((node.child_by_field_name("condition")?, other))
        }
        "ternary_expression" if success(unwrap(node.child_by_field_name("consequence")?)?, src) => {
            Some((
                node.child_by_field_name("condition")?,
                node.child_by_field_name("alternative")?,
            ))
        }
        "binary_expression" if node.child_by_field_name("operator")?.kind() == "||" => Some((
            node.child_by_field_name("left")?,
            node.child_by_field_name("right")?,
        )),
        _ => None,
    }
}

pub(super) fn check(root: Node, node: Node, file: &str, src: &str) -> Option<Issue> {
    let (condition, other) = shortcut(node, src)?;
    let equality = unwrap(condition)?;
    if equality.kind() != "binary_expression"
        || !matches!(
            equality.child_by_field_name("operator")?.kind(),
            "===" | "=="
        )
    {
        return None;
    }
    let name = |side: &str| {
        let id = unwrap(equality.child_by_field_name(side)?)?;
        (id.kind() == "identifier").then(|| &src[id.byte_range()])
    };
    let mut names = [name("left")?, name("right")?];
    if names[0] == names[1] {
        return None;
    }
    parses_pair(other, src, names)?;
    if already_checked(node, src, names) {
        return None;
    }
    names.sort_unstable();
    let owner = context(root, node, src).unwrap_or_default();
    let site = fingerprint([RULE, &owner, names[0], names[1]]);
    Some(Issue {
        dependency: None,
        end_line: None,
        priority: Priority::Review,
        rule: RULE.into(),
        file: file.into(),
        line: equality.start_position().row + 1,
        title: "Equal snapshots bypass JSON parsing".into(),
        evidence: format!("A test accepts equality before the other path parses both inputs. Site {site}"),
        action: "Validate both snapshots before comparing them. Check missing, empty and identically malformed inputs.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnalyzerAdapter, Config, WebSyntax};

    fn issues(file: &str, body: &str) -> Vec<Issue> {
        let src = format!("function compare(a,b) {{ {body} }}");
        let mut syntax = WebSyntax::default();
        let config = Config::default();
        assert!(syntax.analyze(file, &src, &config).unwrap().is_empty());
        syntax
            .review(file, &src, &config, None)
            .unwrap()
            .issues
            .into_iter()
            .filter(|i| i.rule == RULE)
            .collect()
    }

    #[test]
    fn checks_equal_snapshot_shortcuts_in_web_tests() {
        for file in [
            "e2e/reload.mjs",
            "src/order.test.tsx",
            "spec/x.cjs",
            "save.cy.ts",
        ] {
            for body in [
                r#"if(a===b) state="old";else {try {const x=JSON.parse(a); /* next */ const y=JSON.parse(b);} catch {fail();}}"#,
                "if (b == a) { return true; } const x=JSON.parse(a),y=JSON.parse(b);",
                "if (a===b) return 'same'; else return compareData(JSON.parse(b),JSON.parse(a));",
                "return a===b || equal(JSON.parse(a),JSON.parse(b));",
                "return a===b || JSON.parse(a)===JSON.parse(b);",
                "if(!ok(a)||!ok(b))return true; if(a===b)return true; JSON.parse(a);JSON.parse(b);",
                "if(!ok(a)||!ok(b))return false; b=read(); if(a===b)return true; JSON.parse(a);JSON.parse(b);",
                "if(!ok(a)||!ok(b))return false; let flag=update(); if(a===b)return true; JSON.parse(a);JSON.parse(b);",
                "return (b===a) ? true : equal(JSON.parse(a),JSON.parse(b));",
            ] {
                assert_eq!(issues(file, body).len(), 1, "{file}: {body}");
            }
        }
        let ts = "if ((a as string) === b!) return true; JSON.parse(a!); JSON.parse(b as string);";
        assert_eq!(issues("test-snapshot.mts", ts).len(), 1);
    }

    #[test]
    fn avoids_unrelated_parses_rejections_and_prevalidated_pairs() {
        let short = "if(a===b) return true; const x=JSON.parse(a); const y=JSON.parse(b);";
        assert!(issues("src/data.ts", short).is_empty());
        for body in [
            "if(a===b) return false; JSON.parse(a); JSON.parse(b);",
            "if(a===b) state='old'; JSON.parse(a); JSON.parse(b);",
            "if(a!==b) return true; JSON.parse(a); JSON.parse(b);",
            "if(a===a) return true; JSON.parse(a); JSON.parse(a);",
            "if(a===b) return true; JSON.parse(a); JSON.parse(c);",
            "if(a===b) return true; JSON.parse(a); decode(b);",
            "if(a===b) return true; JSON.parse(a); const later=()=>JSON.parse(b);",
            "if(a===b) return true; try { JSON.parse(a); } catch {JSON.parse(b);}",
            "if(a===b) return true; JSON.parse(a); if(b) JSON.parse(b);",
            "if(a===b) return true; JSON.parse(a); return b && JSON.parse(b);",
            "if(a===b) return true; /*JSON.parse(a); JSON.parse(b);*/",
            "if(a===b) return 'invalid'; JSON.parse(a); JSON.parse(b);",
            "JSON.parse(a); JSON.parse(b); if(a===b) return true; JSON.parse(a); JSON.parse(b);",
            "if(!valid(a)||!valid(b)) return false; if(a===b) return true; JSON.parse(a); JSON.parse(b);",
            "if(!ok(b)||!ok(a))return ['torn',false]; let state='torn'; if(a===b)state='old';else {JSON.parse(a); JSON.parse(b);}",
            "if(!complete(b)||!complete(a)) {throw Error();} return a===b||equal(JSON.parse(a),JSON.parse(b));",
        ] {
            assert!(issues("tests/check.js", body).is_empty(), "{body}");
        }
    }
}
