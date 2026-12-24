//! Where a source can have gaps. The proof sorts out what looks like one in
//! a string or in other code.
use super::{Gap, Gaps, Kind, Script, TIME, parse, visit};
use std::{collections::BTreeMap, ops::Range};
use tree_sitter::{Node, Parser};

/// Words that are types or begin one.
const TYPES: [&str; 14] = [
    "abstract",
    "any",
    "boolean",
    "infer",
    "keyof",
    "never",
    "number",
    "object",
    "readonly",
    "string",
    "symbol",
    "undefined",
    "unique",
    "unknown",
];

/// Reserved words that begin a type.
const VALUES: [&str; 8] = [
    "false", "import", "new", "null", "this", "true", "typeof", "void",
];

/// Words that begin a member or a declaration, but not always.
const CONTEXT: [&str; 12] = [
    "async",
    "await",
    "declare",
    "get",
    "let",
    "module",
    "namespace",
    "override",
    "set",
    "static",
    "type",
    "using",
];

/// Words that no variable can have as its name.
const RESERVED: [&str; 36] = [
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
];

impl Script {
    /// Places that the text alone gives away. A wrong one does no harm, such
    /// as an import in a string, or the parser fails and it goes again.
    pub(super) fn scan(&self, source: &str, found: &mut Gaps) {
        escapes(source, found);
        for (at, _) in source.match_indices('\0') {
            let kind = Kind::Nul;
            found.insert(at, Gap { end: at + 1, kind });
        }
        if self.types {
            found.extend(imports(source));
            variances(source, found);
            signatures(source, found);
        }
        self.words(source, found);
    }

    /// Words that the grammars take for their own.
    fn words(&self, source: &str, found: &mut Gaps) {
        let mut end = 0;
        while let Some(n) = source[end..].find(part_of_name) {
            let at = end + n;
            let name = word(source, at);
            end = at + name.len();
            let before = source[..at].trim_end();
            let next = code(source, end);
            let (same, after) = (!source[end..next].contains('\n'), &source[next..]);
            let colon = after.starts_with(':') || after.starts_with("?:");
            // It is the first on its line.
            let first = source[before.len()..at].contains('\n');
            let kind = match name {
                // Each of these needs a name after it on the same line.
                "abstract" | "accessor" if !same || !after.starts_with(named) => Kind::Name,
                "using" if !after.starts_with(part_of_name) => Kind::Name,
                "accessor" => Kind::Accessor,
                "as" | "satisfies" if last_word(before) == "let" => Kind::Name,
                "assert" if before.ends_with(['"', '\'']) && after.starts_with('{') => {
                    Kind::Attributes
                }
                "global" if after.starts_with('{') => Kind::Global,
                "in" | "instanceof" if colon || first && after.starts_with('(') => Kind::Label,
                "readonly" if last_word(before) == "keyof" => Kind::KeyOf,
                "type" if last_word(before) == "export" && after.starts_with('*') => {
                    Kind::TypeExport
                }
                _ if self.types => {
                    let own = TYPES.contains(&name);
                    let key = before.ends_with('[') && word(after, 0) == "in";
                    let element = before.ends_with(['[', ',']) && colon;
                    if key && (own || CONTEXT.contains(&name)) {
                        Kind::Label
                    } else if element && (own || VALUES.contains(&name)) {
                        Kind::Element
                    } else {
                        continue;
                    }
                }
                _ if RESERVED.contains(&name) => {
                    let taken = before.ends_with(['{', ',']) && word(after, 0) == "as";
                    let given = last_word(before) == "as"
                        && (after.starts_with([',', '}']) || word(after, 0) == "from");
                    let value = after.strip_prefix('=').map(str::trim_start);
                    let attribute = value.is_some_and(|text| text.starts_with(['"', '\'', '{']))
                        || after.starts_with('>')
                        || after.starts_with("/>")
                        || after
                            .strip_prefix(':')
                            .is_some_and(|text| text.starts_with(part_of_name));
                    if taken || given || attribute {
                        Kind::Label
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            found.insert(at, Gap { end, kind });
        }
    }

    /// Places where the parser lost its way.
    pub(super) fn errors(&self, root: Node, source: &str, found: &mut Gaps) {
        let bytes = source.as_bytes();
        // How far strings and text are done.
        let (mut seen, mut text) = (0, 0);
        visit_below(root, |node, above| {
            let Range { start, end } = node.byte_range();
            let lost = node.is_error() || node.is_missing();
            if let Some(above) = above.last().filter(|_| lost) {
                match above.kind() {
                    "string" if start >= seen && bytes.get(start) == Some(&b'&') => {
                        let quote = bytes[above.start_byte()];
                        let rest = bytes[start..].iter().position(|byte| *byte == quote);
                        seen = rest.map_or(source.len(), |n| start + n);
                        ampersands(source, start..seen, found);
                    }
                    // An attribute without a value.
                    "jsx_opening_element" | "jsx_self_closing_element"
                        if RESERVED.contains(&&source[start..end]) =>
                    {
                        let kind = Kind::Label;
                        found.insert(start, Gap { end, kind });
                    }
                    "class_body"
                    | "method_definition"
                    | "field_definition"
                    | "public_field_definition"
                    // The type of the field goes on with the name of the member.
                    | "lookup_type" => {
                        if let Some(at) = member(node, source) {
                            let kind = Kind::Separator;
                            found.insert(at - 1, Gap { end: at, kind });
                        }
                    }
                    _ => {}
                }
            }
            let element = matches!(
                node.kind(),
                "jsx_text"
                    | "jsx_expression"
                    | "jsx_opening_element"
                    | "jsx_closing_element"
                    | "jsx_self_closing_element"
                    | "html_character_reference"
            );
            if element && end >= text && source[end..].trim_start().starts_with('&') {
                // It is all text up to the next tag or expression.
                let rest = bytes[end..].iter();
                let next = rest.take_while(|byte| !matches!(byte, b'<' | b'{'));
                text = end + next.count();
                ampersands(source, end..text, found);
            }
        });
    }
}

/// Visit every node with all those above it, for which a node has to search
/// the tree from its root.
fn visit_below<'t>(root: Node<'t>, mut f: impl FnMut(Node<'t>, &[Node<'t>])) {
    let mut above = Vec::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        f(node, &above);
        if cursor.goto_first_child() {
            above.push(node);
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            above.pop();
        }
    }
}

/// How many nodes stand above the deepest one.
pub(super) fn depth(root: Node) -> usize {
    let mut most = 0;
    visit_below(root, |_, above| most = most.max(above.len()));
    most
}

/// Imports that a whole tree compares with something. Nobody does that.
pub(super) fn compared(root: Node, source: &str, found: &mut Gaps) {
    let imports: Gaps = imports(source).collect();
    if imports.is_empty() {
        return;
    }
    let mut seen = 0;
    visit(root, |node| {
        let field = |name| node.child_by_field_name(name);
        if node.kind() == "binary_expression"
            && field("operator").is_some_and(|n| n.kind() == "<")
            && let Some(right) = field("right").filter(|n| n.end_byte() > seen)
        {
            let inside = right.start_byte().max(seen)..right.end_byte();
            found.extend(imports.range(inside).map(|(at, gap)| (*at, *gap)));
            seen = right.end_byte();
        }
    });
}

/// Every list in angle brackets before a template that can be one of types.
/// Then the compiler takes it for types.
pub(super) fn tag_types(root: Node, copy: &[u8], parser: &mut Parser, found: &mut Gaps) {
    let quotes = copy.iter().enumerate().filter(|(_, byte)| **byte == b'`');
    let lists: BTreeMap<_, _> = quotes
        .filter_map(|(at, _)| Some((at, types_before(&copy[..at])?)))
        .collect();
    if lists.is_empty() {
        return;
    }
    visit(root, |node| {
        // It can also be in the text of an element.
        if node.kind() == "`"
            && let Some(Range { start, end }) = lists.get(&node.start_byte()).cloned()
            && are_types(&copy[start..end], parser)
        {
            let kind = Kind::TagTypes;
            found.insert(start, Gap { end, kind });
        }
    });
}

/// How far a list in brackets can go on.
const LIST: usize = 2048;

/// What stands in angle brackets at the end of a text.
fn types_before(text: &[u8]) -> Option<Range<usize>> {
    let text = text.trim_ascii_end();
    let mut depth = 0;
    for (n, byte) in text.iter().enumerate().rev().take(LIST) {
        match byte {
            b'>' if n > 0 && text[n - 1] == b'=' => {}
            b'>' | b')' | b']' | b'}' => depth += 1,
            b'<' | b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return (*byte == b'<').then_some(n..text.len());
        }
    }
    None
}

/// The grammar also takes the two signs of a logical operator for signs
/// between types.
fn are_types(list: &[u8], parser: &mut Parser) -> bool {
    let logical = list.windows(2).any(|pair| matches!(pair, b"&&" | b"||"));
    !logical && reads(&[b"let a: A", list, b";"], parser)
}

/// Is this a program without an error?
fn reads(code: &[&[u8]], parser: &mut Parser) -> bool {
    parse(parser, &code.concat(), TIME).is_some_and(|tree| !tree.root_node().has_error())
}

fn part_of_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// Can the name of a member begin like this?
fn named(c: char) -> bool {
    part_of_name(c) || matches!(c, '"' | '\'' | '#' | '[')
}

/// The name or keyword that starts here.
fn word(source: &str, at: usize) -> &str {
    let rest = &source[at..];
    &rest[..rest.find(|c| !part_of_name(c)).unwrap_or(rest.len())]
}

/// The name or keyword that a text ends with.
fn last_word(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| part_of_name(*c));
    &text[start.last().map_or(text.len(), |(at, _)| at)..]
}

/// The first position from here on that is neither blank nor in a comment.
fn code(source: &str, mut at: usize) -> usize {
    loop {
        let rest = source[at..].trim_start();
        at = source.len() - rest.len();
        let comment = if rest.starts_with("//") {
            rest.find('\n')
        } else if rest.starts_with("/*") {
            rest.find("*/").map(|n| n + 2)
        } else {
            return at;
        };
        at += comment.unwrap_or(rest.len());
    }
}

/// Every import of one plain string on one line, which the name that takes
/// its place needs.
fn imports(source: &str) -> impl Iterator<Item = (usize, Gap)> + '_ {
    source.match_indices("import").filter_map(|(at, name)| {
        let before = &source[..at];
        if before.ends_with(part_of_name) {
            return None;
        }
        let rest = source[at + name.len()..].trim_start();
        let rest = rest.strip_prefix('(')?.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let text = &rest[1..];
        let close = text.find([quote, '\\', '\n'])?;
        let rest = text[close..].strip_prefix(quote)?;
        let rest = rest.trim_start().strip_prefix(')')?;
        let end = source.len() - rest.len();
        let kind = Kind::Import;
        (!source[at..end].contains('\n')).then_some((at, Gap { end, kind }))
    })
}

fn variances(source: &str, found: &mut Gaps) {
    // The next word, if it is on the same line.
    let after = |end: usize| {
        let at = code(source, end);
        let same = !source[end..at].contains('\n');
        (at, if same { word(source, at) } else { "" })
    };
    for (at, _) in source.match_indices(['<', ',']) {
        let start = code(source, at + 1);
        let first = word(source, start);
        let mut end = start + first.len();
        let (second, name) = after(end);
        if !matches!(first, "in" | "out") || name.is_empty() {
            continue;
        }
        if (first, name) == ("in", "out") && !after(second + name.len()).1.is_empty() {
            end = second + name.len();
        }
        let kind = Kind::Variance;
        found.insert(start, Gap { end, kind });
    }
}

/// The backslash of each escape that only raw text may hold.
fn escapes(source: &str, found: &mut Gaps) {
    let bytes = source.as_bytes();
    let hex = |digits: &[u8]| digits.iter().all(u8::is_ascii_hexdigit);
    let valid = |rest: &[u8]| match rest {
        [b'x', digits @ ..] => digits.len() >= 2 && hex(&digits[..2]),
        [b'u', b'{', code @ ..] => {
            let end = code.iter().position(|byte| *byte == b'}');
            end.is_some_and(|end| end > 0 && hex(&code[..end]))
        }
        [b'u', digits @ ..] => digits.len() >= 4 && hex(&digits[..4]),
        _ => true,
    };
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        if *byte != b'\\' {
            at += 1;
        } else if valid(&bytes[at + 1..]) {
            at += 2;
        } else {
            let kind = Kind::Escape;
            found.insert(at, Gap { end: at + 1, kind });
            at += 1;
        }
    }
}

/// Every escape, as a type can be a template. What escapes a value can be a
/// name as well until the proof.
pub(super) fn type_escapes(source: &str, found: &mut Gaps) {
    let mut end = 0;
    for (at, _) in source.match_indices('\\') {
        if at >= end
            && let Some(escaped) = source[at + 1..].chars().next()
        {
            end = at + 1 + escaped.len_utf8();
            let kind = Kind::TypeEscape;
            found.insert(at, Gap { end, kind });
        }
    }
}

/// Every parameter in braces with a type. A function has these too, and there
/// a name in its place does no harm until the proof.
pub(super) fn patterns(source: &str, parser: &mut Parser, found: &mut Gaps) {
    let mut open = Vec::new();
    let mut seen = 0;
    for (at, sign) in source.match_indices(['{', '}']) {
        if sign == "{" {
            open.push(at);
        } else if let Some(start) = open.pop()
            && start >= seen
        {
            let end = at + 1;
            let after = source[end..].trim_start();
            let typed = after.starts_with(':') || after.starts_with("?:");
            if typed && source[..start].trim_end().ends_with(['(', ',']) {
                seen = end;
                let list = &source.as_bytes()[start..end];
                if reads(&[b"let ", list, b" = a;"], parser) {
                    let kind = Kind::Pattern;
                    found.insert(start, Gap { end, kind });
                }
            }
        }
    }
}

/// A member that begins like an operator, after a field that only a line
/// break ends.
fn member(error: Node, source: &str) -> Option<usize> {
    let at = [error.start_byte(), code(source, error.end_byte())];
    at.into_iter().find(|at| {
        let (before, after) = source.split_at(*at);
        after.starts_with(['[', '*']) && before[before.trim_end().len()..].contains('\n')
    })
}

/// Every ampersand here. One that starts an entity can be text as well.
fn ampersands(source: &str, range: Range<usize>, found: &mut Gaps) {
    for (n, _) in source[range.clone()].match_indices('&') {
        let at = range.start + n;
        let kind = Kind::Ampersand;
        found.insert(at, Gap { end: at + 1, kind });
    }
}

/// A blank before type parameters at the start of a line, if a member can end
/// before it.
fn signatures(source: &str, found: &mut Gaps) {
    let bytes = source.as_bytes();
    let mut at = 0;
    // The last byte of code, and whether this line has any yet.
    let (mut last, mut first) = (b';', true);
    while let Some(&byte) = bytes.get(at) {
        let end = match (byte, bytes.get(at + 1)) {
            (b'/', Some(b'/')) => source[at..].find('\n'),
            (b'/', Some(b'*')) => source[at + 2..].find("*/").map(|n| n + 4),
            (b' ' | b'\t' | b'\r', _) => Some(1),
            (b'\n', _) => {
                first = true;
                Some(1)
            }
            _ => {
                let ended = last.is_ascii_alphanumeric()
                    || !last.is_ascii()
                    || b"_$)]}>\"'`".contains(&last);
                if byte == b'<' && first && ended && generic(&bytes[at..]) {
                    let kind = Kind::Separator;
                    found.insert(at - 1, Gap { end: at, kind });
                }
                let arrow = byte == b'>' && last == b'=' && bytes[at - 1] == b'=';
                (last, first) = (if arrow { b'=' } else { byte }, false);
                // A string ends on its line.
                let string = matches!(byte, b'"' | b'\'');
                let quote = |b: &u8| *b == byte || *b == b'\n';
                let rest = || bytes[at + 1..].iter().position(quote).map(|n| n + 2);
                if string { rest() } else { Some(1) }
            }
        };
        at += end.unwrap_or(bytes.len());
    }
}

/// Do these type parameters belong to a list of parameters?
fn generic(text: &[u8]) -> bool {
    let text = &text[..text.len().min(LIST)];
    let mut depth = 0;
    for (n, byte) in text.iter().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' if text[n - 1] != b'=' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            let next = text[n + 1..]
                .iter()
                .find(|byte| !byte.is_ascii_whitespace());
            return next == Some(&b'(');
        }
    }
    false
}
