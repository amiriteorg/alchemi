//! Local syntax policies. Never infer runtime data flow or access rights.
use super::{Category, Config, Node, Rule, Severity};

pub(super) const CODE: &str = "alchemi.security.dynamic-code";
pub(super) const HTML: &str = "alchemi.security.dynamic-html";
pub(super) const LITERAL: &str = "alchemi.security.credential-literal";
pub(super) const DIGEST: &str = "alchemi.security.legacy-digest";
pub(super) const GUARD: &str = "alchemi.security.route-guard";

fn literal<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    match node.kind() {
        "string" => (),
        "template_string" => {
            let mut cursor = node.walk();
            if node
                .named_children(&mut cursor)
                .any(|n| n.kind() == "template_substitution")
            {
                return None;
            }
        }
        _ => return None,
    }
    let raw = &source[node.byte_range()];
    raw.get(1..raw.len().checked_sub(1)?)
}

fn policy(
    id: &'static str,
    title: &'static str,
    evidence: &'static str,
    impact: &'static str,
) -> Rule {
    Rule {
        id,
        title,
        evidence,
        impact,
        category: Category::Security,
        severity: Severity::Medium,
    }
}

pub(super) fn check(n: Node, source: &str, config: &Config) -> Option<Rule> {
    let text = |node: Node| &source[node.byte_range()];
    match n.kind() {
        "variable_declarator" | "pair" => {
            let name = n
                .child_by_field_name("name")
                .or_else(|| n.child_by_field_name("key"))?;
            let key = match name.kind() {
                "identifier" | "property_identifier" => text(name),
                "string" => literal(name, source)?,
                _ => return None,
            };
            if key.len() > 32
                || !matches!(
                    key.to_ascii_lowercase().replace(['_', '-'], "").as_str(),
                    "password"
                        | "clientsecret"
                        | "accesstoken"
                        | "authtoken"
                        | "apikey"
                        | "privatekey"
                )
                || literal(n.child_by_field_name("value")?, source)?
                    .trim()
                    .is_empty()
            {
                return None;
            }
            Some(policy(
                LITERAL,
                "Move credential settings out of source",
                "A credential-like setting has a nonempty string literal.",
                "Use runtime configuration for credentials. Check whether the literal is sample data.",
            ))
        }
        "assignment_expression" => {
            let left = n.child_by_field_name("left")?;
            if left.kind() != "member_expression"
                || !matches!(
                    text(left.child_by_field_name("property")?),
                    "innerHTML" | "outerHTML"
                )
                || literal(n.child_by_field_name("right")?, source).is_some()
            {
                return None;
            }
            Some(policy(
                HTML,
                "Review dynamic HTML assignment",
                "An HTML property is assigned a nonliteral expression.",
                "Use textContent for plain text or verify that the markup is sanitized.",
            ))
        }
        "call_expression" | "new_expression" => {
            let call = n.kind() == "call_expression";
            let target = if call {
                super::callee(n)?
            } else {
                n.child_by_field_name("constructor")?
            };
            let args = n.child_by_field_name("arguments")?;
            if args.kind() != "arguments" {
                return None;
            }
            let mut cursor = args.walk();
            let mut values = args.named_children(&mut cursor).filter(|v| !v.is_extra());
            let first = values.next()?;
            if target.kind() == "identifier"
                && (text(target) == "Function" || (call && text(target) == "eval"))
            {
                return Some(policy(
                    CODE,
                    "Avoid dynamic JavaScript evaluation",
                    "A direct eval or Function expression takes a code argument.",
                    "Prefer a data parser or an explicit mapping to known functions.",
                ));
            }
            if !call || target.kind() != "member_expression" {
                return None;
            }
            let receiver = text(target.child_by_field_name("object")?);
            let method = text(target.child_by_field_name("property")?);
            match (receiver, method) {
                ("crypto", "createHash") | ("crypto.subtle", "digest") => {
                    let name = literal(first, source)?;
                    if name.len() > 5
                        || !matches!(name.to_ascii_lowercase().as_str(), "md5" | "sha1" | "sha-1")
                    {
                        return None;
                    }
                    Some(policy(
                        DIGEST,
                        "Review legacy digest selection",
                        "The digest algorithm is explicitly set to MD5 or SHA-1.",
                        "Review compatibility requirements and choose a modern digest for integrity checks.",
                    ))
                }
                (
                    "app" | "router",
                    "get" | "post" | "put" | "patch" | "delete" | "all" | "head" | "options",
                ) => {
                    let guard = config.required_route_guard.as_deref()?;
                    literal(first, source)?;
                    let mut previous = values.next()?;
                    for value in values {
                        if previous.kind() == "identifier" && text(previous) == guard {
                            return None;
                        }
                        previous = value;
                    }
                    Some(policy(
                        GUARD,
                        "Check the configured route middleware",
                        "A literal route registration omits the required middleware before the handler.",
                        "Verify the route policy and register the guard explicitly. Global middleware is outside this check.",
                    ))
                }
                _ => None,
            }
        }
        _ => None,
    }
}
