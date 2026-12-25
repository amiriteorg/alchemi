//! Local syntax checks. No target code, packages or configuration scripts are run.
mod bounded;
pub mod cases;
pub mod challenge;
pub mod contracts;
mod distinct;
pub mod examples;
mod focused;
mod gaps;
mod handlers;
pub mod index;
pub mod memory;
pub mod offers;
pub mod openapi;
mod policy;
pub mod python;
pub mod repair;
pub mod reports;
pub mod review;
mod rust_code;
mod rust_links;
mod rust_measurements;
pub mod rust_returns;
mod rust_syntax;
pub mod schema;
pub mod sites;
pub mod specialists;
mod swift_names;
pub mod uses;
mod web_snapshots;

use alchemi_core::{Category, Config, Finding, Layer, Location, Severity, fingerprint};
use anyhow::{Context, Result, ensure};
use bounded::{TIME, parse};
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

const INVALID: &str = "syntax error or unsupported syntax";

fn parse_source(parser: &mut Parser, file: &str, source: &str) -> Result<Tree> {
    let tree = parse(parser, source.as_bytes(), TIME).context(INVALID)?;
    if let Some(script) = gaps::Script::of(file) {
        return script.close(parser, tree, source);
    }
    if !tree.root_node().has_error() {
        return Ok(tree);
    }
    ensure!(file.ends_with(".swift"), INVALID);
    swift_names::recover(parser, tree, source)
}

/// Everything around a node, from the inside out. `Node::parent` searches from
/// the root, so a loop with it takes far too long in deeply nested input.
fn above<'t>(root: Node<'t>, node: Node<'t>) -> impl Iterator<Item = Node<'t>> {
    let next = |at: &Node<'t>| at.child_with_descendant(node).filter(|n| *n != node);
    let first = (root != node).then_some(root);
    let path: Vec<_> = std::iter::successors(first, next).collect();
    path.into_iter().rev()
}

fn context(root: Node, node: Node, source: &str) -> Option<String> {
    above(root, node).find_map(|parent| {
        let named = matches!(
            parent.kind(),
            "function_declaration"
                | "method_definition"
                | "variable_declarator"
                | "class_declaration"
        );
        let name = parent.child_by_field_name("name").filter(|_| named)?;
        matches!(
            name.kind(),
            "identifier" | "property_identifier" | "type_identifier"
        )
        .then(|| source[name.byte_range()].to_owned())
    })
}

impl AnalyzerAdapter for WebSyntax {
    fn supports(&self, file: &str) -> bool {
        grammar(file).is_some()
    }
    fn analyze(&mut self, file: &str, source: &str, config: &Config) -> Result<Vec<Finding>> {
        self.inspect(file, source, config, |_, _| {})
    }
}

/// A credential that a script holds, for a search in memory. Never let the
/// value leave the process.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Credential {
    pub line: usize,
    /// As it is written, and as the program sees it.
    pub values: [String; 2],
}

impl WebSyntax {
    /// Every literal that the credential rule reports. A script that does not
    /// parse has them too, because its test still runs and says what it holds.
    pub fn credentials(&mut self, file: &str, source: &str) -> Result<Vec<Credential>> {
        let language = grammar(file).context("unsupported file type")?;
        self.parser.set_language(&language)?;
        let tree = match parse_source(&mut self.parser, file, source) {
            Ok(tree) => tree,
            Err(_) => parse(&mut self.parser, source.as_bytes(), TIME).context(INVALID)?,
        };
        let mut found = Vec::new();
        visit(tree.root_node(), |node| {
            let value = policy::credential(node, source);
            if let Some(values) = value.and_then(|value| policy::spellings(value, source)) {
                let line = node.start_position().row + 1;
                found.push(Credential { line, values });
            }
        });
        Ok(found)
    }

    fn inspect(
        &mut self,
        file: &str,
        source: &str,
        config: &Config,
        mut observe: impl FnMut(Node, Node),
    ) -> Result<Vec<Finding>> {
        let language = grammar(file).context("unsupported file type")?;
        self.parser.set_language(&language)?;
        let tree = parse_source(&mut self.parser, file, source)?;
        let root = tree.root_node();
        let bindings = focused::Bindings::new(root, file, source, config);
        let mut findings = Vec::new();
        let mut counts = HashMap::<String, usize>::new();
        visit(root, |node| {
            observe(root, node);
            let Some(rule) = check(node, source, bindings.as_ref())
                .or_else(|| policy::check(node, source, config))
            else {
                return;
            };
            if config.disabled_rules.iter().any(|r| r == rule.id) {
                return;
            }
            let symbol = context(root, node, source);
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
