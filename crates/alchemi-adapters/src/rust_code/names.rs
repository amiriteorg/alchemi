//! The names of other crates that a file uses and the names that it declares.
use super::Reader;
use alchemi_graph::cargo::{Declared, Named, Source};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Longer than any path that somebody wrote.
const PARTS: usize = 12;
const PATH: usize = 256;
/// More than one declaration of imports ever has.
const IMPORTS: usize = 20_000;

/// What the names of one file stand for.
#[derive(Default)]
pub(super) struct Names<'s> {
    seen: BTreeSet<(String, usize)>,
    /// What an import brings in, with its path.
    brought: BTreeMap<&'s str, Vec<&'s str>>,
    /// The bytes of the last path. The paths inside of it say nothing new.
    last: (usize, usize),
    /// What each module declares: a name, the module and the scope.
    declared: Vec<(&'s str, usize, usize)>,
}

impl Names<'_> {
    /// Keep what other files can need to know.
    pub fn finish(self, found: &mut Source) {
        found.crates.retain(|used| {
            let first = used.name.split("::").next().unwrap_or("");
            // `use a::a` brings in an item, and "a" is still the crate.
            let path = self.brought.get(first);
            path.is_none_or(|path| path.first() == Some(&first))
        });
        // All others are there in every build.
        let open = |one: &&(&str, usize, usize)| one.0.is_empty() || found.gated(one.2);
        let gated: BTreeSet<_> = self.declared.iter().filter(open).collect();
        let gated: BTreeSet<_> = gated.iter().map(|one| (one.0, one.1)).collect();
        let declared = self.declared.iter();
        let declared = declared.filter(|one| gated.contains(&(one.0, one.1)));
        let declared = declared.map(|&(name, within, scope)| Declared {
            name: name.to_owned(),
            within,
            scope,
        });
        found.declared = declared.collect();
    }
}

/// Whether a macro only looks at something, as `compile_error` does.
fn only_checks(call: &str) -> bool {
    let name = call.split('!').next().unwrap_or("").trim_end();
    let name = name.rsplit("::").next().unwrap_or(name).trim_start();
    name == "compile_error" || name.starts_with("assert") || name.starts_with("const_assert")
}

/// Whether this can be the name of another crate.
fn foreign(name: &str) -> bool {
    !matches!(
        name,
        "std" | "core" | "alloc" | "crate" | "self" | "super" | "proc_macro" | "test"
    ) && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase())
}

impl<'t, 's> Reader<'t, 's> {
    /// The names of a path. `None` if it does not start with a plain one.
    fn names(&self, node: Node<'t>) -> Option<Vec<&'s str>> {
        let mut parts = Vec::new();
        let mut at = Some(node);
        while let Some(node) = at {
            match node.kind() {
                "scoped_identifier" | "scoped_type_identifier" => {
                    parts.push(node.child_by_field_name("name")?);
                    at = node.child_by_field_name("path");
                }
                "identifier" | "crate" | "self" | "super" => {
                    parts.push(node);
                    at = None;
                }
                "generic_type" | "generic_function" => {
                    at = node
                        .child_by_field_name("type")
                        .or_else(|| node.child_by_field_name("function"));
                }
                // Such as `<T as a::B>::c`.
                _ => return None,
            }
        }
        let parts = parts.iter().rev().take(PARTS);
        Some(
            parts
                .map(|part| self.text(*part).trim_start_matches("r#"))
                .collect(),
        )
    }

    /// The names of a path with the import that brought its first one in.
    pub(super) fn resolved(&self, node: Node<'t>) -> Option<Vec<&'s str>> {
        let path = self.names(node)?;
        let first = self.names.brought.get(path.first()?);
        Some(match first {
            Some(import) => [import.as_slice(), &path[1..]].concat(),
            None => path,
        })
    }

    fn used(&mut self, path: &[&str], line: usize, scope: usize) {
        if path.first().is_some_and(|name| foreign(name)) {
            // The start of a path is enough, and many can share a long one.
            let mut length = 0;
            let parts = path.iter().take_while(|part| {
                length += part.len();
                length <= PATH
            });
            let name = parts.copied().collect::<Vec<_>>().join("::");
            if self.names.seen.insert((name.clone(), scope)) {
                self.found.crates.push(Named { name, line, scope });
            }
        }
    }

    /// `a::b::C` anywhere in the code.
    pub(super) fn path(&mut self, node: Node<'t>, scope: usize) {
        let (from, to) = self.names.last;
        if node.start_byte() == from && node.end_byte() <= to {
            return;
        }
        self.names.last = (node.start_byte(), node.end_byte());
        if let Some(path) = self.names(node) {
            self.used(&path, node.start_position().row + 1, scope);
        }
    }

    /// The paths in the tokens of an attribute. A name alone can be anything.
    pub(super) fn tokens(&mut self, tree: Node<'t>, scope: usize) {
        let children: Vec<_> = tree.children(&mut tree.walk()).collect();
        let line = tree.start_position().row + 1;
        let mut path: Vec<&str> = Vec::new();
        let mut joined = false;
        for node in children {
            match node.kind() {
                "::" => joined = true,
                "identifier" if joined => {
                    // Nothing in front means that this is a part of another.
                    if !path.is_empty() && path.len() < PARTS {
                        path.push(self.text(node));
                    }
                    joined = false;
                }
                kind => {
                    if path.len() > 1 {
                        self.used(&path, line, scope);
                    }
                    path.clear();
                    path.extend((kind == "identifier").then(|| self.text(node)));
                    joined = false;
                }
            }
        }
    }

    /// `use a::{b, c as d}` names one or more crates and brings names in.
    /// Nobody outside can use a name that is not public, so `shown` tells
    /// whether all names of another module matter.
    pub(super) fn import(&mut self, argument: Node<'t>, scope: usize, declares: bool, shown: bool) {
        let mut open = vec![(argument, Vec::new())];
        for _ in 0..IMPORTS {
            let Some((node, mut path)) = open.pop() else {
                return;
            };
            let line = node.start_position().row + 1;
            let prefix = match node.kind() {
                "use_list" => None,
                "scoped_use_list" | "use_as_clause" => node.child_by_field_name("path"),
                "use_wildcard" => node.named_child(0),
                _ => Some(node),
            };
            if let Some(prefix) = prefix {
                let Some(names) = self.names(prefix) else {
                    continue;
                };
                path.extend(names);
            }
            if path.len() > PARTS {
                continue;
            }
            match node.kind() {
                "use_list" => {
                    let mut cursor = node.walk();
                    let inside = node.named_children(&mut cursor);
                    open.extend(
                        inside
                            .filter(|node| !node.is_extra())
                            .map(|node| (node, path.clone())),
                    );
                }
                "scoped_use_list" => {
                    open.extend(node.child_by_field_name("list").map(|list| (list, path)));
                }
                "use_wildcard" => {
                    self.used(&path, line, scope);
                    if declares && shown {
                        self.declared("", scope);
                    }
                }
                kind => {
                    if path.last() == Some(&"self") {
                        path.pop();
                    }
                    self.used(&path, line, scope);
                    let alias = node.child_by_field_name("alias");
                    let name = match alias.filter(|_| kind == "use_as_clause") {
                        Some(alias) => Some(self.text(alias)),
                        None => path.last().copied(),
                    };
                    if let Some(name) = name {
                        if declares {
                            self.declared(name, scope);
                        }
                        self.names.brought.insert(name, path);
                    }
                }
            }
        }
    }

    /// A name in the current module. An empty one can stand for any.
    fn declared(&mut self, name: &'s str, scope: usize) {
        self.names.declared.push((name, self.at().module, scope));
    }

    /// A macro that other crates can call. It is in the first module.
    pub(super) fn exported(&mut self, node: Node<'t>, attributes: &[Node<'t>], scope: usize) {
        let mut names = attributes.iter().map(|item| self.text(*item));
        if let Some(name) = node.child_by_field_name("name")
            && names.any(|text| text.contains("macro_export"))
        {
            self.found.exported.push(Declared {
                name: self.text(name).to_owned(),
                within: 0,
                scope,
            });
        }
    }

    /// Note what an item adds to its module.
    pub(super) fn declare(&mut self, node: Node<'t>, scope: usize) {
        match node.kind() {
            "function_item" | "struct_item" | "enum_item" | "union_item" | "trait_item"
            | "type_item" | "const_item" | "static_item" | "mod_item" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.declared(self.text(name).trim_start_matches("r#"), scope);
                }
            }
            "extern_crate_declaration" => {
                let name = node.child_by_field_name("alias");
                if let Some(name) = name.or_else(|| node.child_by_field_name("name")) {
                    self.declared(self.text(name), scope);
                }
            }
            // These can bring in names that nobody sees here.
            "macro_invocation" | "expression_statement" if !only_checks(self.text(node)) => {
                self.declared("", scope);
            }
            "foreign_mod_item" => self.declared("", scope),
            _ => {}
        }
    }
}
