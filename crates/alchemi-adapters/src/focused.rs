//! Recognize focused calls without loading a test runner or resolving project modules.
use super::{HashMap, Node, above, callee, visit};
use alchemi_core::Config;
use alchemi_graph::imports::test_candidate;
use std::cell::OnceCell;

const JEST: &str = "@jest/globals";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Binding {
    Test,
    Suite,
    Focused,
    Namespace,
    Local,
}

fn exported(name: &str) -> Binding {
    match name {
        "test" | "it" => Binding::Test,
        "describe" => Binding::Suite,
        "fit" | "fdescribe" => Binding::Focused,
        _ => Binding::Local,
    }
}

pub(super) fn function(node: Node) -> bool {
    matches!(
        node.kind(),
        "function_declaration"
            | "function_expression"
            | "generator_function_declaration"
            | "generator_function"
            | "arrow_function"
            | "method_definition"
    )
}

fn scope<'t>(root: Node<'t>, node: Node<'t>, hoisted: bool) -> Node<'t> {
    above(root, node)
        .find(|n| {
            n.kind() == "program"
                || function(*n)
                || (!hoisted
                    && matches!(
                        n.kind(),
                        "statement_block"
                            | "catch_clause"
                            | "for_statement"
                            | "for_in_statement"
                            | "switch_body"
                            | "class_body"
                    ))
        })
        .unwrap_or(node)
}

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn literal<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let raw = text(node, source);
    (node.kind() == "string").then_some(())?;
    raw.get(1..raw.len().checked_sub(1)?)
}

fn jest_require(node: Node, source: &str) -> Option<()> {
    let call = node.child_by_field_name("value")?;
    if call.kind() != "call_expression" || text(callee(call)?, source) != "require" {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    let mut items = args.named_children(&mut cursor).filter(|n| !n.is_extra());
    (literal(items.next()?, source)? == JEST && items.next().is_none()).then_some(())
}

/// What each name means in each scope that declares it.
struct Names<'a> {
    root: Node<'a>,
    source: &'a str,
    names: HashMap<&'a str, HashMap<usize, Binding>>,
}

impl<'a> Names<'a> {
    fn collect(root: Node<'a>, source: &'a str) -> Self {
        let mut table = Self {
            root,
            source,
            names: HashMap::new(),
        };
        let mut requires = Vec::new();
        // Collect before matching so declarations after a call also shadow globals.
        visit(root, |node| {
            if node.kind() == "variable_declarator" && jest_require(node, source).is_some() {
                requires.push(node);
            } else {
                table.declaration(node);
            }
        });
        for node in requires {
            if let Some(name) = node.child_by_field_name("name") {
                let variable = node
                    .parent()
                    .is_some_and(|p| p.kind() == "variable_declaration");
                let trusted = node
                    .parent()
                    .and_then(|p| p.child_by_field_name("kind"))
                    .is_some_and(|k| k.kind() == "const")
                    && table.lookup(node, "require").is_none();
                table.pattern(scope(root, node, variable), name, trusted);
            }
        }
        table
    }

    fn bind(&mut self, owner: Node, name: Node, binding: Binding) {
        self.names
            .entry(text(name, self.source))
            .or_default()
            .entry(owner.id())
            .and_modify(|b| *b = Binding::Local)
            .or_insert(binding);
    }

    // Only the first level of a direct require() can introduce Jest exports.
    // Descend other patterns solely to record shadows. Never visit default values.
    fn pattern(&mut self, owner: Node, root: Node, jest: bool) {
        let local = Binding::Local;
        let mut stack = vec![(root, if jest { Binding::Namespace } else { local })];
        while let Some((n, binding)) = stack.pop() {
            match n.kind() {
                "identifier" | "shorthand_property_identifier_pattern" => {
                    self.bind(owner, n, binding)
                }
                "object_pattern" | "array_pattern" | "formal_parameters" | "rest_pattern" => {
                    for item in n.named_children(&mut n.walk()) {
                        let mut kind = local;
                        if jest && n == root && n.kind() == "object_pattern" {
                            if item.kind() == "shorthand_property_identifier_pattern" {
                                kind = exported(text(item, self.source));
                            } else if item.kind() == "pair_pattern"
                                && let Some(key) = item.child_by_field_name("key")
                            {
                                kind = exported(text(key, self.source));
                            }
                        }
                        stack.push((item, kind));
                    }
                }
                "pair_pattern" => {
                    if let Some(value) = n.child_by_field_name("value") {
                        stack.push((value, binding));
                    }
                }
                "assignment_pattern"
                | "object_assignment_pattern"
                | "required_parameter"
                | "optional_parameter" => {
                    if let Some(name) = n
                        .child_by_field_name("left")
                        .or_else(|| n.child_by_field_name("pattern"))
                        .or_else(|| n.child_by_field_name("name"))
                    {
                        stack.push((name, local));
                    }
                }
                _ => {}
            }
        }
    }

    fn declaration(&mut self, n: Node<'a>) -> Option<()> {
        let root = self.root;
        let owner = |hoist| scope(root, n, hoist);
        match n.kind() {
            "import_statement" => {
                let module = literal(n.child_by_field_name("source")?, self.source)?;
                let jest = module == JEST && n.child(1)?.kind() != "type";
                let scope = owner(false);
                visit(n, |part| {
                    let Some(parent) = part.parent() else { return };
                    if part.kind() != "identifier" {
                        return;
                    }
                    let binding = match parent.kind() {
                        "namespace_import" if jest => Binding::Namespace,
                        "namespace_import" | "import_clause" => Binding::Local,
                        "import_specifier" => {
                            if parent
                                .child_by_field_name("alias")
                                .is_some_and(|a| a != part)
                            {
                                return;
                            }
                            let Some(name) = parent.child_by_field_name("name") else {
                                return;
                            };
                            let original = text(name, self.source);
                            if jest && parent.child(0).is_some_and(|c| c.kind() != "type") {
                                exported(original)
                            } else {
                                Binding::Local
                            }
                        }
                        _ => return,
                    };
                    self.bind(scope, part, binding);
                });
            }
            "variable_declarator" => {
                let hoist = n.parent()?.kind() == "variable_declaration";
                self.pattern(owner(hoist), n.child_by_field_name("name")?, false);
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "function_signature" => {
                self.bind(owner(false), n.child_by_field_name("name")?, Binding::Local)
            }
            "function_expression" | "generator_function" | "class" => {
                self.bind(n, n.child_by_field_name("name")?, Binding::Local)
            }
            "formal_parameters" => self.pattern(n.parent()?, n, false),
            "arrow_function" | "catch_clause" => {
                self.pattern(n, n.child_by_field_name("parameter")?, false)
            }
            "for_in_statement" => {
                let kind = n.child_by_field_name("kind")?;
                let scope = if kind.kind() == "var" { owner(true) } else { n };
                self.pattern(scope, n.child_by_field_name("left")?, false);
            }
            _ => {}
        }
        Some(())
    }

    fn lookup(&self, n: Node<'a>, name: &str) -> Option<Binding> {
        let bindings = self.names.get(name)?;
        above(self.root, n).find_map(|p| bindings.get(&p.id()).copied())
    }
}

pub(super) struct Bindings<'a> {
    root: Node<'a>,
    source: &'a str,
    names: OnceCell<Names<'a>>,
    /// Without this module no other name can mean a focused test.
    jest: bool,
    test_file: bool,
    config: &'a Config,
}

impl<'a> Bindings<'a> {
    pub fn new(root: Node<'a>, file: &str, source: &'a str, config: &'a Config) -> Option<Self> {
        let marker = ["only", "fit", "fdescribe"]
            .iter()
            .any(|token| source.contains(token));
        if !marker && config.jest_globals.is_empty() {
            return None;
        }
        let test_file = test_candidate(file);
        let shorthand = test_file
            && config
                .jest_globals
                .values()
                .any(|name| exported(name) == Binding::Focused);
        if !marker && !shorthand {
            return None;
        }
        Some(Self {
            root,
            source,
            names: OnceCell::new(),
            jest: source.contains(JEST),
            test_file,
            config,
        })
    }

    // Built on first use, since few files have a call that needs it.
    fn names(&self) -> &Names<'a> {
        self.names
            .get_or_init(|| Names::collect(self.root, self.source))
    }

    /// Can a plain call of this name be a focused test in any scope?
    fn focuses(&self, name: &str) -> bool {
        let focused = |name: &str| exported(name) == Binding::Focused;
        let bound = |names: &Names| {
            let scopes = names.names.get(name);
            scopes.is_some_and(|scopes| scopes.values().any(|b| *b == Binding::Focused))
        };
        focused(name)
            || self
                .config
                .jest_globals
                .get(name)
                .is_some_and(|name| focused(name))
            || (self.jest && bound(self.names()))
    }

    pub fn focused(&self, mut target: Node) -> Option<()> {
        // An each table becomes a test only when the returned function is called.
        // Match the outer invocation once for both ordinary and tagged tables.
        let table = target.kind() == "call_expression";
        if table {
            target = callee(target)?;
        }
        // At most namespace.test.concurrent.only.each after the root.
        let mut parts = [""; 4];
        let mut start = parts.len();
        while matches!(target.kind(), "member_expression" | "subscript_expression") {
            start = start.checked_sub(1)?;
            parts[start] = if target.kind() == "member_expression" {
                text(target.child_by_field_name("property")?, self.source)
            } else {
                literal(target.child_by_field_name("index")?, self.source)?
            };
            target = target.child_by_field_name("object")?;
        }
        if target.kind() != "identifier" {
            return None;
        }
        let name = text(target, self.source);
        let mut path = &parts[start..];
        if table {
            path = path.strip_suffix(&["each"])?;
        }
        // Finding the scope of a name climbs the tree. Skip each call that no
        // meaning of the name can turn into one of the matches below.
        let possible = match path.last() {
            Some(last) => matches!(*last, "only" | "fit" | "fdescribe"),
            None => self.focuses(name),
        };
        if !possible {
            return None;
        }
        let binding = match self.names().lookup(target, name) {
            Some(Binding::Namespace) => {
                let (head, rest) = path.split_first()?;
                path = rest;
                exported(head)
            }
            Some(binding) => binding,
            None if self.test_file => exported(
                self.config
                    .jest_globals
                    .get(name)
                    .map_or(name, String::as_str),
            ),
            None if matches!(name, "fit" | "fdescribe") => return None,
            None => exported(name),
        };
        match (binding, path) {
            (Binding::Focused, [])
            | (Binding::Suite | Binding::Test, ["only"])
            | (Binding::Test, ["concurrent", "only"]) => Some(()),
            _ => None,
        }
    }
}
