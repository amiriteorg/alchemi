//! Who uses a public name. The module that has it can do that, and so can a file
//! that loads this module.
use crate::sites;
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser};

/// Names from a list. Whoever only declares, imports or exports one doesn't use
/// it.
#[derive(Default, PartialEq, Eq, Debug)]
pub struct Uses {
    pub names: BTreeSet<String>,
    /// The file declares these with a decorator, so a framework can know them.
    pub decorated: BTreeSet<String>,
}

#[derive(Default)]
pub struct Reader(Parser);

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

/// Does this node declare its own name?
fn declares(kind: &str) -> bool {
    matches!(
        kind,
        "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "class_declaration"
            | "abstract_class_declaration"
            | "interface_declaration"
            | "type_alias_declaration"
            | "enum_declaration"
            | "internal_module"
            | "variable_declarator"
            | "function_definition"
            | "class_definition"
    )
}

/// The declaration that a decorator belongs to.
fn decorated(node: Node) -> Option<Node> {
    match node.kind() {
        "decorated_definition" => node.child_by_field_name("definition"),
        "export_statement" => {
            node.child_by_field_name("decorator")?;
            node.child_by_field_name("declaration")
        }
        "class_declaration" | "abstract_class_declaration" => {
            node.child_by_field_name("decorator")?;
            Some(node)
        }
        _ => None,
    }
}

/// What an import takes from another module, and the name that it has here.
fn imported<'t>(node: Node<'t>, parent: &str, field: Option<&str>) -> Option<[Node<'t>; 2]> {
    match (node.kind(), parent, field) {
        ("import_specifier" | "aliased_import", ..) => {
            let name = node.child_by_field_name("name")?;
            Some([name, node.child_by_field_name("alias").unwrap_or(name)])
        }
        ("dotted_name", "import_from_statement", Some("name")) => Some([node, node]),
        _ => None,
    }
}

/// Does a file take this name out of a module right here?
fn taken(kind: &str, parent: &str, field: Option<&str>) -> bool {
    kind == "shorthand_property_identifier_pattern"
        || matches!(
            (parent, field),
            ("member_expression" | "nested_identifier", Some("property"))
                | ("nested_type_identifier", Some("name"))
                | ("pair_pattern", Some("key"))
                | ("attribute", Some("attribute"))
        )
}

/// Is this a name that the code only binds, or one that belongs to something else?
fn other(kind: &str, parent: &str, field: Option<&str>) -> bool {
    match (parent, field) {
        ("attribute", Some("attribute"))
        | ("keyword_argument" | "variable_declarator", Some("name")) => true,
        ("assignment" | "augmented_assignment" | "for_statement" | "for_in_clause", _) => {
            field == Some("left") && !matches!(kind, "attribute" | "subscript")
        }
        _ => false,
    }
}

impl Reader {
    /// `own` is for the module that declares the names. `None` means that this
    /// file cannot be read.
    pub fn uses(
        &mut self,
        file: &str,
        source: &str,
        names: &BTreeSet<&str>,
        own: bool,
    ) -> Option<Uses> {
        let tree = sites::parse(&mut self.0, file, source)?;
        let mut uses = Uses::default();
        // What this file calls each of the names, and every name that its code
        // has.
        let mut here: Vec<(&str, &str)> = vec![];
        let mut seen = BTreeSet::new();
        if own {
            here.extend(names.iter().map(|name| (*name, *name)));
        }
        // The declarations of these names around a place. A function that only
        // calls itself is not in use.
        let mut around: Vec<(usize, &str)> = vec![];
        // Up to here, the code only gives names to something.
        let mut binds = 0;
        let mut parents = vec![""];
        let mut cursor = tree.walk();
        loop {
            let (node, field) = (cursor.node(), cursor.field_name());
            let (kind, parent) = (node.kind(), parents[parents.len() - 1]);
            around.retain(|(end, _)| node.start_byte() < *end);
            let known = |node: Node| names.get(text(node, source)).copied();
            let named = |node: Node| node.child_by_field_name("name").and_then(known);
            if let Some(name) = decorated(node).and_then(named) {
                uses.decorated.insert(name.to_owned());
            }
            if own {
                let name = declares(kind).then(|| named(node)).flatten();
                around.extend(name.map(|name| (node.end_byte(), name)));
            } else if let Some([name, local]) = imported(node, parent, field) {
                here.extend(known(name).map(|name| (text(local, source), name)));
            } else if taken(kind, parent, field) {
                uses.names.extend(known(node).map(str::to_owned));
            }
            let import = matches!(kind, "import_statement" | "import_from_statement");
            if import || other(kind, parent, field) {
                binds = binds.max(node.end_byte());
            }
            let used = matches!(
                kind,
                "identifier" | "type_identifier" | "shorthand_property_identifier"
            );
            if used && node.start_byte() >= binds {
                let word = text(node, source);
                if around.iter().all(|(_, name)| *name != word) {
                    seen.insert(word);
                }
            }
            if kind != "export_clause" && cursor.goto_first_child() {
                parents.push(kind);
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    let used = here.iter().filter(|(local, _)| seen.contains(local));
                    uses.names.extend(used.map(|(_, name)| (*name).to_owned()));
                    return Some(uses);
                }
                parents.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names that a file uses, and the ones that a decorator is about.
    fn uses(file: &str, source: &str, own: bool) -> [String; 2] {
        let names = BTreeSet::from(["a", "b", "C"]);
        let uses = Reader::default().uses(file, source, &names, own);
        let Uses { names, decorated } = uses.expect(source);
        [names, decorated].map(|set| set.into_iter().collect::<Vec<_>>().join(" "))
    }

    #[test]
    fn a_module_uses_a_name_that_it_does_more_with_than_declare() {
        for (source, names) in [
            ("export const a = 1, b = 2;", ""),
            ("export const a = 1; export const b = a;", "a"),
            ("export function a() { b(); }\nfunction b() {}", "b"),
            // Only for itself.
            ("export function a() { return a(); }", ""),
            ("export function* a() { yield* a(); }", ""),
            ("export const a = () => a();", ""),
            ("export class C { copy() { return new C(); } }", ""),
            ("export class C {}\nexport const a = new C();", "C"),
            ("export type C = 1;", ""),
            ("export type C = 1; let c: C;", "C"),
            ("export interface C {}", ""),
            ("export interface C {}\ninterface D extends C {}", "C"),
            ("export enum C {}", ""),
            ("export enum C { D }\nlet d = C.D;", "C"),
            ("export namespace C {}", ""),
            ("export function a(): void;\nexport function a() {}", ""),
            ("export abstract class C { static a = 1; }", ""),
            ("export const { a, c: b } = d;", ""),
            ("export const [a, b] = c;", ""),
            ("const a = 1;\nexport { a, a as b };", ""),
            ("const a = 1;\nexport default a;", "a"),
            ("export const a = 1;\nc({ a });", "a"),
            // The name of something else, a comment or a text.
            ("export const a = 1;\nc.a = { a: 1 }; // a\n'a';", ""),
            ("export const a = 1;\nconst c = <a.b />;", "a"),
            ("export const C = 1;\nconst c = <C />;", "C"),
        ] {
            assert_eq!(uses("a.tsx", source, true)[0], names, "{source}");
        }
        for (source, names) in [
            ("a = 1\ndef b(): pass\nclass C: pass\n", ""),
            ("def a(): pass\ndef b(): a()\n", "a"),
            ("def a(): a()\nclass C:\n    def c(self): return C()\n", ""),
            ("a, (b, C) = 1, (2, 3)\na += 1\n", ""),
            ("a: int = b\n", "b"),
            ("a = b = C\n", "C"),
            ("a = {}\na[0] = 1\n", "a"),
            ("a = c()\na.b = 1\n", "a"),
            ("for a in b: pass\n[c for C in b]\n", "b"),
            ("a = 1\nc(a=2)\nc.a()\n# a\n'a'\n", ""),
            ("a = 1\nc(b=a)\n", "a"),
        ] {
            assert_eq!(uses("a.py", source, true)[0], names, "{source}");
        }
    }

    #[test]
    fn another_file_has_to_take_a_name_out_of_a_module() {
        for (source, names) in [
            (
                "import { a, b as c, type C } from './m';\na(c as C);",
                "C a b",
            ),
            ("a();\nimport { a, b } from './m';\nc = { b };", "a b"),
            ("import { a } from './m';\nexport default a;", "a"),
            // An import alone is no use, and here somebody else has the name.
            ("import { a, b as c, type C } from './m';", ""),
            ("import { a as c } from './m';\na();", ""),
            ("import { a } from './m';\nconst c = { a: 1 };", ""),
            ("import * as m from './m';\nm.a(); let c: m.C;", "C a"),
            ("const { a, b: c } = await import('./m');", "a b"),
            ("import * as m from './m';\nconst c = <m.C />;", "C"),
            // These have nothing to do with the module.
            ("function a() {}\na({ b: 1 }); class C {}", ""),
            ("import a from './m';\nimport c from './b';\na();", ""),
            // Handing a name on is no use.
            ("export { a, b as c } from './m';", ""),
            ("import { a, b as c } from './m';\nexport { a, c };", ""),
            ("// a\n'a';", ""),
        ] {
            assert_eq!(uses("b.tsx", source, false)[0], names, "{source}");
        }
        for (source, names) in [
            ("from m import a, b as c\na(c)\n", "a b"),
            (
                "from m import (\n    a,\n    C as d,\n)\nclass e(a, d): pass\n",
                "C a",
            ),
            ("from m import a, b as c\n__all__ = ['a', 'c']\n", ""),
            ("from m import a\nb(a=1)\nfor a in c: pass\n", ""),
            ("from a import c\na()\n", ""),
            ("import m\nm.a(m.C)\n", "C a"),
            ("from m import *\na()\n", ""),
            ("def a(b): return b\na(b=1)\n", ""),
        ] {
            assert_eq!(uses("b.py", source, false)[0], names, "{source}");
        }
    }

    #[test]
    fn a_decorator_can_tell_a_framework_about_a_declaration() {
        for (file, source, names) in [
            ("a.py", "@c\ndef a(): pass\n", "a"),
            ("a.py", "@c\nclass C:\n    @d\n    def e(self): a()\n", "C"),
            ("a.py", "def a(): pass\n@a\ndef c(): pass\n", ""),
            ("a.ts", "@c('x-y') export class C {}", "C"),
            ("a.ts", "export @c class C {}", "C"),
            ("a.ts", "@c class C {}", "C"),
            ("a.ts", "@c abstract class C {}", "C"),
            ("a.ts", "export class C { @c() d = 1; }", ""),
        ] {
            assert_eq!(uses(file, source, true)[1], names, "{source}");
        }
        // The decorator itself is a function like any other.
        for (file, source, names) in [
            ("a.py", "@a\n@b.get(C)\ndef d(): pass\n", "C a b"),
            ("a.ts", "class D { @a() c = 1; }", "a"),
        ] {
            assert_eq!(uses(file, source, true)[0], names, "{source}");
        }
        assert_eq!(uses("b.py", "@m.a\ndef b(): pass\n", false)[0], "a");
    }

    #[test]
    fn a_file_that_does_not_parse_tells_nothing() {
        for (file, source) in [("a.ts", "const {"), ("a.py", "def a(:\n")] {
            let names = BTreeSet::from(["a"]);
            assert_eq!(Reader::default().uses(file, source, &names, true), None);
        }
    }
}
