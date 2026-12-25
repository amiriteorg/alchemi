//! One pass over a Rust file. It notes under which conditions a build has each
//! part and what the code shows about its crate. It never expands a macro.
mod conditions;
mod errors;
mod names;
mod reasons;

use crate::rust_syntax::Hidden;
use alchemi_graph::cargo::{Module, Scope, Source, When};
use std::collections::BTreeSet;
use tree_sitter::Node;

/// What surrounds the code that the walk is at.
#[derive(Clone, Copy)]
struct Frame {
    /// The depth of the node that this began with.
    depth: usize,
    /// Its conditions, as an index into the scopes of the file.
    scope: usize,
    /// The innermost function with a name.
    function: Option<usize>,
    /// Whether an error can leave that function from here.
    leaves: bool,
    /// The innermost module of this file, and the depth of its items.
    module: usize,
    items: usize,
}

struct Function<'s> {
    name: &'s str,
    /// Other packages can call it.
    public: bool,
    /// It can give an error back.
    result: bool,
    /// Its documentation says when it panics,
    panics: bool,
    /// or that what it does can fail and nobody has to know.
    tries: bool,
    /// The caller has to promise something.
    promise: bool,
}

struct Reader<'t, 's> {
    source: &'s str,
    found: Source,
    frames: Vec<Frame>,
    functions: Vec<Function<'s>>,
    /// Attributes that wait for the item after them.
    waiting: Vec<Node<'t>>,
    /// The attributes up to this byte were read ahead.
    read: usize,
    /// Conditions that the tree does not show, for the code still to come.
    hidden: &'s [Hidden],
    names: names::Names<'s>,
    reasons: reasons::Reasons,
    /// The names of texts that a function has from the program itself.
    own: BTreeSet<(Option<usize>, &'s str)>,
    /// The depth of each block around the walk, and whether an error comes next
    /// there. `None` for a function.
    ends: Vec<(usize, Option<bool>)>,
}

/// Whether a script can turn on a feature that no manifest declares. It prints
/// the name of each condition. One that it puts together can be anything.
fn turns_on(source: &str) -> bool {
    let word = |c: char| c.is_ascii_alphabetic() || c == '_';
    let names = |(at, start): (usize, &str)| {
        let name = &source[at + start.len()..];
        name.starts_with("feature") || !name.starts_with(word)
    };
    source.match_indices("rustc-cfg=").any(names)
        || source.contains("rustc-check-cfg") && source.contains("cfg(feature")
}

/// What a file shows about its crate.
pub(crate) fn read(root: Node, source: &str, hidden: &[Hidden]) -> Source {
    let whole = Frame {
        depth: 0,
        scope: 0,
        function: None,
        leaves: false,
        module: 0,
        items: 1,
    };
    let always = Scope {
        parent: 0,
        when: Some(When::ALWAYS),
    };
    let mut reader = Reader {
        source,
        found: Source {
            scopes: vec![always],
            inline: vec![Module::default()],
            script: turns_on(source),
            ..Source::default()
        },
        frames: vec![whole],
        functions: Vec::new(),
        waiting: Vec::new(),
        read: 0,
        hidden,
        names: Default::default(),
        reasons: Default::default(),
        own: BTreeSet::new(),
        ends: Vec::new(),
    };
    reader.walk(root);
    let Reader {
        mut found,
        names,
        reasons,
        ..
    } = reader;
    names.finish(&mut found);
    reasons.finish(&mut found);
    found
}

impl<'t, 's> Reader<'t, 's> {
    fn text(&self, node: Node) -> &'s str {
        &self.source[node.byte_range()]
    }

    fn at(&self) -> &Frame {
        self.frames.last().expect("the file")
    }

    fn function(&self) -> Option<&Function<'s>> {
        self.at().function.map(|at| &self.functions[at])
    }

    fn walk(&mut self, root: Node<'t>) {
        let mut cursor = root.walk();
        let mut depth = 0;
        loop {
            let node = cursor.node();
            while self.frames.len() > 1 && self.at().depth >= depth {
                self.frames.pop();
            }
            while self.ends.last().is_some_and(|(at, _)| *at >= depth) {
                self.ends.pop();
            }
            self.reasons.at(node, depth);
            if self.visit(node, depth) && cursor.goto_first_child() {
                depth += 1;
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return;
                }
                depth -= 1;
            }
        }
    }

    /// Note what a node shows. Whether the nodes inside of it count too.
    fn visit(&mut self, node: Node<'t>, depth: usize) -> bool {
        let kind = node.kind();
        match kind {
            "line_comment" | "block_comment" => {
                self.reasons.note(node, self.source);
                return false;
            }
            "attribute_item" => {
                self.reasons.note(node, self.source);
                if node.start_byte() >= self.read {
                    self.waiting.push(node);
                }
                return false;
            }
            "inner_attribute_item" => {
                let scope = self.narrowed(node, self.at().scope);
                self.frames.last_mut().expect("the file").scope = scope;
                return false;
            }
            // An attribute in front of these is about what comes next.
            "visibility_modifier" => return false,
            _ if !node.is_named() => return false,
            _ => {}
        }
        let attributes = self.attributes(node);
        self.enter(node, depth, &attributes);
        let scope = self.at().scope;
        if depth == self.at().items {
            self.declare(node, scope);
        }
        match kind {
            "macro_definition" => self.exported(node, &attributes, scope),
            "use_declaration" => {
                if let Some(argument) = node.child_by_field_name("argument") {
                    let shown = self.text(node).starts_with("pub ");
                    self.import(argument, scope, depth == self.at().items, shown);
                }
                return false;
            }
            "extern_crate_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.path(name, scope);
                }
                return false;
            }
            "scoped_identifier" | "scoped_type_identifier" => self.path(node, scope),
            "macro_invocation" => self.called(node, scope),
            "call_expression"
            | "match_expression"
            | "let_declaration"
            | "expression_statement"
            | "if_expression" => self.errors(node, scope),
            "block" => {
                let (at, around) = self.ends.last().copied().unwrap_or_default();
                // The end of a whole function says little about one step in it.
                let whole = around.is_none() && at + 1 == depth;
                let own = if whole { None } else { self.fails(node) };
                self.ends.push((depth, own.or(Some(around == Some(true)))));
            }
            "function_item" | "closure_expression" | "async_block" => {
                self.ends.push((depth, None));
            }
            "unsafe_block" | "impl_item" => self.promises(node, scope),
            "trait_item" if node.child_by_field_name("name").is_some() => {
                let words = self.text(node).split_whitespace();
                if words
                    .take_while(|word| *word != "trait")
                    .any(|word| word == "unsafe")
                {
                    self.promises(node, scope);
                }
            }
            _ => {}
        }
        true
    }

    /// The attributes of a node. Some kinds have them inside, and before all
    /// others they are nodes of their own.
    fn attributes(&mut self, node: Node<'t>) -> Vec<Node<'t>> {
        let mut found = std::mem::take(&mut self.waiting);
        if matches!(node.kind(), "match_arm" | "field_initializer") {
            let mut cursor = node.walk();
            let inside = node.children(&mut cursor);
            found.extend(inside.take_while(|node| node.kind() == "attribute_item"));
            self.read = found.last().map_or(self.read, Node::end_byte);
        }
        found
    }

    /// The conditions of a node that the tree does not show.
    fn hidden(&mut self, node: Node) -> &'s [Hidden] {
        let here = |one: &&Hidden| one.from <= node.start_byte();
        let count = self.hidden.iter().take_while(here).count();
        let (found, rest) = self.hidden.split_at(count);
        self.hidden = rest;
        found
    }

    /// Open a frame if a node changes what surrounds the code in it.
    fn enter(&mut self, node: Node<'t>, depth: usize, attributes: &[Node<'t>]) {
        let mut frame = *self.at();
        let hidden = self.hidden(node);
        let mut changed = !attributes.is_empty() || !hidden.is_empty();
        frame.scope = self.conditions(attributes, frame.scope);
        for one in hidden {
            let when = &self.source[one.when.clone()];
            frame.scope = self.condition(when, one.line, frame.scope);
        }
        if matches!(
            node.kind(),
            "function_item" | "impl_item" | "mod_item" | "trait_item"
        ) {
            frame.scope = self.rewritten(attributes, frame.scope);
        }
        match node.kind() {
            "mod_item" => {
                changed = true;
                if depth == frame.items {
                    self.declare(node, frame.scope);
                }
                self.module(node, attributes, &mut frame);
                frame.items = depth + 2;
            }
            "function_item" => {
                changed = true;
                let function = self.signature(node);
                if function.promise {
                    self.promises(node, frame.scope);
                }
                frame.function = Some(self.functions.len());
                frame.leaves = true;
                self.functions.push(function);
            }
            // An error inside of these does not leave the function.
            "closure_expression" => {
                let body = node.child_by_field_name("body");
                if body.is_none_or(|body| body.kind() == "block") {
                    changed = true;
                    frame.leaves = false;
                }
            }
            "async_block" => {
                changed = true;
                frame.leaves = false;
            }
            "const_item" | "static_item" => {
                changed = true;
                frame.function = None;
                frame.leaves = false;
            }
            _ => {}
        }
        if changed {
            frame.depth = depth;
            self.frames.push(frame);
        }
    }

    fn signature(&self, node: Node<'t>) -> Function<'s> {
        let name = node.child_by_field_name("name");
        let gives = node.child_by_field_name("return_type");
        let base = gives.map(|node| match node.kind() {
            "generic_type" => node.child_by_field_name("type").unwrap_or(node),
            _ => node,
        });
        let base = base.map_or("", |node| self.text(node));
        let mut cursor = node.walk();
        let (mut public, mut promise) = (false, false);
        for word in node.children(&mut cursor) {
            match word.kind() {
                "visibility_modifier" => public = self.text(word) == "pub",
                "function_modifiers" => promise |= self.text(word).contains("unsafe"),
                _ => {}
            }
        }
        let above = self.reasons.above(node, self.source);
        Function {
            name: name.map_or("", |node| short(self.text(node))),
            public,
            result: base.ends_with("Result") && !base.ends_with("fmt::Result"),
            panics: above.is_some_and(|run| run.panics),
            tries: above.is_some_and(|run| run.tries),
            promise,
        }
    }
}

/// The start of a name that no report should repeat as a whole.
fn short(name: &str) -> &str {
    let end = name.char_indices().nth(80).map_or(name.len(), |(at, _)| at);
    &name[..end]
}
