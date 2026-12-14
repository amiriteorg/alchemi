//! Static method syntax only. No inference for instance values or arbitrary expressions.
use super::identifier;
use alchemi_graph::SwiftMethod;
use std::collections::BTreeSet;
use tree_sitter::Node;

fn modifier(node: Node, source: &str, kind: &str, words: &[&str]) -> bool {
    node.named_children(&mut node.walk()).any(|child| {
        child.kind() == "modifiers"
            && child
                .named_children(&mut child.walk())
                .any(|m| m.kind() == kind && words.contains(&&source[m.byte_range()]))
    })
}

fn hidden(node: Node, source: &str) -> bool {
    modifier(
        node,
        source,
        "visibility_modifier",
        &["private", "fileprivate"],
    )
}

pub(super) fn module_site(node: Node, source: &str) -> bool {
    matches!(node.kind(), "class_declaration" | "function_declaration")
        && node
            .parent()
            .is_some_and(|parent| parent.kind() == "source_file")
        && node
            .child_by_field_name("declaration_kind")
            .is_none_or(|k| k.kind() != "extension")
        && !hidden(node, source)
}

pub(super) fn method(node: Node, source: &str) -> Option<SwiftMethod> {
    if node.kind() != "function_declaration"
        || !modifier(node, source, "property_modifier", &["static"])
    {
        return None;
    }
    let body = node.parent()?;
    let owner = body.parent()?;
    if owner.kind() != "class_declaration" || owner.parent()?.kind() != "source_file" {
        return None;
    }
    let mut name = owner.child_by_field_name("name")?;
    if name.kind() == "user_type" {
        // Only a simple extension of a locally declared type.
        if name.named_child_count() != 1 {
            return None;
        }
        name = name.named_child(0)?;
    }
    Some(SwiftMethod {
        owner: identifier(name, source)?,
        visible: !hidden(owner, source) && !hidden(node, source),
    })
}

// Conservatively withhold a receiver throughout this file when the same
// spelling can refer to a value, a generic parameter or an alias.
pub(super) fn shadows<'a>(root: Node, source: &'a str) -> BTreeSet<&'a str> {
    let mut names = BTreeSet::new();
    crate::visit(root, |node| {
        if matches!(node.kind(), "simple_identifier" | "type_identifier")
            && node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "pattern"
                        | "parameter"
                        | "lambda_parameter"
                        | "type_parameter"
                        | "typealias_declaration"
                        | "if_statement"
                        | "guard_statement"
                        | "while_statement"
                        | "capture_list_item"
                        | "for_statement"
                )
            })
        {
            names.insert(source[node.byte_range()].trim_matches('`'));
        }
    });
    names
}

pub(super) fn receiver(callee: Node, source: &str, shadows: &BTreeSet<&str>) -> Option<String> {
    if callee.kind() != "navigation_expression" || callee.child_count() != 2 {
        return None;
    }
    let base = callee.child_by_field_name("target")?;
    let suffix = callee.child_by_field_name("suffix")?;
    let name = identifier(base, source)?;
    (base.kind() == "simple_identifier"
        && name.starts_with(char::is_uppercase)
        && !shadows.contains(name.as_str())
        && source[suffix.byte_range()].starts_with('.'))
    .then_some(name)
}
