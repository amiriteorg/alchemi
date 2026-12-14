//! Explicit module-level file imports. Never evaluate Python or inspect the host filesystem.
use std::collections::BTreeMap;
use tree_sitter::Node;

enum Binding {
    Path(String),
    Spec {
        path: String,
        line: usize,
        id: usize,
    },
    Module(usize),
}

fn literal<'a>(node: Node, src: &'a str) -> Option<&'a str> {
    let text = &src[node.byte_range()];
    if node.kind() != "string" || !text.starts_with(['\'', '"']) {
        return None;
    }
    let value = &text[1..text.len() - 1];
    (!value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        && !matches!(value, "." | ".."))
    .then_some(value)
}

// Path(__file__).parent is the importing directory. parents[1] goes one higher.
fn path(mut node: Node, src: &str, bindings: &BTreeMap<&str, Binding>) -> Option<String> {
    if node.byte_range().len() > 1024 {
        return None;
    }
    let mut parts = Vec::new();
    while node.kind() == "binary_operator" {
        if parts.len() >= 32 || node.child_by_field_name("operator")?.kind() != "/" {
            return None;
        }
        parts.push(literal(node.child_by_field_name("right")?, src)?);
        node = node.child_by_field_name("left")?;
    }
    let mut name = if node.kind() == "identifier" {
        let Binding::Path(base) = bindings.get(&src[node.byte_range()])? else {
            return None;
        };
        base.clone()
    } else {
        "../".repeat(ancestor(&src[node.byte_range()])?)
    };
    for part in parts.into_iter().rev() {
        if !name.is_empty() && !name.ends_with('/') {
            name.push('/');
        }
        name.push_str(part);
    }
    (name.len() + "file:".len() <= 1024).then_some(name)
}

fn ancestor(expression: &str) -> Option<usize> {
    let root = expression.strip_prefix("Path(__file__)")?;
    let suffix = root.strip_prefix(".resolve()").unwrap_or(root);
    let up = if let Some(index) = suffix
        .strip_prefix(".parents[")
        .and_then(|s| s.strip_suffix(']'))
    {
        let n = index.parse::<usize>().ok()?;
        if n > 32 || n.to_string() != index {
            return None;
        }
        n
    } else {
        let count = suffix.matches(".parent").count();
        if !(1..=33).contains(&count) || suffix != ".parent".repeat(count) {
            return None;
        }
        count - 1
    };
    Some(up)
}

fn args<'a>(call: Node<'a>, src: &str, function: &str, count: usize) -> Option<Node<'a>> {
    if call.kind() != "call" || &src[call.child_by_field_name("function")?.byte_range()] != function
    {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    (args.kind() == "argument_list" && args.named_child_count() == count).then_some(args)
}

fn bind(node: Node, src: &str, bindings: &BTreeMap<&str, Binding>) -> Option<Binding> {
    if let Some(args) = args(node, src, "importlib.util.spec_from_file_location", 2) {
        literal(args.named_child(0)?, src)?;
        let path = path(args.named_child(1)?, src, bindings)?;
        if !path.ends_with(".py") {
            return None;
        }
        return Some(Binding::Spec {
            path: format!("file:{path}"),
            line: node.start_position().row + 1,
            id: node.start_byte(),
        });
    }
    if let Some(args) = args(node, src, "importlib.util.module_from_spec", 1) {
        let Binding::Spec { id, .. } = bindings.get(&src[args.named_child(0)?.byte_range()])?
        else {
            return None;
        };
        return Some(Binding::Module(*id));
    }
    path(node, src, bindings).map(Binding::Path)
}

fn loaded<'a>(
    call: Node,
    src: &str,
    bindings: &'a BTreeMap<&str, Binding>,
) -> Option<(&'a str, usize)> {
    let callee = &src[call.child_by_field_name("function")?.byte_range()];
    let spec = callee.strip_suffix(".loader.exec_module")?;
    let module = args(call, src, callee, 1)?.named_child(0)?;
    let Binding::Spec { path, line, id } = bindings.get(spec)? else {
        return None;
    };
    let Binding::Module(origin) = bindings.get(&src[module.byte_range()])? else {
        return None;
    };
    (id == origin).then_some((path, *line))
}

pub(crate) fn extract(root: Node, src: &str, remaining: &mut usize) -> Vec<(String, usize)> {
    let mut links = Vec::new();
    if !src.contains("spec_from_file_location") {
        return links;
    }
    let mut bindings = BTreeMap::new();
    let (mut util, mut pathlib) = (false, false);
    for stmt in root.named_children(&mut root.walk()) {
        match stmt.kind() {
            "comment" | "future_import_statement" => continue,
            "import_statement" | "import_from_statement" => {
                bindings.clear();
                let text = &src[stmt.byte_range()];
                for item in stmt.children_by_field_name("name", &mut stmt.walk()) {
                    let name = item.child_by_field_name("alias").unwrap_or(item);
                    match src[name.byte_range()].split('.').next() {
                        Some("Path") => pathlib = text == "from pathlib import Path",
                        Some("importlib") => util = text == "import importlib.util",
                        Some("__file__") => return links,
                        _ => {}
                    }
                }
                if text.contains('*') {
                    break;
                }
                continue;
            }
            "assert_statement" if !src[stmt.byte_range()].contains(":=") => continue,
            "expression_statement" => {}
            _ => break,
        }
        let Some(node) = stmt.named_child(0) else {
            break;
        };
        if node.kind() == "string" && !src[stmt.byte_range()].contains(":=") {
            continue;
        }
        if !pathlib || !util || src[stmt.byte_range()].contains(":=") {
            break;
        }
        if node.kind() == "assignment" {
            let Some(left) = node.child_by_field_name("left") else {
                break;
            };
            let Some(right) = node.child_by_field_name("right") else {
                break;
            };
            let name = &src[left.byte_range()];
            // The documented recipe may register the module before executing it.
            if let Some(spec) = name
                .strip_prefix("sys.modules[")
                .and_then(|s| s.strip_suffix(".name]"))
                && let Some(Binding::Spec { id, .. }) = bindings.get(spec)
                && let Some(Binding::Module(origin)) = bindings.get(&src[right.byte_range()])
                && id == origin
            {
                continue;
            }
            if left.kind() != "identifier"
                || matches!(name, "__file__" | "Path" | "importlib")
                || right.kind() == "assignment"
            {
                break;
            }
            bindings.remove(name);
            if let Some(value) = bind(right, src, &bindings) {
                if bindings.len() >= 256 {
                    break;
                }
                bindings.insert(name, value);
            }
        } else if let Some((name, line)) = loaded(node, src, &bindings) {
            *remaining = remaining.saturating_sub(name.len() + 1);
            if *remaining == 0 {
                break;
            }
            links.push((name.to_owned(), line));
        } else {
            break;
        }
    }
    links
}

#[cfg(test)]
mod tests;
