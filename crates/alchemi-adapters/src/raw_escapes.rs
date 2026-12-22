//! tree-sitter-typescript 0.23 rejects escapes that JavaScript allows inside a
//! tagged template, e.g. String.raw`C:\x.ts` or String.raw`\uc2`.
use super::visit;
use std::collections::BTreeSet;
use tree_sitter::Tree;

fn valid(rest: &[u8]) -> bool {
    let hex = |digits: &[u8]| digits.iter().all(u8::is_ascii_hexdigit);
    match rest {
        [b'x', digits @ ..] => digits.len() >= 2 && hex(&digits[..2]),
        [b'u', b'{', code @ ..] => code
            .iter()
            .position(|b| *b == b'}')
            .is_some_and(|end| end > 0 && hex(&code[..end])),
        [b'u', digits @ ..] => digits.len() >= 4 && hex(&digits[..4]),
        _ => true,
    }
}

/// A same-length copy without the backslash of each invalid escape, and where
/// those were. The copy is only for the parser.
pub(super) fn mask(source: &str) -> Option<(String, BTreeSet<usize>)> {
    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut sites = BTreeSet::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
        } else if valid(&bytes[at + 1..]) {
            at += 2;
        } else {
            masked[at] = b'_';
            sites.insert(at);
            at += 1;
        }
    }
    if sites.is_empty() {
        return None;
    }
    Some((String::from_utf8(masked).ok()?, sites))
}

/// Every masked site must be literal text of a tagged template, or a comment.
/// In a string or a plain template the escape is a real syntax error.
pub(super) fn proven(tree: &Tree, mut sites: BTreeSet<usize>) -> bool {
    visit(tree.root_node(), |node| {
        let comment = node.kind() == "comment";
        let tagged = node.kind() == "template_string"
            && node.parent().is_some_and(|call| {
                call.kind() == "call_expression"
                    && call.child_by_field_name("arguments") == Some(node)
            });
        if !comment && !tagged {
            return;
        }
        let mut cursor = node.walk();
        let nested: Vec<_> = node
            .children(&mut cursor)
            .filter(|child| child.kind() == "template_substitution")
            .map(|child| child.byte_range())
            .collect();
        let inside: Vec<_> = sites.range(node.byte_range()).copied().collect();
        for site in inside {
            if !nested.iter().any(|range| range.contains(&site)) {
                sites.remove(&site);
            }
        }
    });
    sites.is_empty()
}
