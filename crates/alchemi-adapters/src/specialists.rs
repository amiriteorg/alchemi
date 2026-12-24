//! Ephemeral syntax annotations for cross-file checks. No snippets enter the graph.
use super::{
    index::{Imports, Indexer, definition},
    policy,
};
use alchemi_core::Config;
use alchemi_graph::{Call, Facts};
use anyhow::Result;
use tree_sitter::Node;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Loop,
    Io,
    Forward,
    MainActor,
    Sleep,
    Guard,
}

pub struct Mark {
    pub kind: Kind,
    pub call: usize,
    pub owner: String,
    pub definition: usize,
}

fn enclosing(mut n: Node) -> Option<(Node, bool)> {
    let mut repeated = false;
    for _ in 0..64 {
        let parent = n.parent()?;
        match parent.kind() {
            "function_definition" | "function_declaration" | "method_definition" => {
                return Some((parent, repeated));
            }
            "arrow_function" | "function_expression" => {
                let binding = parent.parent()?;
                return (binding.kind() == "variable_declarator").then_some((binding, repeated));
            }
            "lambda" | "lambda_literal" | "class_declaration" | "class_definition" => return None,
            "for_statement" | "for_in_statement" | "while_statement" | "do_statement" => {
                repeated |= parent.child_by_field_name("body") == Some(n);
            }
            _ => (),
        }
        n = parent;
    }
    None
}

fn only_child(n: Node) -> Option<Node> {
    let mut cursor = n.walk();
    let mut items = n.named_children(&mut cursor).filter(|c| !c.is_extra());
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

// One parameter, a single return and the identical argument. No defaults,
// conversions, decorators, async behavior, argument rearrangement or side effects.
fn forwards(owner: Node, n: Node, src: &str) -> Option<()> {
    if !matches!(owner.kind(), "function_declaration" | "function_definition")
        || owner.parent()?.kind() == "decorated_definition"
        || owner
            .children(&mut owner.walk())
            .any(|child| child.kind() == "async")
    {
        return None;
    }
    let body = owner.child_by_field_name("body")?;
    let ret = only_child(body)?;
    if ret.kind() != "return_statement" || only_child(ret)? != n {
        return None;
    }
    let param = only_child(owner.child_by_field_name("parameters")?)?;
    let param = if param.kind() == "required_parameter" {
        if param.child_by_field_name("value").is_some() {
            return None;
        }
        param.child_by_field_name("pattern")?
    } else {
        param
    };
    let arg = only_child(n.child_by_field_name("arguments")?)?;
    (param.kind() == "identifier"
        && arg.kind() == "identifier"
        && src[param.byte_range()] == src[arg.byte_range()])
    .then_some(())
}

fn on_main_actor(owner: Node, src: &str) -> bool {
    owner.named_children(&mut owner.walk()).any(|m| {
        m.kind() == "modifiers"
            && m.named_children(&mut m.walk())
                .any(|attr| attr.kind() == "attribute" && &src[attr.byte_range()] == "@MainActor")
    })
}

impl Indexer {
    pub fn inspect(
        &mut self,
        file: &str,
        src: &str,
        config: &Config,
        imports: Imports,
    ) -> Result<(Facts, Vec<Mark>)> {
        let mut marks = vec![];
        let swift = file.ends_with(".swift");
        let facts = self.observe(file, src, imports, |node, facts, route_index| {
            let scope = enclosing(node);
            let owner = scope.and_then(|(n, _)| {
                definition(n, src).map(|name| (name, n.start_position().row + 1))
            });
            if !swift
                && node.kind() == "call_expression"
                && let Some(route) = facts.routes.get(route_index)
                && let Some(handler) = &route.handler
                && policy::check(node, src, config).is_some_and(|rule| rule.id == policy::GUARD)
            {
                // A registration references its handler without calling it. Reuse
                // the same name resolution in this private, in-memory graph.
                let (owner, definition) = owner.unwrap_or_else(|| {
                    // route() restricts receiver and method to fixed names. Avoid
                    // copying any comments or whitespace between the two.
                    let receiver = super::callee(node)
                        .and_then(|f| f.child_by_field_name("object"))
                        .expect("validated route receiver");
                    let name = format!(
                        "{}.{}",
                        &src[receiver.byte_range()],
                        route.method.to_ascii_lowercase()
                    );
                    (name, route.line)
                });
                marks.push(Mark {
                    kind: Kind::Guard,
                    call: facts.calls.len(),
                    owner,
                    definition,
                });
                facts.calls.push(Call {
                    name: handler.clone(),
                    line: route.line,
                    direct: true,
                    swift_receiver: None,
                    caller: None,
                    target: None,
                });
                return;
            }
            let (Some((function, repeated)), Some((owner, definition))) = (scope, owner) else {
                return;
            };
            let index = facts.calls.len() - 1;
            let callee = if swift {
                node.named_child(0)
            } else {
                super::callee(node)
            };
            let name = callee.map(|n| &src[n.byte_range()]).unwrap_or("");
            let kind = if swift && name == "Thread.sleep" {
                Kind::Sleep
            } else if swift
                && (facts.calls[index].direct || facts.calls[index].swift_receiver.is_some())
                && on_main_actor(function, src)
            {
                Kind::MainActor
            } else if !swift
                && matches!(
                    name,
                    "fetch" | "db.query" | "cursor.execute" | "requests.get" | "requests.post"
                )
            {
                Kind::Io
            } else if !swift && repeated && facts.calls[index].direct {
                Kind::Loop
            } else if !swift && facts.calls[index].direct && forwards(function, node, src).is_some()
            {
                Kind::Forward
            } else {
                return;
            };
            marks.push(Mark {
                kind,
                call: index,
                owner,
                definition,
            });
        })?;
        Ok((facts, marks))
    }
}
