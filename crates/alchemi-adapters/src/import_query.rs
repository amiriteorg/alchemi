//! tree-sitter-typescript 0.23 can parse load<typeof import("./a")>(x)
//! as two comparisons, including on an otherwise error-free tree.
use super::visit;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser, Tree};

// Require a complete import of one string literal, optionally qualified by
// plain property names. Never rewrite arbitrary typeof expressions or strings.
fn candidate(node: Node, source: &str) -> Option<(usize, usize)> {
    if node.kind() != "binary_expression" || node.child_by_field_name("operator")?.kind() != "<" {
        return None;
    }
    let right = node.child_by_field_name("right")?;
    if right.kind() != "unary_expression"
        || right.has_error()
        || right.child_by_field_name("operator")?.kind() != "typeof"
        || !source[right.end_byte()..]
            .trim_start()
            .strip_prefix('>')?
            .trim_start()
            .starts_with('(')
    {
        return None;
    }
    let mut call = right.child_by_field_name("argument")?;
    while call.kind() == "member_expression" {
        if call.child_by_field_name("optional_chain").is_some()
            || call.child_by_field_name("property")?.kind() != "property_identifier"
        {
            return None;
        }
        call = call.child_by_field_name("object")?;
    }
    let name = call.child_by_field_name("function")?;
    let args = call.child_by_field_name("arguments")?;
    (call.kind() == "call_expression"
        && name.kind() == "import"
        && args.kind() == "arguments"
        && args.child_count() == 3
        && args.child(1)?.kind() == "string"
        && &source[name.byte_range()] == "import")
        .then_some((right.start_byte(), name.start_byte()))
}

pub(super) fn recover(
    parser: &mut Parser,
    tree: Tree,
    source: &str,
) -> Result<(Tree, Option<Vec<u8>>)> {
    if !(source.contains("typeof") && source.contains("import") && source.contains('<')) {
        return Ok((tree, None));
    }
    let mut queries = BTreeSet::new();
    let mut bytes = None;
    visit(tree.root_node(), |node| {
        if let Some((start, keyword)) = candidate(node, source) {
            // A same-length identifier disambiguates the type argument. All
            // consumers still read the original module specifier and source.
            bytes.get_or_insert_with(|| source.as_bytes().to_vec())[keyword + 5] = b'T';
            queries.insert(start);
        }
    });
    let Some(bytes) = bytes else {
        return Ok((tree, None));
    };
    let retry = parser.parse(&bytes, None).context("parse cancelled")?;
    visit(retry.root_node(), |node| {
        if node.kind() == "type_query"
            && !node.has_error()
            && let Some(types) = node.parent().filter(|n| n.kind() == "type_arguments")
            && types.parent().is_some_and(|n| {
                n.kind() == "call_expression"
                    && n.child_by_field_name("type_arguments") == Some(types)
            })
        {
            queries.remove(&node.start_byte());
        }
    });
    ensure!(queries.is_empty(), "syntax error or unsupported syntax");
    Ok((retry, Some(bytes)))
}
