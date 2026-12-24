//! tree-sitter-swift 0.7 can treat contextual identifiers as keywords.
//! Recover only specific error shapes and verify the binding on a clean tree.
use super::visit;
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::{Node, Parser, Tree};

const INVALID: &str = "syntax error or unsupported syntax";

fn parent<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    node.parent().filter(|n| n.kind() == kind)
}

fn candidate(node: Node, source: &str) -> Option<()> {
    let rest = source.get(node.end_byte()..)?;
    match node.kind() {
        "any" => {
            let outer = parent(node, "existential_type")?.parent()?;
            rest.trim_start().strip_prefix("as?")?;
            match outer.kind() {
                "ERROR" => Some(()),
                "navigation_expression" if outer.has_error() => Some(()),
                _ => None,
            }
        }
        "yield" => {
            rest.trim_start().strip_prefix('=')?;
            parent(node, "control_transfer_statement")?
                .has_error()
                .then_some(())
        }
        "weak" => {
            rest.strip_prefix('.')?;
            parent(node, "ownership_modifier")?
                .parent()?
                .is_error()
                .then_some(())
        }
        _ => None,
    }
}

// Use syntax identities, not names shared by different functions or types.
fn declaration(node: Node, name: &str) -> Option<usize> {
    let owner = match name {
        "any" => {
            let param = parent(node, "parameter")?;
            if param.child_by_field_name("name")? != node {
                return None;
            }
            parent(param, "function_declaration")?
        }
        "weak" | "yield" | "each" => {
            let pattern = parent(node, "pattern")?;
            if pattern.child_by_field_name("bound_identifier")? != node {
                return None;
            }
            let property = parent(pattern, "property_declaration")?;
            parent(
                property,
                if name == "yield" {
                    "class_body"
                } else {
                    "statements"
                },
            )?
        }
        _ => return None,
    };
    Some(owner.id())
}

fn use_scope(node: Node, name: &str) -> Option<usize> {
    let owner = match name {
        "any" => {
            let cast = parent(node, "as_expression")?;
            if cast.child_by_field_name("expr")? != node {
                return None;
            }
            let mut item = parent(cast, "tuple_expression")?;
            for _ in 0..32 {
                item = item.parent()?;
                match item.kind() {
                    "function_declaration" => return Some(item.id()),
                    "lambda_literal" | "init_declaration" | "class_declaration" => break,
                    _ => {}
                }
            }
            return None;
        }
        "yield" => {
            let lhs = parent(node, "directly_assignable_expression")?;
            let statements = parent(parent(lhs, "assignment")?, "statements")?;
            let init = parent(parent(statements, "function_body")?, "init_declaration")?;
            parent(init, "class_body")?
        }
        "weak" => {
            let navigation = parent(node, "navigation_expression")?;
            if navigation.child_by_field_name("target")? != node {
                return None;
            }
            let lhs = parent(navigation, "directly_assignable_expression")?;
            parent(parent(lhs, "assignment")?, "statements")?
        }
        _ => return None,
    };
    Some(owner.id())
}

// A literal product can become a malformed parameter pack. Recover the
// complete product together or a later factor can start another pack.
fn product(node: Node, source: &str) -> Option<impl Iterator<Item = (usize, usize)>> {
    if node.kind() != "value_parameter_pack"
        || !node.has_error()
        || node.end_byte() - node.start_byte() > 128
    {
        return None;
    }
    let text = source.get(node.byte_range())?;
    let mut parts = text.split_ascii_whitespace();
    if parts.next()? != "each" || parts.next()? != "*" || parts.next()? != "each" {
        return None;
    }
    if let Some(op) = parts.next()
        && (op != "*" || parts.next()? != "each" || parts.next().is_some())
    {
        return None;
    }
    let start = node.start_byte();
    Some(
        text.match_indices("each")
            .map(move |(i, _)| (start + i, start + i + 4)),
    )
}

fn product_binding(node: Node, bindings: &BTreeSet<(usize, &str)>) -> Option<()> {
    let mut cursor = parent(node, "multiplicative_expression")?;
    for _ in 0..32 {
        cursor = cursor.parent()?;
        match cursor.kind() {
            "statements" => {
                if bindings.contains(&(cursor.id(), "each")) {
                    return Some(());
                }
                // Permit a local function capturing an earlier outer variable.
                let function = parent(parent(cursor, "function_body")?, "function_declaration")?;
                let outer = parent(function, "statements")?;
                return bindings.contains(&(outer.id(), "each")).then_some(());
            }
            "lambda_literal" | "class_declaration" | "property_declaration" => return None,
            _ => {}
        }
    }
    None
}

pub(super) fn recover(parser: &mut Parser, tree: Tree, source: &str) -> Result<Tree> {
    let mut sites = BTreeMap::new();
    let mut overflow = false;
    visit(tree.root_node(), |node| {
        let single = candidate(node, source).map(|()| (node.start_byte(), node.end_byte()));
        for (start, end) in single
            .into_iter()
            .chain(product(node, source).into_iter().flatten())
        {
            if sites.len() == 256 {
                overflow = true;
            } else {
                sites.insert(start, end);
            }
        }
    });
    ensure!(
        !overflow,
        "too many Swift contextual identifiers to recover"
    );
    ensure!(!sites.is_empty(), INVALID);
    let mut bytes = source.as_bytes().to_vec();
    for (&start, &end) in &sites {
        // Only change the case of one ASCII byte in the parser's private copy.
        // Index and inspection consumers always read the original source.
        let name = &source[start..end];
        ensure!(matches!(name, "any" | "yield" | "weak" | "each"), INVALID);
        bytes[start..end]
            .last_mut()
            .context(INVALID)?
            .make_ascii_uppercase();
    }
    let retry = crate::parse(parser, &bytes, crate::TIME).context(INVALID)?;
    ensure!(!retry.root_node().has_error(), INVALID);
    let mut bindings = BTreeSet::new();
    visit(retry.root_node(), |node| {
        if node.kind() != "simple_identifier" {
            return;
        }
        let name = &source[node.byte_range()];
        if let Some(owner) = declaration(node, name) {
            bindings.insert((owner, name));
        }
        if sites.get(&node.start_byte()) == Some(&node.end_byte())
            && (if name == "each" {
                product_binding(node, &bindings).is_some()
            } else {
                use_scope(node, name).is_some_and(|owner| bindings.contains(&(owner, name)))
            })
        {
            sites.remove(&node.start_byte());
        }
    });
    ensure!(sites.is_empty(), INVALID);
    Ok(retry)
}
