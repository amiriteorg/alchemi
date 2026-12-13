//! Local syntax checks. No target code, packages or configuration scripts are run.
pub mod challenge;
mod distinct;
pub mod examples;
pub mod index;
pub mod openapi;
mod policy;
pub mod python;
pub mod repair;
pub mod reports;
pub mod review;
mod rust_links;
pub mod schema;
pub mod specialists;

use alchemi_core::{Category, Config, Finding, Layer, Location, Severity, fingerprint};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use tree_sitter::{Node, Parser};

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

fn check(node: Node, source: &str) -> Option<Rule> {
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
            let callee = node.child_by_field_name("function")?;
            if callee.kind() != "member_expression"
                || !matches!(
                    text(callee.child_by_field_name("object")?),
                    "test" | "it" | "describe"
                )
                || text(callee.child_by_field_name("property")?) != "only"
            {
                return None;
            }
            Some(Rule {
                id: ONLY,
                category: Category::Quality,
                severity: Severity::High,
                title: "Remove .only from the test selection",
                evidence: "A direct test, it or describe call uses .only.",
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
fn visit(root: Node, mut f: impl FnMut(Node)) {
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
        let tree = self.parser.parse(source, None).context("parse cancelled")?;
        ensure!(
            !tree.root_node().has_error(),
            "syntax error or unsupported syntax"
        );
        let mut findings = Vec::new();
        let mut counts = HashMap::<String, usize>::new();
        visit(tree.root_node(), |node| {
            observe(node);
            let Some(rule) = check(node, source).or_else(|| policy::check(node, source, config))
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
