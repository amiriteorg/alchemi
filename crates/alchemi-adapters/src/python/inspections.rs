//! Test code can inspect syntax without importing or executing a module.
//! Keep those sites outside imports, reachability, and test selection.
use super::{Node, Parser, Result, file_loads, visit};
use anyhow::ensure;

#[derive(Debug, PartialEq, Eq)]
pub struct Inspection {
    pub relative: String,
    pub path_line: usize,
    pub parse_line: usize,
}

fn assignment<'a>(stmt: Node, src: &'a str) -> Option<(&'a str, String)> {
    let node = stmt.named_child(0)?;
    if node.kind() != "assignment" {
        return None;
    }
    let left = node.child_by_field_name("left")?;
    let name = &src[left.byte_range()];
    if left.kind() != "identifier" || matches!(name, "Path" | "ast" | "__file__") {
        return None;
    }
    let path = file_loads::explicit_directory(node.child_by_field_name("right")?, src)?;
    path.ends_with(".py").then_some((name, path))
}

fn source_read(call: Node, src: &str, name: &str) -> Option<usize> {
    let function = call.child_by_field_name("function")?;
    let args = call.child_by_field_name("arguments")?;
    if &src[function.byte_range()] != "ast.parse" || args.named_child_count() != 1 {
        return None;
    }
    let read = args.named_child(0)?;
    let method = read.child_by_field_name("function")?;
    let receiver = method.child_by_field_name("object")?;
    let attr = method.child_by_field_name("attribute")?;
    (receiver.kind() == "identifier"
        && &src[receiver.byte_range()] == name
        && &src[attr.byte_range()] == "read_text"
        && read.child_by_field_name("arguments")?.named_child_count() == 0)
        .then_some(call.start_position().row + 1)
}

pub fn extract(src: &str) -> Result<Vec<Inspection>> {
    if !src.contains("ast.parse") || !src.contains("read_text") || !src.contains("Path(__file__)") {
        return Ok(vec![]);
    }
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into())?;
    let tree = crate::parse_source(&mut parser, "test.py", src)?;
    let root = tree.root_node();
    let mut sites = vec![];
    let mut remaining = 2 * 1024 * 1024usize;
    for def in root.named_children(&mut root.walk()) {
        if def.kind() != "function_definition"
            || !def
                .child_by_field_name("name")
                .is_some_and(|n| src[n.byte_range()].starts_with("test_"))
        {
            continue;
        }
        let Some(body) = def.child_by_field_name("body") else {
            continue;
        };
        let (mut ast, mut pathlib) = (false, false);
        // Require imports in the test itself and an adjacent literal binding.
        // Stop at control flow or another statement that could replace it.
        let mut binding = None;
        for stmt in body.named_children(&mut body.walk()) {
            if stmt.kind() == "comment" {
                continue;
            }
            if let Some((name, relative, path_line)) = binding.take() {
                if !matches!(
                    stmt.kind(),
                    "expression_statement" | "assert_statement" | "return_statement"
                ) || src[stmt.byte_range()].contains(":=")
                {
                    break;
                }
                let mut line = None;
                visit(stmt, |n| {
                    if n.kind() == "call" && line.is_none() {
                        line = source_read(n, src, name);
                    }
                });
                if let Some(parse_line) = line {
                    sites.push(Inspection {
                        relative,
                        path_line,
                        parse_line,
                    });
                }
                break;
            }
            match &src[stmt.byte_range()] {
                "import ast" => ast = true,
                "from pathlib import Path" => pathlib = true,
                _ if stmt.kind() == "expression_statement"
                    && stmt.named_child(0).is_some_and(|n| n.kind() == "string") =>
                {
                    continue;
                }
                _ if ast && pathlib && stmt.kind() == "expression_statement" => {
                    let Some((name, path)) = assignment(stmt, src) else {
                        break;
                    };
                    remaining = remaining.saturating_sub(path.len() + 1);
                    ensure!(
                        remaining > 0 && sites.len() < 50_000,
                        "too many test inspections"
                    );
                    binding = Some((name, path, stmt.start_position().row + 1));
                }
                _ => break,
            }
        }
    }
    Ok(sites)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEST: &str = r#"def test_tools():
    """Tool methods."""
    import ast
    from pathlib import Path
    source = Path(__file__).resolve().parents[1] / "app" / "tools.py"
    classes = {c.name: c for c in ast.parse(source.read_text()).body if isinstance(c,ast.ClassDef)}
"#;

    #[test]
    fn only_a_literal_in_scope_read_in_a_test_is_a_lead() {
        assert_eq!(
            extract(TEST).unwrap(),
            [Inspection {
                relative: "../app/tools.py".into(),
                path_line: 5,
                parse_line: 6
            }]
        );
        for (old, new) in [
            ("test_tools", "helper"),
            ("import ast", "import ast as parser"),
            ("from pathlib import Path", "from other import Path"),
            ("source.read_text()", "different.read_text()"),
            ("source.read_text()", "source.read_bytes()"),
            ("ast.parse", "parse"),
            ("classes =", "source = something_else\n    classes ="),
            ("\"app\"", "name"),
            ("\"app\"", "\"..\""),
            ("tools.py", "tools.txt"),
            ("parents[1]", "parents[level]"),
        ] {
            assert!(
                extract(&TEST.replace(old, new)).unwrap().is_empty(),
                "{old}"
            );
        }
        assert!(extract(&format!("'''{TEST}'''")).unwrap().is_empty());
    }
}
