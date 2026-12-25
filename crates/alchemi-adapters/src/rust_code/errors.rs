//! Errors from outside of the program that end it or that nobody sees.
use super::{
    Reader,
    reasons::{About, ignores},
};
use alchemi_graph::cargo::{Doubt, Rule};
use tree_sitter::Node;

/// Longer than any chain of calls that somebody wrote.
const CHAIN: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Read,
    Parse,
    Write,
    Other,
}

/// Files, programs, sockets and texts can be wrong at any time.
fn act(kind: &str, name: &str) -> Option<Act> {
    Some(match (kind, name) {
        (
            "fs",
            "read" | "read_to_string" | "read_dir" | "read_link" | "metadata" | "symlink_metadata"
            | "canonicalize",
        )
        | ("File" | "OpenOptions", "open")
        | ("TcpListener" | "UnixListener" | "UdpSocket", "bind")
        | ("TcpStream" | "UnixStream", "connect")
        | ("Command", "output" | "status" | "spawn")
        | ("env", "current_dir") => Act::Read,
        (
            "serde_json" | "toml" | "serde_yaml" | "ron",
            "from_str" | "from_slice" | "from_reader",
        ) => Act::Parse,
        ("fs", "write" | "copy" | "rename" | "hard_link" | "set_permissions")
        | ("File", "create" | "create_new") => Act::Write,
        // Something else fails after the first, and nothing after the others.
        (
            "fs",
            "create_dir" | "create_dir_all" | "remove_file" | "remove_dir" | "remove_dir_all",
        ) => Act::Other,
        _ => return None,
    })
}

/// Whether the name of a function says that something can go wrong in it, such
/// as "best_effort_copy" or "read_or_panic".
fn expects(name: &str) -> bool {
    ["effort", "panic", "unwrap"]
        .iter()
        .any(|word| name.contains(word))
        || ignores(name)
}

struct Outside {
    /// Such as "fs::write".
    name: String,
    act: Act,
    /// Some code gets to see the error.
    seen: bool,
}

impl<'t, 's> Reader<'t, 's> {
    /// The method of a call, with what it is called on.
    fn method(&self, call: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
        let field = call.child_by_field_name("function")?;
        let name = field.child_by_field_name("field")?;
        Some((field.child_by_field_name("value")?, name))
    }

    /// The outside operation whose result this expression is.
    fn outside(&self, mut node: Node<'t>) -> Option<Outside> {
        // What a chain does with the program or the file that it sets up.
        let mut does = None;
        let mut seen = false;
        for _ in 0..CHAIN {
            match node.kind() {
                "await_expression" | "parenthesized_expression" => node = node.named_child(0)?,
                "call_expression" => {
                    if let Some((value, name)) = self.method(node) {
                        match self.text(name) {
                            name @ ("output" | "status" | "spawn" | "open") => does = Some(name),
                            // Only a running program has this.
                            "wait_with_output" => {
                                return Some(Outside {
                                    name: "Child::wait_with_output".into(),
                                    act: Act::Read,
                                    seen,
                                });
                            }
                            "map_err" => seen = true,
                            "context" | "with_context" => {}
                            // One more setting.
                            _ => {
                                does?;
                            }
                        }
                        node = value;
                        continue;
                    }
                    let path = self.resolved(node.child_by_field_name("function")?)?;
                    let [.., kind, name] = path.as_slice() else {
                        return None;
                    };
                    let name = does.unwrap_or(name);
                    let act = act(kind, name)?;
                    let text = || self.argument(node).is_some_and(|text| self.own(text));
                    return (act != Act::Parse || !text()).then(|| Outside {
                        name: format!("{kind}::{name}"),
                        act,
                        seen,
                    });
                }
                _ => return None,
            }
        }
        None
    }

    fn argument(&self, call: Node<'t>) -> Option<Node<'t>> {
        call.child_by_field_name("arguments")?.named_child(0)
    }

    /// Whether a text is a part of the program, or the program itself made it.
    fn own(&self, node: Node<'t>) -> bool {
        let mut at = Some(node);
        for _ in 0..CHAIN {
            let Some(node) = at else {
                return false;
            };
            at = match node.kind() {
                "string_literal" | "raw_string_literal" | "macro_invocation" => return true,
                "reference_expression" => node.child_by_field_name("value"),
                "try_expression" => node.named_child(0),
                "call_expression" => match self.method(node) {
                    Some((value, _)) => Some(value),
                    None => {
                        let function = node.child_by_field_name("function");
                        let path = function.and_then(|name| self.resolved(name));
                        match path.as_deref() {
                            Some([.., "serde_json" | "toml" | "serde_yaml" | "ron", name])
                                if name.starts_with("to_") =>
                            {
                                return true;
                            }
                            Some([.., name]) if name.starts_with("from_utf8") => {
                                self.argument(node)
                            }
                            _ => None,
                        }
                    }
                },
                "identifier" | "scoped_identifier" => {
                    let name = self.text(node);
                    let last = name.rsplit("::").next().unwrap_or("");
                    // Only a constant has such a name.
                    return !last.contains(char::is_lowercase)
                        || self.own.contains(&(self.at().function, name));
                }
                _ => None,
            };
        }
        false
    }

    /// Whether code only ends the program, such as `panic!("{e}")`.
    fn panics(&self, mut node: Node<'t>) -> bool {
        for _ in 0..4 {
            let inner = match node.kind() {
                "macro_invocation" => {
                    let name = node.child_by_field_name("macro");
                    return name.is_some_and(|name| self.text(name) == "panic");
                }
                "block" | "expression_statement" => node.named_child(0),
                _ => None,
            };
            let Some(inner) = inner else {
                return false;
            };
            node = inner;
        }
        false
    }

    /// Whether code does nothing at all and has no comment.
    fn empty(&self, node: Node<'t>) -> bool {
        node.kind() == "unit_expression" || node.kind() == "block" && node.named_child_count() == 0
    }

    pub(super) fn errors(&mut self, node: Node<'t>, scope: usize) {
        if node.kind() == "let_declaration" {
            self.named(node);
        }
        self.ending(node, scope);
        self.dropping(node, scope);
    }

    /// Remember a name that a function gives to a text of its own.
    fn named(&mut self, node: Node<'t>) -> Option<()> {
        let name = node.child_by_field_name("pattern")?;
        if name.kind() == "identifier" {
            let changes = node.named_child(0)?.kind() == "mutable_specifier";
            let value = node.child_by_field_name("value")?;
            let key = (self.at().function, self.text(name));
            if !changes && self.own(value) {
                self.own.insert(key);
            } else {
                self.own.remove(&key);
            }
        }
        Some(())
    }

    /// An error that ends the program instead of leaving the function.
    fn ending(&mut self, node: Node<'t>, scope: usize) -> Option<()> {
        let (value, at, chosen) = match node.kind() {
            "call_expression" => {
                let (value, name) = self.method(node)?;
                let chosen = match self.text(name) {
                    "unwrap" | "expect" => false,
                    "unwrap_or_else" => {
                        let body = self.argument(node)?.child_by_field_name("body")?;
                        self.panics(body).then_some(true)?
                    }
                    _ => return None,
                };
                (value, name, chosen)
            }
            "match_expression" => {
                let arm = self.arm(node, |this, value| this.panics(value))?;
                (node.child_by_field_name("value")?, arm, true)
            }
            _ => return None,
        };
        let what = self.outside(value)?;
        let line = at.start_position().row + 1;
        let function = self.function()?;
        if !self.at().leaves || function.panics || expects(function.name) {
            return None;
        }
        // Whoever writes `panic!` has decided what an error does. A caller from
        // elsewhere still has to know.
        if chosen && !function.result && !function.public {
            return None;
        }
        let evidence = if function.result {
            format!(
                "{} returns a Result, but panics if {} fails.",
                function.name, what.name
            )
        } else {
            format!(
                "{} panics if {} fails, and nothing says so.",
                function.name, what.name
            )
        };
        let doubt = Doubt {
            rule: Rule::Panic,
            line,
            scope,
            library: !function.result,
            evidence,
        };
        let last = node.end_position().row;
        self.reasons.add(doubt, About::Failure, last);
        Some(())
    }

    /// The arm of a match for all errors, if its code is of some kind.
    fn arm(&self, node: Node<'t>, is: impl Fn(&Self, Node<'t>) -> bool) -> Option<Node<'t>> {
        let body = node.child_by_field_name("body")?;
        let mut cursor = body.walk();
        let mut arms = body.named_children(&mut cursor);
        arms.find(|arm| {
            let pattern = arm.child_by_field_name("pattern");
            // With a condition it is about one kind of error.
            let error = pattern.is_some_and(|node| {
                let some = node.child_by_field_name("condition").is_some();
                !some && self.text(node).starts_with("Err(")
            });
            let value = arm.child_by_field_name("value");
            error && value.is_some_and(|value| is(self, value))
        })
    }

    /// Whether a block ends with an error, so that somebody learns of it. `None`
    /// if what comes after the block goes on.
    pub(super) fn fails(&self, block: Node<'t>) -> Option<bool> {
        let mut cursor = block.walk();
        let inside = block.named_children(&mut cursor);
        let mut last = inside.filter(|node| !node.is_extra()).last()?;
        if last.kind() == "expression_statement" {
            last = last.named_child(0)?;
        }
        let value = match last.kind() {
            "return_expression" => last.named_child(0),
            "break_expression" | "continue_expression" => None,
            _ => Some(last),
        };
        let fails = value.is_some_and(|value| match value.child_by_field_name("macro") {
            Some(name) => self.text(name).rsplit("::").next() == Some("bail"),
            None => self.text(value).starts_with("Err("),
        });
        (fails || value != Some(last)).then_some(fails)
    }

    /// A failed write that nobody notices.
    fn dropping(&mut self, node: Node<'t>, scope: usize) -> Option<()> {
        let value = match node.kind() {
            "let_declaration" => {
                let pattern = node.child_by_field_name("pattern")?;
                (self.text(pattern) == "_").then_some(())?;
                node.child_by_field_name("value")?
            }
            "expression_statement" => {
                let inner = node.named_child(0)?;
                if inner.kind() == "assignment_expression" {
                    let left = inner.child_by_field_name("left")?;
                    (self.text(left) == "_").then_some(())?;
                    inner.child_by_field_name("right")?
                } else {
                    (inner.kind() == "call_expression").then_some(())?;
                    let (value, name) = self.method(inner)?;
                    (self.text(name) == "ok").then_some(())?;
                    value
                }
            }
            "if_expression" => {
                let test = node.child_by_field_name("condition")?;
                let then = node.child_by_field_name("consequence")?;
                (self.empty(then) && node.child_by_field_name("alternative").is_none())
                    .then_some(())?;
                // Only `let` has one.
                test.child_by_field_name("value")?
            }
            "match_expression" => {
                self.arm(node, |this, value| this.empty(value))?;
                node.child_by_field_name("value")?
            }
            _ => return None,
        };
        let what = self.outside(value)?;
        // Undoing a step after another error is all that somebody can do.
        let failing = self.ends.last().and_then(|(_, fails)| *fails);
        if what.act != Act::Write || what.seen || failing == Some(true) {
            return None;
        }
        let function = self.function();
        let place = function.map_or("This code", |one| one.name);
        if expects(place) || function.is_some_and(|one| one.tries) {
            return None;
        }
        let doubt = Doubt {
            rule: Rule::Dropped,
            line: node.start_position().row + 1,
            scope,
            library: false,
            evidence: format!("{place} goes on without a word if {} fails.", what.name),
        };
        let last = node.end_position().row;
        self.reasons.add(doubt, About::Failure, last);
        Some(())
    }
}
