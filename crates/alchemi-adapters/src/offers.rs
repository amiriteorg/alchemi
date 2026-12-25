//! What an import finds in a file. A name can be declared there, taken from
//! another file or handed on together with everything that one has.
use crate::{review::specifier, sites};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser};

#[derive(Default, PartialEq, Eq, Debug)]
pub struct Offers {
    pub names: BTreeSet<String>,
    /// The modules that the file hands on as a whole, as it writes them.
    pub from: BTreeSet<String>,
}

#[derive(Default)]
pub struct Reader(Parser);

impl Reader {
    /// `None` means that this file cannot be read.
    pub fn offers(&mut self, file: &str, source: &str) -> Option<Offers> {
        let tree = sites::parse(&mut self.0, file, source)?;
        let mut offers = Offers::default();
        if file.ends_with(".py") {
            offers.python(tree.root_node(), source);
        } else {
            offers.web(tree.root_node(), source);
        }
        Some(offers)
    }
}

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn field<'t>(node: Node<'t>, name: &str) -> Option<Node<'t>> {
    node.child_by_field_name(name)
}

impl Offers {
    /// Every name in a pattern. "a.b = 1" and "a[0] = 1" bind none.
    fn bind(&mut self, target: Option<Node>, source: &str) {
        let mut rest: Vec<_> = target.into_iter().collect();
        while let Some(node) = rest.pop() {
            match node.kind() {
                "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => {
                    self.names.insert(text(node, source).to_owned());
                }
                "attribute" | "subscript" => {}
                _ => rest.extend(node.named_children(&mut node.walk())),
            }
        }
    }

    fn web(&mut self, root: Node, source: &str) {
        for statement in root.named_children(&mut root.walk()) {
            if statement.kind() != "export_statement" {
                continue;
            }
            let parts: Vec<_> = statement.children(&mut statement.walk()).collect();
            for part in &parts {
                match part.kind() {
                    // The name of what follows is for the file itself.
                    "default" => {
                        self.names.insert("default".into());
                    }
                    "*" => self
                        .from
                        .extend(specifier(statement, source).map(str::to_owned)),
                    "namespace_export" => self.bind(Some(*part), source),
                    "export_clause" => {
                        for item in part.named_children(&mut part.walk()) {
                            self.bind(field(item, "alias").or(field(item, "name")), source);
                        }
                    }
                    _ => {}
                }
            }
            if parts.iter().any(|part| part.kind() == "default") {
                continue;
            }
            let mut declared = field(statement, "declaration");
            if let Some(inner) = declared.filter(|n| n.kind() == "ambient_declaration") {
                declared = inner.named_child(0);
            }
            let Some(declared) = declared else { continue };
            self.bind(field(declared, "name"), source);
            for item in declared.named_children(&mut declared.walk()) {
                if item.kind() == "variable_declarator" {
                    self.bind(field(item, "name"), source);
                }
            }
        }
    }

    /// Only what runs with the module itself binds a name in it. That can stand
    /// in a branch, but not in a function or class.
    fn python(&mut self, root: Node, source: &str) {
        let mut rest = vec![root];
        while let Some(node) = rest.pop() {
            match node.kind() {
                "function_definition" | "class_definition" => {
                    self.bind(field(node, "name"), source);
                    continue;
                }
                "import_statement" | "import_from_statement" => {
                    for item in node.children_by_field_name("name", &mut node.walk()) {
                        // "import a.b" binds "a", and "as" gives another name.
                        self.bind(field(item, "alias").or(item.named_child(0)), source);
                    }
                    let mut parts = node.walk();
                    let mut parts = node.named_children(&mut parts);
                    if parts.any(|part| part.kind() == "wildcard_import")
                        && let Some(module) = field(node, "module_name")
                    {
                        let module = text(module, source).split_whitespace().collect();
                        self.from.insert(module);
                    }
                    continue;
                }
                "assignment"
                | "augmented_assignment"
                | "for_statement"
                | "type_alias_statement" => {
                    self.bind(field(node, "left"), source);
                }
                "named_expression" => self.bind(field(node, "name"), source),
                "as_pattern_target" => self.bind(Some(node), source),
                _ => {}
            }
            rest.extend(node.named_children(&mut node.walk()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offers(file: &str, source: &str) -> (String, String) {
        let offers = Reader::default().offers(file, source).expect(source);
        let words = |set: BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(" ");
        (words(offers.names), words(offers.from))
    }

    #[test]
    fn a_script_offers_what_it_exports_under_any_name() {
        for (source, names) in [
            ("export const a = 1, b = 2;", "a b"),
            (
                "export const { a, b: c, d = e, ...f } = g(), [h, , i] = j;",
                "a c d e f h i",
            ),
            ("export let a: number;", "a"),
            (
                "export function a() {} export async function* b() {}",
                "a b",
            ),
            ("export class A {} export abstract class B {}", "A B"),
            (
                "export interface A {} export type B = 1; export enum C { D }",
                "A B C",
            ),
            ("export namespace A { export const b = 1; }", "A"),
            (
                "export declare const a: 1; export declare function b(): void;",
                "a b",
            ),
            ("@c export class A {}", "A"),
            ("export { a, b as c, d as default };", "a c default"),
            ("export { a, default as b } from './c';", "a b"),
            ("export type { A, B as C } from './d';", "A C"),
            ("export default function a() {}", "default"),
            ("export default class {}", "default"),
            ("export default a;", "default"),
            ("export * as a from './b';", "a"),
            ("const a = 1; function b() {} { let c; }", ""),
            ("namespace A { export const b = 1; }", ""),
            ("import { a } from './b'; import c from './d';", ""),
        ] {
            assert_eq!(
                offers("a.ts", source),
                (names.into(), String::new()),
                "{source}"
            );
        }
        for (source, from) in [
            ("export * from './a'; export * from \"b\";", "./a b"),
            ("export type * from './a';", "./a"),
            // Only running the file shows these names.
            ("module.exports = { a }; exports.b = 1;", ""),
            ("export = a;", ""),
        ] {
            assert_eq!(
                offers("a.ts", source),
                (String::new(), from.into()),
                "{source}"
            );
        }
    }

    #[test]
    fn a_python_module_offers_what_it_binds() {
        for (source, names) in [
            ("def a(): b = 1\nclass C:\n    d = 1\n", "C a"),
            ("@b\ndef a(): pass\n", "a"),
            ("async def a(): pass\n", "a"),
            ("import a, b.c, d.e as f\n", "a b f"),
            ("from a import b, c as d\nfrom . import e\n", "b d e"),
            ("from a import (\n    b as b,\n    c,\n)\n", "b c"),
            ("a = 1\nb: int = 2\nc = d = 3\ne += 1\n", "a b c d e"),
            ("a, (b, [c, *d]) = e\n", "a b c d"),
            ("a.b = 1\nc[0] = 1\n", ""),
            (
                "try:\n    from a import b\nexcept ImportError:\n    c = None\n",
                "b c",
            ),
            ("if a:\n    def b(): pass\nelse:\n    d = 1\n", "b d"),
            ("for a in b:\n    c = a\n", "a c"),
            ("with a() as b, c() as (d, e):\n    pass\n", "b d e"),
            ("match a:\n    case 1:\n        b = 1\n", "b"),
            ("if (a := b()):\n    pass\n", "a"),
            ("type A = int\n", "A"),
            ("a()\nb = [c for c in d]\n", "b"),
        ] {
            assert_eq!(
                offers("a.py", source),
                (names.into(), String::new()),
                "{source}"
            );
        }
        for (source, from) in [
            ("from .a import *\nfrom . b import *\n", ".a .b"),
            ("from .. import *\nfrom a.b import *\n", ".. a.b"),
        ] {
            assert_eq!(
                offers("a.py", source),
                (String::new(), from.into()),
                "{source}"
            );
        }
    }

    #[test]
    fn a_file_that_does_not_parse_offers_nothing_for_sure() {
        for (file, source) in [("a.ts", "export const {"), ("a.py", "def a(:\n")] {
            assert_eq!(Reader::default().offers(file, source), None);
        }
    }
}
