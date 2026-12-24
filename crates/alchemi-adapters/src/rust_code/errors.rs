//! Errors from outside of the program that end it or that nobody sees.
use super::{Reader, reasons::About};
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
        | ("Command", "output" | "status" | "spawn") => Act::Read,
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
    ["effort", "ignor", "panic", "unwrap"]
        .iter()
        .any(|word| name.contains(word))
}

struct Outside {
    /// Such as "fs::write".
    name: String,
    act: Act,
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
        for _ in 0..CHAIN {
            match node.kind() {
                "await_expression" | "parenthesized_expression" => node = node.named_child(0)?,
                "call_expression" => {
                    if let Some((value, name)) = self.method(node) {
                        match self.text(name) {
                            name @ ("output" | "status" | "spawn" | "open") => does = Some(name),
                            "map_err" | "context" | "with_context" => {}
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
                    return (act != Act::Parse || !self.brought_along(node)).then(|| Outside {
                        name: format!("{kind}::{name}"),
                        act,
                    });
                }
                _ => return None,
            }
        }
        None
    }

    /// Whether the text that a call reads is a part of the program.
    fn brought_along(&self, call: Node<'t>) -> bool {
        let list = call.child_by_field_name("arguments");
        let mut at = list.and_then(|list| list.named_child(0));
        while let Some(node) = at {
            at = match node.kind() {
                "string_literal" | "raw_string_literal" | "macro_invocation" => return true,
                "reference_expression" => node.child_by_field_name("value"),
                "call_expression" => self.method(node).map(|(value, _)| value),
                // Only a constant has such a name.
                "identifier" | "scoped_identifier" => {
                    let name = self.text(node).rsplit("::").next().unwrap_or("");
                    return !name.contains(char::is_lowercase);
                }
                _ => None,
            };
        }
        false
    }

    fn named_macro(&self, node: Node<'t>) -> &'s str {
        let name = node.child_by_field_name("macro");
        name.map_or("", |name| self.text(name))
    }

    /// Whether code only ends the program, such as `panic!("{e}")`.
    fn ends(&self, mut node: Node<'t>) -> bool {
        for _ in 0..4 {
            match node.kind() {
                "macro_invocation" => return self.named_macro(node) == "panic",
                "block" | "expression_statement" => {
                    let Some(inner) = node.named_child(0) else {
                        return false;
                    };
                    node = inner;
                }
                _ => return false,
            }
        }
        false
    }

    /// Whether code does nothing at all and has no comment.
    fn empty(&self, node: Node<'t>) -> bool {
        node.kind() == "unit_expression" || node.kind() == "block" && node.named_child_count() == 0
    }

    pub(super) fn errors(&mut self, node: Node<'t>, scope: usize) {
        self.ending(node, scope);
        self.dropping(node, scope);
    }

    /// An error that ends the program instead of leaving the function.
    fn ending(&mut self, node: Node<'t>, scope: usize) -> Option<()> {
        let (what, line) = match node.kind() {
            "call_expression" => {
                let (value, name) = self.method(node)?;
                match self.text(name) {
                    "unwrap" | "expect" => {}
                    "unwrap_or_else" => {
                        let given = node.child_by_field_name("arguments")?.named_child(0)?;
                        let body = given.child_by_field_name("body")?;
                        self.ends(body).then_some(())?;
                    }
                    _ => return None,
                }
                (self.outside(value)?, name.start_position().row + 1)
            }
            "match_expression" => {
                let what = self.outside(node.child_by_field_name("value")?)?;
                let arm = self.arm(node, |this, value| this.ends(value))?;
                (what, arm.start_position().row + 1)
            }
            _ => return None,
        };
        let function = self.function()?;
        if !self.at().leaves || function.panics || expects(function.name) {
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

    /// The first arm for errors whose code is of some kind.
    fn arm(&self, node: Node<'t>, is: impl Fn(&Self, Node<'t>) -> bool) -> Option<Node<'t>> {
        let body = node.child_by_field_name("body")?;
        let mut cursor = body.walk();
        let mut arms = body.named_children(&mut cursor);
        arms.find(|arm| {
            let pattern = arm.child_by_field_name("pattern");
            let error = pattern.is_some_and(|node| self.text(node).starts_with("Err("));
            let value = arm.child_by_field_name("value");
            error && value.is_some_and(|value| is(self, value))
        })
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
                let call = node.named_child(0)?;
                (call.kind() == "call_expression").then_some(())?;
                let (value, name) = self.method(call)?;
                (self.text(name) == "ok").then_some(())?;
                value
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
        let what = self.outside(value).filter(|what| what.act == Act::Write)?;
        let place = self.function().map_or("This code", |one| one.name);
        if expects(place) {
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
