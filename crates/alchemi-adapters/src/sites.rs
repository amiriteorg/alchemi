//! Place a diagnostic by its declaration and statement, not by its line number.
//! Names and statements are hashed for comparison in memory. Only `shape` may
//! enter an exported fingerprint. It drops literals and comments, so nobody can
//! use it to test a guess for a value in the source.
use crate::{above, grammar, parse_source, rust_syntax, visit};
use alchemi_core::fingerprint;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tree_sitter::{Node, Parser, Tree};

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Anchor {
    /// Enclosing declarations and test titles. Compare locally, never export.
    pub scope: String,
    /// False at the top level of a file, where the scope tells sites apart poorly.
    pub named: bool,
    /// The whole statement on this line. Compare locally, never export.
    pub statement: String,
    /// Declared names and syntax without literals or comments.
    pub shape: String,
}

/// How many steps a locator may take to start with, and for each byte that it
/// reads. Real code needs less than one for a byte.
const STEPS: [usize; 2] = [5_000_000, 20];

pub struct Locator {
    parser: Parser,
    /// The steps that are left for the next files.
    steps: usize,
}

impl Default for Locator {
    fn default() -> Self {
        Self {
            parser: Parser::default(),
            steps: STEPS[0],
        }
    }
}

fn identifier(node: Node) -> bool {
    matches!(
        node.kind(),
        "identifier"
            | "type_identifier"
            | "simple_identifier"
            | "field_identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "shorthand_field_identifier"
            | "statement_identifier"
    )
}

// Several statements can share one line. Their common parent would then
// describe a whole block, so describe the line itself instead.
fn container(node: Node) -> bool {
    matches!(
        node.kind(),
        "program"
            | "module"
            | "source_file"
            | "statement_block"
            | "block"
            | "statements"
            | "class_body"
            | "function_body"
            | "switch_body"
            | "declaration_list"
            | "enum_body"
            | "object"
    )
}

fn declared<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let name = match node.kind() {
        "function_declaration"
        | "generator_function_declaration"
        | "function_expression"
        | "generator_function"
        | "class_declaration"
        | "abstract_class_declaration"
        | "class"
        | "method_definition"
        | "interface_declaration"
        | "enum_declaration"
        | "type_alias_declaration"
        | "internal_module"
        | "variable_declarator"
        | "public_field_definition"
        | "function_definition"
        | "class_definition"
        | "protocol_declaration"
        | "function_item"
        | "mod_item"
        | "trait_item"
        | "struct_item"
        | "enum_item"
        | "const_item"
        | "static_item"
        | "macro_definition" => node.child_by_field_name("name")?,
        "field_definition" => node.child_by_field_name("property")?,
        "impl_item" => node.child_by_field_name("type")?,
        "pair"
            if matches!(
                node.child_by_field_name("value")?.kind(),
                "arrow_function" | "function_expression" | "object"
            ) =>
        {
            node.child_by_field_name("key")?
        }
        _ => return None,
    };
    let text = &source[name.byte_range()];
    (identifier(name) || node.kind() == "impl_item")
        .then_some(text)
        .filter(|text| text.len() <= 256)
}

// Two callbacks in one suite usually differ only by their title. A title is a
// literal, so it may tell sites apart in memory but never reaches the shape.
pub(crate) fn title<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    if node.kind() != "call_expression" {
        return None;
    }
    let mut callee = crate::callee(node)?;
    while matches!(callee.kind(), "member_expression" | "call_expression") {
        callee = callee
            .child_by_field_name("object")
            .or_else(|| callee.child_by_field_name("function"))?;
    }
    if !matches!(
        &source[callee.byte_range()],
        "test" | "it" | "describe" | "suite" | "fit" | "fdescribe" | "xit" | "xdescribe"
    ) {
        return None;
    }
    let first = node.child_by_field_name("arguments")?.named_child(0)?;
    matches!(first.kind(), "string" | "template_string").then(|| &source[first.byte_range()])
}

/// Describes the lines of one parsed file.
struct Reading<'t, 'a> {
    root: Node<'t>,
    source: &'a str,
    /// Many lines can start in one statement, so read each of those once.
    statements: HashMap<(usize, usize), String>,
    steps: &'a mut usize,
}

impl<'a> Reading<'_, 'a> {
    fn spend(&mut self, steps: usize) -> Option<()> {
        let left = self.steps.checked_sub(steps);
        *self.steps = left.unwrap_or(0);
        left.map(|_| ())
    }

    /// `None` once there are no steps left.
    fn describe(&mut self, row: &Row) -> Option<Anchor> {
        self.spend(1)?;
        let mut anchor = Anchor::default();
        let Some(found) = self.root.descendant_for_byte_range(row.start, row.end) else {
            return Some(anchor);
        };
        let mut names = Vec::new();
        let mut scope = Vec::new();
        let mut depth = 0;
        for node in std::iter::once(found).chain(above(self.root, found)) {
            depth += 1;
            if let Some(name) = declared(node, self.source) {
                names.push(name);
                scope.push(name);
            } else if let Some(name) = title(node, self.source) {
                scope.push(name);
            }
        }
        self.spend(depth)?;
        names.reverse();
        anchor.named = !scope.is_empty();
        anchor.scope = fingerprint(scope);
        anchor.statement = if container(found) {
            fingerprint(row.texts.iter().copied())
        } else {
            self.statement(found)?
        };
        let tokens = row.tokens.iter().map(String::as_str);
        anchor.shape = fingerprint(names.into_iter().chain(["|"]).chain(tokens));
        Some(anchor)
    }

    /// Compare tokens, so reformatting or commenting a statement keeps its identity.
    fn statement(&mut self, node: Node) -> Option<String> {
        let place = (node.id(), node.start_byte());
        if let Some(known) = self.statements.get(&place) {
            return Some(known.clone());
        }
        let mut steps = 0;
        let mut texts = Vec::new();
        visit(node, |part| {
            steps += 1;
            if part.child_count() == 0 && !part.is_extra() {
                texts.push(&self.source[part.byte_range()]);
            }
        });
        self.spend(steps)?;
        let statement = fingerprint(texts);
        self.statements.insert(place, statement.clone());
        Some(statement)
    }
}

#[derive(Default)]
struct Row<'a> {
    start: usize,
    end: usize,
    texts: Vec<&'a str>,
    /// What of the texts can leave this process.
    tokens: Vec<String>,
}

pub(crate) fn parse(parser: &mut Parser, file: &str, source: &str) -> Option<Tree> {
    if file.ends_with(".rs") {
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .ok()?;
        return rust_syntax::parse(parser, source)
            .ok()
            .map(|read| read.tree);
    }
    let language = if file.ends_with(".py") {
        tree_sitter_python::LANGUAGE.into()
    } else if file.ends_with(".swift") {
        tree_sitter_swift::LANGUAGE.into()
    } else {
        grammar(file)?
    };
    parser.set_language(&language).ok()?;
    parse_source(parser, file, source).ok()
}

impl Locator {
    /// Describe the requested one-based lines. A line outside the file, a blank
    /// line or an unreadable file yields no anchor rather than a guess, and so
    /// does the rest of code that would take too long.
    pub fn anchors(
        &mut self,
        file: &str,
        source: &str,
        lines: &BTreeSet<usize>,
    ) -> BTreeMap<usize, Anchor> {
        let Some(tree) = parse(&mut self.parser, file, source) else {
            return BTreeMap::new();
        };
        let mut rows = BTreeMap::<usize, Row>::new();
        visit(tree.root_node(), |node| {
            let line = node.start_position().row + 1;
            if node.child_count() > 0 || node.is_extra() || !lines.contains(&line) {
                return;
            }
            let row = rows.entry(line).or_insert_with(|| Row {
                start: node.start_byte(),
                ..Row::default()
            });
            row.end = row.end.max(node.end_byte());
            let text = &source[node.byte_range()];
            row.texts.push(text);
            // Keywords, punctuation and names only. Every other leaf can hold a value.
            row.tokens.push(if identifier(node) || !node.is_named() {
                text.to_owned()
            } else {
                format!("<{}>", node.kind())
            });
        });
        self.steps = self.steps.saturating_add(source.len() * STEPS[1]);
        let mut reading = Reading {
            root: tree.root_node(),
            source,
            statements: HashMap::new(),
            steps: &mut self.steps,
        };
        rows.into_iter()
            .map_while(|(line, row)| Some((line, reading.describe(&row)?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(file: &str, source: &str, line: usize) -> Anchor {
        Locator::default()
            .anchors(file, source, &BTreeSet::from([line]))
            .remove(&line)
            .unwrap()
    }

    #[test]
    fn literal_values_and_comments_never_change_an_exported_shape() {
        for (file, source) in [
            ("a.ts", "export const apiKey = 'VALUE'; // NOTE\n"),
            ("a.js", "const password = `VALUE`;\n"),
            ("a.tsx", "const x = <p title=\"VALUE\">NOTE</p>;\n"),
            ("a.ts", "const re = /VALUE/; /* NOTE */\n"),
            ("a.py", "api_key = \"VALUE\"  # NOTE\n"),
            ("a.py", "api_key = f'VALUE{x}'\n"),
            ("a.rs", "const KEY: &str = \"VALUE\"; // NOTE\n"),
            ("a.rs", "const KEY: &str = r#\"VALUE\"#;\n"),
            ("a.swift", "let apiKey = \"VALUE\" // NOTE\n"),
        ] {
            let one = at(file, &source.replace("VALUE", "hunter2"), 1);
            let two = at(
                file,
                &source.replace("VALUE", "s3cr3t").replace("NOTE", "other"),
                1,
            );
            assert_eq!(one.shape, two.shape, "{file} {source}");
            assert_ne!(one.statement, two.statement, "{file} {source}");
            assert!(!one.shape.is_empty());
        }
    }

    #[test]
    fn numbers_are_values_too() {
        let one = at("a.ts", "const pin = 1234;", 1);
        assert_eq!(one.shape, at("a.ts", "const pin = 9999;", 1).shape);
        assert_ne!(one.shape, at("a.ts", "const other = 1234;", 1).shape);
    }

    #[test]
    fn scopes_distinguish_declarations_and_test_titles() {
        let source = "class Cart {\n  load() {\n    try { a(); } catch {}\n  }\n  save() {\n    try { a(); } catch {}\n  }\n}\ntest('one', () => {\n  debugger;\n});\ntest('two', () => {\n  debugger;\n});\ndebugger;\n";
        let mut found =
            Locator::default().anchors("a.js", source, &BTreeSet::from([3, 6, 10, 13, 15, 40]));
        assert_eq!(found.len(), 5);
        let mut take = |line| found.remove(&line).unwrap();
        let (load, save, one, two, top) = (take(3), take(6), take(10), take(13), take(15));
        assert_ne!(load.scope, save.scope);
        assert_ne!(load.shape, save.shape);
        assert_eq!(load.statement, save.statement);
        assert_ne!(one.scope, two.scope);
        assert_eq!(one.shape, two.shape);
        assert!(load.named && one.named && !top.named);
        let rust = "impl Store {\n  fn get(&self) { a.unwrap(); }\n}\nimpl Cache {\n  fn get(&self) { a.unwrap(); }\n}\n";
        assert_ne!(at("a.rs", rust, 2).scope, at("a.rs", rust, 5).scope);
    }

    #[test]
    fn several_statements_on_a_line_do_not_describe_their_block() {
        let first = at("a.js", "a(); debugger;\nb();\n", 1);
        assert_eq!(first, at("a.js", "a(); debugger;\nchanged();\n", 1));
        assert!(
            Locator::default()
                .anchors("a.js", "const =", &BTreeSet::from([1]))
                .is_empty()
        );
        assert!(
            Locator::default()
                .anchors(".alchemi.toml", "x=1", &BTreeSet::from([1]))
                .is_empty()
        );
        let noted = at("a.js", "function a() {\n  // note\n  b();\n}\n", 1);
        assert_eq!(noted, at("a.js", "function a() {\n  b();\n}\n", 1));
        // The grammar puts this comment inside the statement.
        let plain = at("a.js", "function a() {\n  try { b(); } catch {}\n}\n", 2);
        let noted = "function a() {\n  try { b(); } catch {} // note\n}\n";
        assert_eq!(plain, at("a.js", noted, 2));
    }
}
