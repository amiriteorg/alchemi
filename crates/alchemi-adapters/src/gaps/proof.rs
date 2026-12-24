//! What a tree has to show before a change to its source counts.
use super::Kind;
use std::ops::Range;
use tree_sitter::Node;

const FIELDS: [&str; 2] = ["field_definition", "public_field_definition"];

impl Kind {
    /// Does the tree have at this place what the change was made for?
    pub(super) fn fits(self, at: Range<usize>, root: Node) -> bool {
        let Some(node) = root.descendant_for_byte_range(at.start, at.end) else {
            return false;
        };
        let kind = node.kind();
        let whole = node.byte_range() == at;
        let above = |kinds: &[&str]| within(node, kinds);
        // The nearest parts of this node on both sides of the change.
        let next = after(node, at.end);
        let next_is = |kinds: &[&str]| next.is_some_and(|n| kinds.contains(&n.kind()));
        let has = |n: Node, field| n.child_by_field_name(field).is_some();
        match self {
            // These words are a name in all valid code that has them so.
            Kind::Name | Kind::TypeExport => true,
            Kind::Import => whole && in_type(node),
            Kind::Label => {
                whole
                    && match kind {
                        // The value of a field would go on with this word.
                        "property_identifier" => !node
                            .parent()
                            .and_then(|member| beside(member, true))
                            .is_some_and(|n| has(n, "value")),
                        "type_identifier" => true,
                        "identifier" => {
                            above(&["namespace_export", "jsx_namespace_name"])
                                || node.parent().is_some_and(|n| renamed(n, node))
                        }
                        _ => false,
                    }
            }
            Kind::Element => {
                let tuple = |n: Node| within(n, &["tuple_type"]);
                whole
                    && above(&["required_parameter", "optional_parameter"])
                    && node.parent().is_some_and(tuple)
            }
            Kind::Pattern => {
                let of_type = |n: Node| within(n, &["function_type", "constructor_type"]);
                matches!(kind, "required_parameter" | "optional_parameter")
                    && node.start_byte() == at.start
                    && node.parent().is_some_and(of_type)
            }
            Kind::Escape => {
                let text = if kind == "string_fragment" {
                    node.parent()
                } else {
                    Some(node)
                };
                let template = text.filter(|n| n.kind() == "template_string");
                kind == "comment"
                    || template.is_some_and(|template| {
                        template.parent().is_some_and(|call| {
                            call.kind() == "call_expression"
                                && call.child_by_field_name("arguments") == Some(template)
                        })
                    })
            }
            Kind::TypeEscape => kind == "string_fragment" && above(&["template_literal_type"]),
            Kind::Ampersand | Kind::Nul => matches!(
                kind,
                "jsx_text" | "string_fragment" | "string" | "comment" | "regex_pattern"
            ),
            Kind::TagTypes => kind == "call_expression" && next_is(&["template_string"]),
            Kind::Variance => {
                kind == "type_parameters"
                    && next_is(&["type_parameter"])
                    && above(&[
                        "interface_declaration",
                        "class_declaration",
                        "abstract_class_declaration",
                        "class",
                        "type_alias_declaration",
                    ])
            }
            Kind::KeyOf => kind == "index_type_query" && next_is(&["array_type", "tuple_type"]),
            Kind::Global => {
                kind == "statement_block"
                    && next_is(&["statement_block"])
                    && above(&["module", "internal_module"])
            }
            Kind::Accessor => {
                let named = |field| next.is_some() && node.child_by_field_name(field) == next;
                kind == "class_body" && next_is(&FIELDS)
                    || FIELDS.contains(&kind) && (named("name") || named("property"))
            }
            Kind::Attributes => kind == "import_attribute" && node.start_byte() == at.start,
            Kind::Separator => {
                let before = beside(node, true).filter(Node::is_named);
                let after = beside(node, false).filter(|n| n.start_byte() == at.end);
                kind == ";"
                    && before.is_some_and(|before| match node.parent().map(|n| n.kind()) {
                        // Without its type, a name and these parameters are one method.
                        Some("interface_body" | "object_type") => {
                            after.is_some_and(|n| n.kind() == "call_signature")
                                && (before.kind() != "property_signature" || has(before, "type"))
                        }
                        Some("class_body") => after.is_some(),
                        _ => false,
                    })
            }
        }
    }
}

fn within(node: Node, kinds: &[&str]) -> bool {
    node.parent().is_some_and(|n| kinds.contains(&n.kind()))
}

/// Is this the name that another module knows, and not one of this file?
fn renamed(specifier: Node, name: Node) -> bool {
    let is = |field| specifier.child_by_field_name(field) == Some(name);
    let list = specifier.parent().and_then(|list| list.parent());
    match specifier.kind() {
        "import_specifier" => is("name"),
        "export_specifier" => {
            is("alias") || list.is_some_and(|n| n.child_by_field_name("source").is_some())
        }
        _ => false,
    }
}

/// The first part of a node from this position on that is no comment.
fn after(node: Node<'_>, at: usize) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    cursor.goto_first_child_for_byte(at)?;
    while cursor.node().start_byte() < at || cursor.node().is_extra() {
        if !cursor.goto_next_sibling() {
            return None;
        }
    }
    Some(cursor.node())
}

/// The next node on this level that is no comment.
fn beside(mut node: Node<'_>, back: bool) -> Option<Node<'_>> {
    loop {
        node = if back {
            node.prev_sibling()
        } else {
            node.next_sibling()
        }?;
        if !node.is_extra() {
            return Some(node);
        }
    }
}

/// Does a type begin with this name?
fn in_type(mut node: Node) -> bool {
    loop {
        match node.kind() {
            "type_identifier" | "nested_type_identifier" | "type_query" => return true,
            "identifier" | "nested_identifier" => {}
            // The types of typeof a.B<c>.
            "instantiation_expression" => {}
            // The grammar allows typeof a?.b, which is no type.
            "member_expression" if node.child(1).is_some_and(|n| n.kind() == ".") => {}
            _ => return false,
        }
        let Some(parent) = node.parent() else {
            return false;
        };
        node = parent;
    }
}
