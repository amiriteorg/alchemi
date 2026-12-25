//! What decides whether a build has some code: its attributes and the modules
//! around it.
use super::{Frame, Reader};
use alchemi_graph::cargo::{Module, Named, Scope, When};
use tree_sitter::Node;

impl<'t, 's> Reader<'t, 's> {
    fn attribute(&self, item: Node<'t>) -> Option<Node<'t>> {
        let mut cursor = item.walk();
        let mut inside = item.named_children(&mut cursor);
        inside.find(|node| node.kind() == "attribute")
    }

    /// The name of an attribute, such as "tokio::test".
    fn attribute_name(&self, item: Node<'t>) -> &'s str {
        let name = self.attribute(item).and_then(|node| node.named_child(0));
        name.map_or("", |node| self.text(node))
    }

    fn scope(&mut self, parent: usize, when: Option<When>) -> usize {
        self.found.scopes.push(Scope { parent, when });
        self.found.scopes.len() - 1
    }

    fn asks(&mut self, when: &When, line: usize, scope: usize) {
        for name in when.features() {
            let name = name.to_owned();
            self.found.features.push(Named { name, line, scope });
        }
    }

    /// The scope of something with a condition in a scope.
    pub(super) fn condition(&mut self, text: &str, line: usize, scope: usize) -> usize {
        let when = When::read(text);
        if let Some(when) = &when {
            self.asks(when, line, scope);
        }
        self.scope(scope, when)
    }

    /// The scope of something with these attributes.
    pub(super) fn conditions(&mut self, attributes: &[Node<'t>], mut scope: usize) -> usize {
        // A condition also holds for the attributes in front of it.
        for first in [true, false] {
            for item in attributes {
                if (self.attribute_name(*item) == "cfg") == first {
                    scope = self.narrowed(*item, scope);
                }
            }
        }
        scope
    }

    /// The scope of code below an attribute macro, such as `#[server]`. Nobody
    /// knows which builds have the code that it writes instead.
    pub(super) fn rewritten(&mut self, attributes: &[Node<'t>], scope: usize) -> usize {
        let mut names = attributes.iter().map(|item| self.attribute_name(*item));
        if names.all(plain) {
            return scope;
        }
        self.scope(scope, None)
    }

    /// The scope of what an attribute is on.
    pub(super) fn narrowed(&mut self, item: Node<'t>, scope: usize) -> usize {
        let Some(attribute) = self.attribute(item) else {
            return scope;
        };
        let arguments = attribute.child_by_field_name("arguments");
        let line = item.start_position().row + 1;
        let inside = arguments.map_or("", |tree| {
            let text = self.text(tree);
            text.get(1..text.len().saturating_sub(1)).unwrap_or("")
        });
        match self.attribute_name(item) {
            "cfg" => self.condition(inside, line, scope),
            "cfg_attr" => {
                if let Some((when, _)) = When::first(inside) {
                    self.asks(&when, line, scope);
                    let inner = self.scope(scope, Some(when));
                    self.mentioned(arguments, inner);
                }
                scope
            }
            name if tests(name) => self.scope(scope, Some(When::test())),
            name => {
                if let Some(path) = attribute.named_child(0)
                    && name.contains("::")
                {
                    self.path(path, scope);
                }
                self.mentioned(arguments, scope);
                scope
            }
        }
    }

    /// The crates that some tokens name, at any depth. Another macro in them
    /// can give each name a new meaning.
    fn mentioned(&mut self, arguments: Option<Node<'t>>, scope: usize) {
        let mut open: Vec<_> = arguments.into_iter().collect();
        while let Some(tree) = open.pop() {
            self.tokens(tree, scope);
            let mut last = ["", ""];
            for node in tree.children(&mut tree.walk()) {
                let text = match node.kind() {
                    "token_tree" => {
                        if last[1] != "!" || expressions(last[0]) {
                            open.push(node);
                        }
                        ""
                    }
                    "identifier" | "!" => self.text(node),
                    _ => "",
                };
                last = [last[1], text];
            }
        }
    }

    /// Note a module and go on in it.
    pub(super) fn module(&mut self, node: Node<'t>, attributes: &[Node<'t>], frame: &mut Frame) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let mut path = None;
        for item in attributes {
            match self.attribute_name(*item) {
                "path" => {
                    let value = self.attribute(*item);
                    let value = value.and_then(|node| node.child_by_field_name("value"));
                    let value = value.map_or("", |node| self.text(node));
                    path = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                    // Nobody reads any other form of a string.
                    path = path.or(Some("?"));
                }
                // This depends on the build.
                "cfg_attr" if self.text(*item).contains("path") => path = Some("?"),
                _ => {}
            }
        }
        let module = Module {
            name: self.text(name).trim_start_matches("r#").to_owned(),
            within: frame.module,
            path: path.map(str::to_owned),
            scope: frame.scope,
        };
        if node.child_by_field_name("body").is_some() {
            self.found.inline.push(module);
            frame.module = self.found.inline.len() - 1;
        } else {
            self.found.modules.push(module);
        }
    }

    /// A macro that asks for a feature or refuses a build.
    pub(super) fn called(&mut self, node: Node<'t>, scope: usize) {
        let Some(name) = node.child_by_field_name("macro") else {
            return;
        };
        let name = self.text(name);
        let mut cursor = node.walk();
        let mut inside = node.named_children(&mut cursor);
        let tree = inside.find(|node| node.kind() == "token_tree");
        let name = name.rsplit("::").next().unwrap_or(name);
        if matches!(
            name,
            "panic" | "assert" | "assert_eq" | "assert_ne" | "bail"
        ) {
            let text = tree.map_or("", |tree| self.text(tree));
            let words = ["feature", "Feature", "FEATURE"];
            self.found.strict |= words.iter().any(|word| text.contains(word));
        }
        match name {
            "compile_error" => self.found.refused.push(scope),
            name if expressions(name) => self.mentioned(tree, scope),
            "cfg" => {
                let text = tree.map_or("", |tree| self.text(tree));
                let when = text
                    .get(1..text.len().saturating_sub(1))
                    .and_then(When::read);
                if let Some(when) = when {
                    self.asks(&when, node.start_position().row + 1, scope);
                }
            }
            _ => {}
        }
    }
}

/// Whether a macro of the standard library takes ordinary expressions.
fn expressions(name: &str) -> bool {
    let name = name.strip_prefix("debug_").unwrap_or(name);
    matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "dbg"
            | "eprint"
            | "eprintln"
            | "format"
            | "format_args"
            | "matches"
            | "panic"
            | "print"
            | "println"
            | "todo"
            | "unimplemented"
            | "unreachable"
            | "vec"
            | "write"
            | "writeln"
    )
}

/// Whether an attribute makes a function a test, such as `tokio::test`.
fn tests(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name);
    matches!(last, "test" | "bench" | "rstest" | "quickcheck")
        || last.starts_with("test_")
        || last.ends_with("_test")
}

/// Whether code stays as it is below an attribute. The compiler knows most of
/// these, and the others are common macros that only add something.
fn plain(name: &str) -> bool {
    let (tool, last) = name.rsplit_once("::").unwrap_or(("", name));
    matches!(tool, "clippy" | "diagnostic" | "rustfmt")
        || matches!(
            last,
            "allow"
                | "async_trait"
                | "automatically_derived"
                | "cfg"
                | "cfg_attr"
                | "cold"
                | "deny"
                | "deprecated"
                | "doc"
                | "expect"
                | "export_name"
                | "forbid"
                | "ignore"
                | "inline"
                | "instrument"
                | "link_name"
                | "link_section"
                | "macro_use"
                | "main"
                | "must_use"
                | "no_mangle"
                | "panic_handler"
                | "path"
                | "proc_macro"
                | "proc_macro_attribute"
                | "proc_macro_derive"
                | "should_panic"
                | "target_feature"
                | "track_caller"
                | "unsafe"
                | "used"
                | "warn"
                | "wasm_bindgen"
        )
}
