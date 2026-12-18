//! Narrow Cargo dependency sites. Never expand a macro or interpret arbitrary strings.
use crate::visit;
use alchemi_graph::{Facts, Import};
use anyhow::{Result, ensure};
use tree_sitter::{Node, Parser};

fn literal<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    if node.kind() != "string_literal" || node.byte_range().len() > 1026 {
        return None;
    }
    let text = source[node.byte_range()]
        .strip_prefix('"')?
        .strip_suffix('"')?;
    (!text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "_-./".contains(c)))
    .then_some(text)
}

fn argument<'a>(tree: Node, source: &'a str) -> Option<&'a str> {
    if tree.named_child_count() != 1 || tree.child_count() != 3 {
        return None;
    }
    literal(tree.named_child(0)?, source)
}

fn macro_name<'a>(tree: Node, source: &'a str) -> Option<&'a str> {
    let bang = tree.prev_sibling()?;
    let name = bang.prev_sibling()?;
    (bang.kind() == "!" && name.kind() == "identifier").then(|| &source[name.byte_range()])
}

fn script(path: &str) -> bool {
    !path.starts_with('/')
        && !path
            .split('/')
            .any(|p| p.is_empty() || p.starts_with('.') && p != ".." && p != ".")
        && (path.ends_with(".py") || path.ends_with(".rs") || crate::grammar(path).is_some())
}

fn command_argument(mut node: Node, src: &str) -> Option<()> {
    for _ in 0..3 {
        node = node.parent()?;
        match node.kind() {
            "arguments" => {
                let function = node.parent()?.child_by_field_name("function")?;
                let method = function.child_by_field_name("field")?;
                return matches!(&src[method.byte_range()], "arg" | "args").then_some(());
            }
            "array_expression" | "reference_expression" => (),
            _ => return None,
        }
    }
    None
}

fn dependency(node: Node, src: &str) -> Option<String> {
    if node.kind() == "mod_item"
        && node.child_by_field_name("body").is_none()
        && node.parent()?.kind() == "source_file"
    {
        let mut previous = node.prev_named_sibling();
        while let Some(sibling) = previous {
            match sibling.kind() {
                "line_comment" | "block_comment" => previous = sibling.prev_named_sibling(),
                "attribute_item" => return None,
                _ => break,
            }
        }
        let name = &src[node.child_by_field_name("name")?.byte_range()];
        return (name.len() <= 256).then(|| format!("mod:{name}"));
    }
    if node.kind() != "token_tree" {
        return None;
    }
    let parent = node.parent()?;
    // include_str! can also be a direct operand of concat!.
    if parent.kind() != "macro_invocation"
        && !(parent.kind() == "token_tree"
            && macro_name(parent, src) == Some("concat")
            && parent.parent()?.kind() == "macro_invocation")
    {
        return None;
    }
    match macro_name(node, src)? {
        "include" | "include_str" | "include_bytes" => {
            let path = argument(node, src)?;
            script(path).then(|| format!("include:{path}"))
        }
        "env" if parent.kind() == "macro_invocation" => {
            let name = argument(node, src)?.strip_prefix("CARGO_BIN_EXE_")?;
            (!name.is_empty() && !name.contains('/')).then(|| format!("bin:{name}"))
        }
        "concat" if parent.kind() == "macro_invocation" => {
            // concat!(env!("CARGO_MANIFEST_DIR"), "/relative/script.py")
            command_argument(parent, src)?;
            if !(7..=8).contains(&node.child_count())
                || node.child(4)?.kind() != ","
                || (node.child_count() == 8 && node.child(6)?.kind() != ",")
            {
                return None;
            }
            let env = node.child(3)?;
            if macro_name(env, src)? != "env" || argument(env, src)? != "CARGO_MANIFEST_DIR" {
                return None;
            }
            let path = literal(node.child(5)?, src)?.strip_prefix('/')?;
            script(path).then(|| format!("manifest:{path}"))
        }
        _ => None,
    }
}

pub fn extract(parser: &mut Parser, source: &str) -> Result<Facts> {
    observe(parser, source, |_| {})
}

pub fn observe(parser: &mut Parser, source: &str, mut function: impl FnMut(Node)) -> Result<Facts> {
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    let tree = crate::rust_syntax::parse(parser, source)?;
    let mut facts = Facts::default();
    visit(tree.root_node(), |node| {
        if node.kind() == "function_item" {
            function(node);
        }
        if facts.imports.len() <= 50_000
            && let Some(name) = dependency(node, source)
        {
            facts.imports.push(Import {
                name,
                line: node.start_position().row + 1,
                target: None,
            });
        }
    });
    ensure!(facts.imports.len() <= 50_000, "too many Rust dependencies");
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_structural_dependency_sites_are_collected() {
        let source = r##"
            // mod commented;
            #[path = "alt.rs"] /* skip */ mod redirected;
            mod inline { mod hidden; }
            pub mod actual;
            const DATA: &str = r#"include_str!("inert.py")"#;
            fn run() {
                arbitrary!(include_str!("unrelated.py"));
                include_str!("/private/path.ts");
                include_str!(".hidden/private.js");
                include_str!("note.txt");
                println!("{}", concat!(env!("CARGO_MANIFEST_DIR"), "/unrelated.py"));
                let _ = concat!(include_str!("../loader.py"), "");
                include_bytes!("app.mjs");
                include!("part.rs");
                let _ = env!("OTHER_NAME");
                Command::new(env!("CARGO_BIN_EXE_tools")).args(&[
                    concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/a.py",),
                    concat!(env!("OTHER"), "/ignored.py"),
                ]);
            }
        "##;
        let facts = extract(&mut Parser::new(), source).unwrap();
        assert_eq!(
            facts
                .imports
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>(),
            [
                "mod:actual",
                "include:../loader.py",
                "include:app.mjs",
                "include:part.rs",
                "bin:tools",
                "manifest:fixtures/a.py"
            ]
        );
        assert!(extract(&mut Parser::new(), "mod broken {").is_err());
    }
}

#[test]
fn rust_grammar_gaps_keep_dependencies_and_test_findings() {
    let mut index = crate::index::Indexer::default();
    for syntax in [
        "type Hook<'a> = Box<dyn 'a + Fn()>;",
        "fn f(s: S) { let S { #[cfg(feature = \"abc\")] x, y } = s; }",
        "fn f() { let low = |axis: fn(&_) -> f64| axis(&0); }",
        "fn f() { for i in 0..[1, 2][n] {} }",
    ] {
        let source = format!(
            "{syntax}\nmod sibling;\n#[test] fn probe() {{ if !ready() {{ return; }} assert!(ok()); }}"
        );
        let (facts, issues) = index.review_rust("src/lib.rs", &source).unwrap();
        assert_eq!(facts.imports.len(), 1);
        assert_eq!(facts.imports[0].line, 2);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 3);
        assert!(
            index
                .review_rust("src/lib.rs", &format!("{source}\nfn bad( {{"))
                .is_err()
        );
    }
}
