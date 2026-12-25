//! Extract named syntax sites only. No raw arguments, source bodies or route paths.
mod swift;
use super::{grammar, python, review, visit};
use alchemi_graph::{Call, Facts, Import, Route, Site};
use anyhow::{Context, Result, ensure};
use tree_sitter::{Node, Parser};

#[derive(Default)]
pub struct Indexer(Parser);

fn language(file: &str) -> Option<tree_sitter::Language> {
    match file.rsplit_once('.')?.1 {
        "py" => Some(tree_sitter_python::LANGUAGE.into()),
        "swift" => Some(tree_sitter_swift::LANGUAGE.into()),
        _ => grammar(file),
    }
}

fn identifier(n: Node, src: &str) -> Option<String> {
    if !matches!(
        n.kind(),
        "identifier" | "type_identifier" | "simple_identifier" | "property_identifier"
    ) {
        return None;
    }
    let name = &src[n.byte_range()];
    (name.len() <= 256 && !name.chars().any(char::is_control)).then(|| name.to_owned())
}

pub(super) fn definition(n: Node, src: &str) -> Option<String> {
    match n.kind() {
        "function_declaration"
        | "generator_function_declaration"
        | "class_declaration"
        | "method_definition"
        | "protocol_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "function_definition"
        | "class_definition" => (),
        "variable_declarator"
            if matches!(
                n.child_by_field_name("value")?.kind(),
                "function_expression" | "arrow_function"
            ) => {}
        _ => return None,
    }
    identifier(n.child_by_field_name("name")?, src)
}

fn caller(mut n: Node, src: &str) -> Option<String> {
    for _ in 0..64 {
        n = n.parent()?;
        if let Some(name) = definition(n, src) {
            return Some(name);
        }
    }
    None
}

fn route(n: Node, callee: Node, method: &str, src: &str) -> Option<Route> {
    if !matches!(
        method,
        "put" | "get" | "post" | "delete" | "patch" | "head" | "options" | "all"
    ) {
        return None;
    }
    let receiver = callee.child_by_field_name("object")?;
    if !matches!(&src[receiver.byte_range()], "app" | "router") {
        return None;
    }
    let args = n.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    let mut values = args.named_children(&mut cursor).filter(|v| !v.is_extra());
    if values.next()?.kind() != "string" {
        return None;
    }
    let handler = if n.kind() == "call" {
        let decorator = n.parent()?;
        if decorator.kind() != "decorator" {
            return None;
        }
        definition(decorator.parent()?.child_by_field_name("definition")?, src)
    } else {
        identifier(values.last()?, src)
    };
    Some(Route {
        line: n.start_position().row + 1,
        method: method.to_ascii_uppercase(),
        handler,
    })
}

fn call(
    n: Node,
    swift: bool,
    src: &str,
    out: &mut Facts,
    shadows: &std::collections::BTreeSet<&str>,
) -> Option<()> {
    let callee = if swift {
        n.named_child(0)?
    } else {
        super::callee(n)?
    };
    let (name, direct) = match callee.kind() {
        "member_expression" => (
            identifier(callee.child_by_field_name("property")?, src)?,
            false,
        ),
        "attribute" => (
            identifier(callee.child_by_field_name("attribute")?, src)?,
            false,
        ),
        "navigation_expression" => {
            let suffix = callee.child_by_field_name("suffix")?;
            (identifier(suffix.named_child(0)?, src)?, false)
        }
        _ => (identifier(callee, src)?, true),
    };
    if !direct && let Some(entry) = route(n, callee, &name, src) {
        out.routes.push(entry);
    }
    out.calls.push(Call {
        name,
        line: n.start_position().row + 1,
        direct,
        swift_receiver: if swift {
            swift::receiver(callee, src, shadows)
        } else {
            None
        },
        caller: caller(n, src),
        target: None,
    });
    Some(())
}

/// What a review learns from one Rust file.
pub struct RustFile {
    pub facts: Facts,
    /// What the file shows on its own.
    pub issues: Vec<alchemi_core::audit::Issue>,
    /// What only counts together with the other files of its crate.
    pub source: alchemi_graph::cargo::Source,
}

/// Which imports of a file to list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Imports {
    All,
    /// Only what the code loads when it runs.
    Loaded,
    /// What a test can load. These names can have spaces.
    Tested,
}

impl Indexer {
    pub fn supports(file: &str) -> bool {
        language(file).is_some() || file.ends_with(".rs") || alchemi_graph::build::metadata(file)
    }

    pub fn extract(&mut self, file: &str, source: &str) -> Result<Facts> {
        self.observe(file, source, Imports::All, |_, _, _| {})
    }

    /// Static Git review only. Never persist test diagnostics in the syntax index.
    pub fn review_rust(&mut self, file: &str, source: &str) -> Result<RustFile> {
        let read = crate::rust_syntax::parse(&mut self.0, source)?;
        let root = read.tree.root_node();
        let mut issues = Vec::new();
        let facts = crate::rust_links::observe(root, source, |root, function| {
            crate::rust_returns::review(root, function, file, source, &mut issues);
        })?;
        Ok(RustFile {
            facts,
            issues,
            source: crate::rust_code::read(root, source, &read.hidden),
        })
    }

    /// Trace only possible implementation links. Keep the normal index intact.
    pub fn test_links(&mut self, file: &str, source: &str) -> Result<Facts> {
        self.observe(file, source, Imports::Tested, |_, _, _| {})
    }

    pub(super) fn observe(
        &mut self,
        file: &str,
        source: &str,
        imports: Imports,
        mut observe: impl FnMut(Node, &mut Facts, usize),
    ) -> Result<Facts> {
        if alchemi_graph::build::metadata(file) {
            return Ok(Facts::default());
        }
        if file.ends_with(".rs") {
            return crate::rust_links::extract(&mut self.0, source);
        }
        self.0
            .set_language(&language(file).context("unsupported graph input")?)?;
        let tree = super::parse_source(&mut self.0, file, source)?;
        let python = file.ends_with(".py");
        let swift = file.ends_with(".swift");
        let shadows = if swift {
            swift::shadows(tree.root_node(), source)
        } else {
            Default::default()
        };
        let mut out = Facts::default();
        let mut remaining = 2 * 1024 * 1024;
        let mut search = None;
        if python {
            let links = python::file_imports(tree.root_node(), source, &mut remaining);
            search = links.search;
            for (name, line) in links.files {
                out.imports.push(Import {
                    name,
                    line,
                    target: None,
                });
            }
        }
        visit(tree.root_node(), |node| {
            if out.len() > 50_000 || remaining == 0 {
                return;
            }
            let line = node.start_position().row + 1;
            if let Some(name) = definition(node, source) {
                out.symbols.push(Site {
                    name,
                    line,
                    swift_module: swift && swift::module_site(node, source),
                    swift_type: swift && node.kind() == "class_declaration",
                    swift_method: if swift {
                        swift::method(node, source)
                    } else {
                        None
                    },
                });
            }
            if matches!(node.kind(), "call" | "call_expression") {
                let routes = out.routes.len();
                if call(node, swift, source, &mut out, &shadows).is_some() {
                    observe(node, &mut out, routes);
                }
            }
            let mut names = vec![];
            if python && matches!(node.kind(), "import_statement" | "import_from_statement") {
                if imports != Imports::Loaded
                    || !python::type_checking(tree.root_node(), node, source)
                {
                    python::imports(node, source, &mut names, &mut remaining, &search);
                }
            } else if swift && node.kind() == "import_declaration" {
                for part in node
                    .named_children(&mut node.walk())
                    .filter(|n| n.kind() == "identifier")
                {
                    names.push(source[part.byte_range()].to_owned());
                }
            } else if !python
                && !swift
                && let Some(name) = review::specifier(node, source)
                && (imports == Imports::All || !review::type_only(tree.root_node(), node, source))
            {
                names.push(name.to_owned());
            }
            for name in names {
                if name.len() <= 1024
                    && !name.is_empty()
                    && !name.starts_with('/')
                    && name.chars().all(|c| {
                        c.is_alphanumeric()
                            || "_-@./$~#".contains(c)
                            || imports == Imports::Tested && c == ' '
                            || python && c == ':'
                    })
                {
                    out.imports.push(Import {
                        name,
                        line,
                        target: None,
                    });
                }
            }
        });
        ensure!(
            out.len() <= 50_000 && remaining > 0,
            "file graph exceeds size limit"
        );
        Ok(out)
    }
}
