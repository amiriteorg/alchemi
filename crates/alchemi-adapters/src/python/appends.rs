//! A narrow collection pattern for review and opt-in test challenges.
use super::{Mutation, Node, PythonSyntax, Result};
use alchemi_core::audit::{Issue, Priority};
use anyhow::ensure;

fn only_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let mut children = node.named_children(&mut cursor).filter(|n| !n.is_extra());
    let first = children.next()?;
    children.next().is_none().then_some(first)
}

// Require a local literal list immediately before the loop. Never infer
// aliases, evaluate an attribute chain or cross into another function.
fn accumulator<'a>(call: Node<'a>, src: &str) -> Option<Node<'a>> {
    let method = call.child_by_field_name("function")?;
    let name = method.child_by_field_name("object")?;
    let attr = method.child_by_field_name("attribute")?;
    let args = call.child_by_field_name("arguments")?;
    let arg = only_child(args)?;
    let receiver = &src[name.byte_range()];
    let statement = call.parent()?;
    if call.kind() != "call"
        || args.kind() != "argument_list"
        || name.kind() != "identifier"
        || receiver.len() > 128
        || &src[attr.byte_range()] != "append"
        || method.start_position().row != method.end_position().row
        || statement.kind() != "expression_statement"
        || only_child(statement)? != call
        || matches!(
            arg.kind(),
            "keyword_argument" | "list_splat" | "dictionary_splat"
        )
    {
        return None;
    }
    let mut parent = statement.parent()?;
    for _ in 0..24 {
        match parent.kind() {
            "for_statement" => {
                let target = parent.child_by_field_name("left")?;
                let distinct =
                    |n: Node| n.kind() == "identifier" && &src[n.byte_range()] != receiver;
                let valid = match target.kind() {
                    "identifier" => distinct(target),
                    "pattern_list" | "tuple_pattern" => {
                        target.named_child_count() <= 16
                            && target.named_children(&mut target.walk()).all(distinct)
                    }
                    _ => false,
                };
                if !valid {
                    return None;
                }
                let body = parent.parent()?;
                if body.kind() == "block" && body.parent()?.kind() == "function_definition" {
                    let mut previous = parent.prev_named_sibling()?;
                    while previous.is_extra() {
                        previous = previous.prev_named_sibling()?;
                    }
                    if previous.kind() != "expression_statement" {
                        return None;
                    }
                    let init = only_child(previous)?;
                    let left = init.child_by_field_name("left")?;
                    let right = init.child_by_field_name("right")?;
                    return (init.kind() == "assignment"
                        && left.kind() == "identifier"
                        && &src[left.byte_range()] == receiver
                        && right.kind() == "list"
                        && right.named_child_count() == 0)
                        .then_some(method);
                }
            }
            "block" | "if_statement" | "elif_clause" | "else_clause" | "try_statement" => (),
            _ => return None,
        }
        parent = parent.parent()?;
    }
    None
}

// Called only for a pass-only handler. Keep the generic warning for
// narrowly handled exceptions, multiple handlers and mixed try bodies.
pub(crate) fn partial_collection(handler: Node, file: &str, src: &str) -> Option<Issue> {
    let clause = handler.parent()?;
    if clause.kind() != "try_statement" || handler.child_by_field_name("alias").is_some() {
        return None;
    }
    let mut cursor = clause.walk();
    let mut parts = clause.named_children(&mut cursor).filter(|n| !n.is_extra());
    let body = parts.next()?;
    if body.kind() != "block" || parts.next()? != handler || parts.next().is_some() {
        return None;
    }
    let exception = handler
        .named_children(&mut handler.walk())
        .find(|n| !n.is_extra())?;
    if exception.kind() != "block"
        && !matches!(&src[exception.byte_range()], "Exception" | "BaseException")
    {
        return None;
    }
    let call = only_child(only_child(body)?)?;
    let method = accumulator(call, src)?;
    Some(Issue {
        rule: "quality.partial-collection".into(),
        priority: Priority::Review,
        file: file.into(),
        line: method.start_position().row + 1,
        end_line: None,
        dependency: None,
        title: "A failed append can silently drop an item".into(),
        evidence: "A loop appends to a local list under a broad exception handler that only passes.".into(),
        action: "Check whether partial results are allowed. Fail one item and assert the complete output or an explicit diagnostic.".into(),
    })
}

impl PythonSyntax {
    /// Keep evaluating the argument, but do not append to a nonempty list.
    /// Restrict this separate sample to one unambiguous operator-selected line.
    pub fn first_append_only(&mut self, src: &str, line: usize) -> Result<Mutation<String>> {
        let mut sites = vec![];
        self.inspect(src, |n| {
            if sites.len() < 2
                && n.kind() == "call"
                && n.start_position().row + 1 == line
                && let Some(method) = accumulator(n, src)
                && let Some(name) = method.child_by_field_name("object")
            {
                let receiver = &src[name.byte_range()];
                let replacement = format!("({receiver}.append if not {receiver} else (lambda _: None))");
                sites.push(Mutation {
                    line,
                    column: method.start_position().column + 1,
                    span: method.byte_range(),
                    kind: "firstOnly",
                    replacement,
                    guidance: "Assert the complete collection with multiple distinct items, including the last item.",
                });
            }
        })?;
        ensure!(sites.len() == 1, "select one loop append to a local list");
        Ok(sites.pop().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SRC: &str = "def collect(rows):\n    result = []\n    for row in rows:\n        if row:\n            try:\n                result.append(convert(row))\n            except Exception:  # skip\n                pass\n    return result\n";
    #[test]
    fn distinguishes_partial_results_from_other_handlers() {
        let mut py = PythonSyntax::default();
        for exception in ["Exception", "BaseException", ""] {
            let code = SRC.replace("except Exception:", &format!("except {exception}:"));
            let issues = py.review("results.py", &code, None).unwrap().issues;
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].rule, "quality.partial-collection");
            assert_eq!(issues[0].line, 6);
        }
        let nested = "def collect(rows):
    result: list = []
    for a, b in rows:
        for row in a:
            if row:
                try:
                    result.append(convert(row))
                except Exception:
                    pass
    return result";
        let issues = py.review("results.py", &nested, None).unwrap().issues;
        assert_eq!(issues[0].rule, "quality.partial-collection");
        assert_eq!(issues[0].line, 7);
        for (old, new) in [
            ("except Exception", "except ValueError"),
            ("result = []", "result = other"),
            ("for row in", "for result in"),
            ("for row in", "for row, result in"),
            ("convert(row)", "*row"),
            ("result.append", "other.append"),
            ("result.append", "obj.result.append"),
            ("result.append", "value = result.append"),
            ("result.append", "prepare()\n                result.append"),
            (
                "except Exception",
                "except ValueError:\n                raise\n            except Exception",
            ),
        ] {
            let issues = py
                .review("results.py", &SRC.replace(old, new), None)
                .unwrap()
                .issues;
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].rule, "quality.empty-catch");
        }
    }

    #[test]
    fn append_sampling_is_explicit_and_unambiguous() {
        let mut py = PythonSyntax::default();
        assert_eq!(py.mutations(SRC, 6).unwrap().0, 0);
        let m = py.first_append_only(SRC, 6).unwrap();
        assert_eq!(m.column, 17);
        let mut changed = SRC.to_owned();
        changed.replace_range(m.span, &m.replacement);
        assert!(changed.contains("(lambda _: None))(convert(row))"));
        py.review("results.py", &changed, None).unwrap();
        assert!(py.first_append_only(SRC, 7).is_err());
        for body in [
            "rows.append(row)",
            "obj.result.append(row)",
            "result.append(row, row)",
            "result.append(row); result.append(row)",
            "result.append(*row)",
            "result.append(value=row)",
        ] {
            assert!(
                py.first_append_only(&SRC.replace("result.append(convert(row))", body), 6)
                    .is_err(),
                "{body}"
            );
        }
    }
}
