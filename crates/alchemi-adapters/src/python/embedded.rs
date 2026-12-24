//! Optional syntax hints only. These imports never enter the dependency graph.
use super::{file_loads, imports, visit};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use tree_sitter::{Node, Parser};

pub struct Hint {
    pub directory: String,
    pub module: String,
    pub call_line: usize,
    pub launch_line: usize,
    pub import_line: usize,
}

fn function<'a>(call: Node, src: &'a str) -> Option<&'a str> {
    Some(&src[call.child_by_field_name("function")?.byte_range()])
}

fn python(mut node: Node, src: &str) -> Option<bool> {
    if node.kind() == "call" && function(node, src)? == "str" {
        let args = node.child_by_field_name("arguments")?;
        if args.named_child_count() != 1 {
            return None;
        }
        node = args.named_child(0)?;
    }
    let text = &src[node.byte_range()];
    Some(match node.kind() {
        "string" => matches!(
            text,
            "'python'" | r#""python""# | "'python3'" | r#""python3""#
        ),
        "attribute" | "identifier" => {
            text == "sys.executable"
                || text == "python"
                || text.ends_with(".python")
                || text.ends_with("_python")
        }
        _ => false,
    })
}

fn command<'a>(call: Node<'a>, src: &str) -> Option<Node<'a>> {
    if !matches!(
        function(call, src)?,
        "subprocess.run" | "subprocess.check_call" | "subprocess.check_output" | "subprocess.Popen"
    ) {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let list = args.named_child(0)?;
    (list.kind() == "list"
        && list.named_child_count() >= 4
        && python(list.named_child(0)?, src)?
        && matches!(&src[list.named_child(1)?.byte_range()], "\"-c\"" | "'-c'"))
    .then_some(list)
}

// One module-level helper forwarding its last fixed parameter and *args.
fn forwarding(def: Node, src: &str) -> Option<(u32, usize)> {
    let params = def.child_by_field_name("parameters")?;
    let fixed = u32::try_from(params.named_child_count())
        .ok()?
        .checked_sub(1)?;
    if !(1..=16).contains(&fixed)
        || (0..fixed).any(|i| {
            params
                .named_child(i)
                .is_none_or(|n| n.kind() != "identifier")
        })
    {
        return None;
    }
    let code = &src[params.named_child(fixed - 1)?.byte_range()];
    let rest = params.named_child(fixed)?;
    if rest.kind() != "list_splat_pattern" || rest.byte_range().len() > 256 {
        return None;
    }
    let args = &src[rest.named_child(0)?.byte_range()];
    let body = def.child_by_field_name("body")?;
    let mut launch = None;
    for stmt in body.named_children(&mut body.walk()) {
        if !matches!(stmt.kind(), "expression_statement" | "return_statement") {
            continue;
        }
        let mut call = stmt.named_child(0)?;
        if matches!(call.kind(), "assignment" | "augmented_assignment") {
            let name = &src[call.child_by_field_name("left")?.byte_range()];
            if name == code || name == args || name == "subprocess" {
                return None;
            }

            call = call.child_by_field_name("right")?;
        }
        if call.kind() != "call" {
            continue;
        }
        let Some(list) = command(call, src) else {
            continue;
        };
        if launch.is_some()
            || list.named_child_count() != 4
            || &src[list.named_child(2)?.byte_range()] != code
        {
            return None;
        }
        let tail = list.named_child(3)?;
        if tail.kind() != "list_splat" || tail.byte_range().len() > 512 {
            return None;
        }
        let text = src[tail.byte_range()]
            .split_whitespace()
            .collect::<String>();
        if text != format!("*{args}") && text != format!("*map(str,{args})") {
            return None;
        }
        launch = Some((fixed - 1, call.start_position().row + 1));
    }
    launch
}

type Helpers<'a> = BTreeMap<&'a str, Option<(u32, usize)>>;

fn invocation<'a>(
    call: Node<'a>,
    src: &str,
    helpers: &Helpers,
) -> Option<(Node<'a>, String, usize)> {
    let (args, position, line) = if let Some(list) = command(call, src) {
        (list, 2, call.start_position().row + 1)
    } else {
        let (position, line) = (*helpers.get(function(call, src)?)?)?;
        let args = call.child_by_field_name("arguments")?;
        for i in 0..position {
            if matches!(
                args.named_child(i)?.kind(),
                "list_splat" | "dictionary_splat" | "keyword_argument" | "comment"
            ) {
                return None;
            }
        }
        (args, position, line)
    };
    let code = args.named_child(position)?;
    if code.kind() != "string" {
        return None;
    }
    let mut path = args.named_child(position + 1)?;
    if path.kind() == "call" && function(path, src)? == "str" {
        let values = path.child_by_field_name("arguments")?;
        if values.named_child_count() != 1 {
            return None;
        }
        path = values.named_child(0)?;
    }
    Some((code, file_loads::explicit_directory(path, src)?, line))
}

fn script(literal: &str) -> Option<&str> {
    let raw = literal.starts_with(['r', 'R']);
    if !raw && literal.contains('\\') {
        return None;
    }
    let text = if raw { &literal[1..] } else { literal };
    let quotes = text.get(..3)?;
    if !matches!(quotes, "\"\"\"" | "'''") {
        return None;
    }
    text[3..].strip_suffix(quotes)
}

fn insertion(node: Node, src: &str) -> bool {
    node.kind() == "expression_statement"
        && node.byte_range().len() <= 128
        && src[node.byte_range()]
            .split_whitespace()
            .collect::<String>()
            == "sys.path.insert(0,sys.argv[1])"
}

fn sites(root: Node, src: &str, remaining: &mut usize) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    let mut sys = false;
    let mut after = false;
    for stmt in root.named_children(&mut root.walk()) {
        if stmt.kind() == "comment" {
            continue;
        }
        if after {
            if !matches!(stmt.kind(), "import_statement" | "import_from_statement") {
                break;
            }
            let mut names = vec![];
            imports(stmt, src, &mut names, remaining, &None);
            for name in names {
                if !name.starts_with('.') && name.len() <= 1024 {
                    found.push((name, stmt.start_position().row));
                }
            }
        } else if stmt.kind() == "import_statement" {
            sys |= stmt
                .children_by_field_name("name", &mut stmt.walk())
                .any(|n| &src[n.byte_range()] == "sys");
        } else if stmt.kind() == "expression_statement"
            && stmt
                .named_child(0)
                .and_then(|n| n.child_by_field_name("left"))
                .is_some_and(|left| &src[left.byte_range()] == "sys")
        {
            sys = false;
        } else if sys && insertion(stmt, src) {
            after = true;
        }
    }
    found
}

pub fn extract(src: &str) -> Result<Vec<Hint>> {
    if !src.contains("sys.path.insert") || !src.contains("subprocess.") {
        return Ok(vec![]);
    }
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into())?;
    let tree = crate::parse_source(&mut parser, "test.py", src)?;
    let root = tree.root_node();
    let mut helpers = Helpers::new();
    let mut subprocess = false;
    let mut pathlib = false;
    for stmt in root.named_children(&mut root.walk()) {
        match &src[stmt.byte_range()] {
            "import subprocess" => subprocess = true,
            "from pathlib import Path" => pathlib = true,
            _ => {}
        }
        if stmt.kind() == "function_definition"
            && let Some(name) = stmt.child_by_field_name("name")
        {
            helpers
                .entry(&src[name.byte_range()])
                .and_modify(|v| *v = None)
                .or_insert_with(|| forwarding(stmt, src));
        }
    }
    if !subprocess || !pathlib {
        return Ok(vec![]);
    }
    let mut calls = Vec::new();
    visit(root, |call| {
        if call.kind() == "call"
            && let Some((code, dir, line)) = invocation(call, src, &helpers)
        {
            calls.push((
                call.start_position().row + 1,
                code.byte_range(),
                code.start_position().row + 1,
                dir,
                line,
            ));
        }
    });
    let mut hints = Vec::new();
    let mut remaining = 2 * 1024 * 1024usize;
    for (call_line, code, start, directory, launch_line) in calls {
        let Some(text) = script(&src[code]) else {
            continue;
        };
        if !text.contains("sys.path.insert") {
            continue;
        }
        let inner = crate::parse(&mut parser, text.as_bytes(), crate::TIME)
            .context("embedded Python parse cancelled")?;
        if inner.root_node().has_error() {
            continue;
        }
        for (module, offset) in sites(inner.root_node(), text, &mut remaining) {
            remaining = remaining.saturating_sub(directory.len() + 1);
            ensure!(
                remaining > 0 && hints.len() < 50_000,
                "too many embedded imports"
            );
            hints.push(Hint {
                directory: directory.clone(),
                module,
                call_line,
                launch_line,
                import_line: start + offset,
            });
        }
        ensure!(remaining > 0, "too many embedded imports");
    }
    Ok(hints)
}
