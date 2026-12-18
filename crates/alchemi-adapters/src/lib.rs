//! Local syntax checks. No target code, packages or configuration scripts are run.
pub mod challenge;
mod distinct;
pub mod examples;
mod focused;
mod import_query;
pub mod index;
pub mod openapi;
mod policy;
pub mod python;
pub mod repair;
pub mod reports;
pub mod review;
mod rust_links;
mod rust_measurements;
pub mod rust_returns;
mod rust_syntax;
pub mod schema;
pub mod specialists;
mod swift_names;
mod web_snapshots;

use alchemi_core::{Category, Config, Finding, Layer, Location, Severity, fingerprint};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use tree_sitter::{Node, Parser, Tree};

pub trait AnalyzerAdapter {
    fn supports(&self, file: &str) -> bool;
    fn analyze(&mut self, file: &str, source: &str, config: &Config) -> Result<Vec<Finding>>;
}

#[derive(Default)]
pub struct WebSyntax {
    parser: Parser,
}

const DEBUGGER: &str = "alchemi.quality.debugger";
const ONLY: &str = "alchemi.quality.focused-test";
const ALT: &str = "alchemi.accessibility.img-alt";
pub const RULES: [&str; 8] = [
    DEBUGGER,
    ONLY,
    ALT,
    policy::CODE,
    policy::HTML,
    policy::LITERAL,
    policy::DIGEST,
    policy::GUARD,
];

fn grammar(file: &str) -> Option<tree_sitter::Language> {
    match file.rsplit_once('.')?.1 {
        "ts" | "cts" | "mts" => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => Some(tree_sitter_typescript::LANGUAGE_TSX.into()),
        "js" | "jsx" | "cjs" | "mjs" => Some(tree_sitter_javascript::LANGUAGE.into()),
        _ => None,
    }
}

struct Rule {
    id: &'static str,
    category: Category,
    severity: Severity,
    title: &'static str,
    evidence: &'static str,
    impact: &'static str,
}

// On a generic call the TypeScript grammar can attach await to the
// function alone. Keep the actual callee visible to checks and the graph.
fn callee(node: Node<'_>) -> Option<Node<'_>> {
    let name = node.child_by_field_name("function")?;
    if name.kind() == "await_expression" && node.child_by_field_name("type_arguments").is_some() {
        return name
            .named_children(&mut name.walk())
            .find(|n| !n.is_extra());
    }
    Some(name)
}

fn check(node: Node, source: &str, bindings: Option<&focused::Bindings<'_>>) -> Option<Rule> {
    let text = |n: Node| &source[n.byte_range()];
    match node.kind() {
        "debugger_statement" => Some(Rule {
            id: DEBUGGER,
            category: Category::Quality,
            severity: Severity::Low,
            title: "Remove the debugger statement",
            evidence: "The parser found a debugger statement.",
            impact: "Execution can pause when a debugger is attached.",
        }),
        "call_expression" => {
            let target = callee(node)?;
            // Preserve existing findings for direct calls, including custom fixtures.
            let (title, evidence) = if target.kind() == "member_expression"
                && matches!(
                    text(target.child_by_field_name("object")?),
                    "test" | "it" | "describe"
                )
                && text(target.child_by_field_name("property")?) == "only"
            {
                (
                    "Remove .only from the test selection",
                    "A direct test, it or describe call uses .only.",
                )
            } else {
                bindings?.focused(target)?;
                (
                    "Remove the focused test selection",
                    "The call matches a focused test or suite pattern.",
                )
            };
            Some(Rule {
                id: ONLY,
                category: Category::Quality,
                severity: Severity::High,
                title,
                evidence,
                impact: "The test runner may skip other tests in this suite.",
            })
        }
        "jsx_opening_element" | "jsx_self_closing_element" => {
            if text(node.child_by_field_name("name")?) != "img" {
                return None;
            }
            let mut cursor = node.walk();
            for attr in node.named_children(&mut cursor) {
                // A spread may supply alt at runtime. Empty alt is valid for decorative images.
                if attr.kind() == "jsx_expression"
                    || (attr.kind() == "jsx_attribute" && text(attr.named_child(0)?) == "alt")
                {
                    return None;
                }
            }
            Some(Rule {
                id: ALT,
                category: Category::Accessibility,
                severity: Severity::Medium,
                title: "Add an alt attribute to the image",
                evidence: "The JSX img element has no alt attribute or spread.",
                impact: "A screen reader may announce the image filename instead of its purpose.",
            })
        }
        _ => None,
    }
}

// Iterative preorder traversal also handles deeply nested user input.
fn visit<'t>(root: Node<'t>, mut f: impl FnMut(Node<'t>)) {
    let mut cursor = root.walk();
    loop {
        f(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

// tree-sitter-typescript 0.23 can invent a missing "!" between a complete
// instantiation and a tagged template, e.g. rows<Row[]>`...`.
fn tag_types(missing: Node<'_>) -> Option<std::ops::Range<usize>> {
    let wrapper = missing.parent()?;
    let call = wrapper.parent()?;
    let tag = wrapper.named_child(0)?;
    let types = tag.child_by_field_name("type_arguments")?;
    (missing.is_missing()
        && missing.kind() == "!"
        && wrapper.kind() == "non_null_expression"
        && call.kind() == "call_expression"
        && call.child_by_field_name("function")? == wrapper
        && call.child_by_field_name("arguments")?.kind() == "template_string"
        && tag.kind() == "instantiation_expression"
        && types.kind() == "type_arguments"
        && !types.has_error()
        && types.end_byte() == missing.start_byte())
    .then(|| types.byte_range())
}

fn parse_source(parser: &mut Parser, file: &str, source: &str) -> Result<Tree> {
    const INVALID: &str = "syntax error or unsupported syntax";
    let tree = parser.parse(source, None).context("parse cancelled")?;
    let typescript = matches!(
        file.rsplit_once('.').map(|(_, ext)| ext),
        Some("ts" | "tsx" | "cts" | "mts")
    );
    let (tree, recovered) = if typescript {
        import_query::recover(parser, tree, source)?
    } else {
        (tree, None)
    };
    if !tree.root_node().has_error() {
        return Ok(tree);
    }
    if file.ends_with(".swift") {
        return swift_names::recover(parser, tree, source);
    }
    ensure!(typescript, INVALID);
    // Retry once, only when every error is a recognized grammar artifact.
    // Preserve byte positions and line endings for consumers of the original source.
    let mut ranges = Vec::new();
    let mut ampersands = Vec::new();
    let mut invalid = false;
    visit(tree.root_node(), |node| {
        if node.is_error() || node.is_missing() {
            if let Some(range) = tag_types(node) {
                ranges.push(range);
            } else if file.ends_with(".tsx")
                && node.is_error()
                && node
                    .parent()
                    .is_some_and(|parent| parent.kind() == "jsx_element")
                && source.as_bytes()[node.byte_range()].starts_with(b"& ")
            {
                // TSX can mistake ordinary text for an unfinished entity.
                // Change only the ampersand and prove it was text after retry.
                ampersands.push(node.start_byte());
            } else {
                invalid = true;
            }
        }
    });
    ensure!(
        !invalid && (!ranges.is_empty() || !ampersands.is_empty()),
        INVALID
    );
    // Keep any disambiguated import queries on this second retry.
    let mut bytes = recovered.unwrap_or_else(|| source.as_bytes().to_vec());
    for range in ranges {
        for byte in &mut bytes[range] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
    }
    for &offset in &ampersands {
        bytes[offset] = b'_';
    }
    let retry = parser.parse(&bytes, None).context("parse cancelled")?;
    ensure!(!retry.root_node().has_error(), INVALID);
    if !ampersands.is_empty() {
        // Both traversals are in source order. Never accept a replacement
        // inside an attribute, a JavaScript expression or a tag.
        let mut pending = ampersands.into_iter().peekable();
        visit(retry.root_node(), |node| {
            if node.kind() == "jsx_text" {
                while pending
                    .next_if(|offset| node.byte_range().contains(offset))
                    .is_some()
                {}
            }
        });
        ensure!(pending.next().is_none(), INVALID);
    }
    Ok(retry)
}

fn context(mut n: Node, source: &str) -> Option<String> {
    while let Some(parent) = n.parent() {
        if matches!(
            parent.kind(),
            "function_declaration"
                | "method_definition"
                | "variable_declarator"
                | "class_declaration"
        ) && let Some(name) = parent.child_by_field_name("name")
            && matches!(
                name.kind(),
                "identifier" | "property_identifier" | "type_identifier"
            )
        {
            return Some(source[name.byte_range()].to_owned());
        }
        n = parent;
    }
    None
}

impl AnalyzerAdapter for WebSyntax {
    fn supports(&self, file: &str) -> bool {
        grammar(file).is_some()
    }
    fn analyze(&mut self, file: &str, source: &str, config: &Config) -> Result<Vec<Finding>> {
        self.inspect(file, source, config, |_| {})
    }
}

impl WebSyntax {
    fn inspect(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        mut observe: impl FnMut(Node),
    ) -> Result<Vec<Finding>> {
        let language = grammar(file).context("unsupported file type")?;
        self.parser.set_language(&language)?;
        let tree = parse_source(&mut self.parser, file, source)?;
        let bindings = focused::Bindings::collect(tree.root_node(), file, source, config);
        let mut findings = Vec::new();
        let mut counts = HashMap::<String, usize>::new();
        visit(tree.root_node(), |node| {
            observe(node);
            let Some(rule) = check(node, source, bindings.as_ref())
                .or_else(|| policy::check(node, source, config))
            else {
                return;
            };
            if config.disabled_rules.iter().any(|r| r == rule.id) {
                return;
            }
            let symbol = context(node, source);
            let mut tokens = vec![rule.id, file, symbol.as_deref().unwrap_or("")];
            if matches!(rule.category, Category::Security) {
                // Keep literal values and child expressions out of policy fingerprints.
                tokens.push(node.kind());
            } else {
                visit(node, |part| {
                    if part.child_count() == 0 && !part.is_extra() {
                        tokens.push(&source[part.byte_range()]);
                    }
                });
            }
            let key = fingerprint(tokens);
            let count = counts.entry(key.clone()).or_default();
            let id = fingerprint([key.as_str(), &count.to_string()]);
            *count += 1;
            findings.push(Finding {
                dependency: None,
                id,
                rule_id: rule.id.into(),
                layer: Layer::Deterministic,
                category: rule.category,
                severity: rule.severity,
                confidence: 1.0,
                location: Location {
                    file: file.to_owned(),
                    start_line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    symbol,
                    route: None,
                },
                title: rule.title,
                evidence: rule.evidence.into(),
                impact: rule.impact,
                patch: None,
                promotable_to_rule: None,
            });
        });
        Ok(findings)
    }
}
