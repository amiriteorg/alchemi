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

/// The value of a setting that is named like a credential, if it is written out.
pub(super) fn credential<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let name = match n.kind() {
        "variable_declarator" => n.child_by_field_name("name")?,
        "pair" => n.child_by_field_name("key")?,
        _ => return None,
    };
    let key = match name.kind() {
        "identifier" | "property_identifier" => &source[name.byte_range()],
        "string" => literal(name, source)?,
        _ => return None,
    };
    let known = key.len() <= 32
        && matches!(
            key.to_ascii_lowercase().replace(['_', '-'], "").as_str(),
            "password" | "clientsecret" | "accesstoken" | "authtoken" | "apikey" | "privatekey"
        );
    let value = n.child_by_field_name("value").filter(|_| known)?;
    (!literal(value, source)?.trim().is_empty()).then_some(value)
}

/// A credential as it is written and as the program sees it.
pub(super) fn spellings(value: Node, source: &str) -> Option<[String; 2]> {
    // A program sees one kind of line end.
    let written = literal(value, source)?.replace("\r\n", "\n");
    let mut seen = String::new();
    let mut rest = written.chars();
    while let Some(c) = rest.next() {
        if c != '\\' {
            seen.push(c);
            continue;
        }
        let code = |digits: &str| {
            u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32)
        };
        let hex = |rest: &mut std::str::Chars, n| -> Option<char> {
            let digits: String = rest.clone().take(n).collect();
            let c = code(&digits).filter(|_| digits.len() == n)?;
            rest.nth(n - 1);
            Some(c)
        };
        seen.extend(match rest.next() {
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some('b') => Some('\u{8}'),
            Some('f') => Some('\u{c}'),
            Some('v') => Some('\u{b}'),
            Some('0') => Some('\0'),
            Some('x') => hex(&mut rest, 2),
            Some('u') if rest.as_str().starts_with('{') => {
                let digits: String = rest.by_ref().skip(1).take_while(|c| *c != '}').collect();
                code(&digits)
            }
            Some('u') => hex(&mut rest, 4),
            // The text goes on in the next line.
            Some('\n') => None,
            other => other,
        });
    }
    Some([written, seen])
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
            credential(n, source)?;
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

#[cfg(test)]
mod tests {
    use crate::WebSyntax;

    /// The line and both spellings of each credential.
    fn credentials(file: &str, source: &str) -> Vec<(usize, String, String)> {
        let found = WebSyntax::default().credentials(file, source).unwrap();
        let shown = found.into_iter().map(|one| {
            let [written, seen] = one.values;
            (one.line, written, seen)
        });
        shown.collect()
    }

    fn seen(value: &str) -> String {
        let found = credentials("a.js", &format!("const apiKey = {value};\n"));
        assert_eq!(found.len(), 1, "{value}");
        found[0].2.clone()
    }

    #[test]
    fn a_value_is_what_the_program_sees() {
        assert_eq!(seen(r#"'plain "text"'"#), "plain \"text\"");
        assert_eq!(seen(r"'\n\t\r\b\f\v\0'"), "\n\t\r\u{8}\u{c}\u{b}\0");
        assert_eq!(seen(r#"'\'\"\\\`\$\q'"#), "'\"\\`$q");
        assert_eq!(seen(r"'\x41\u0042\u{43}\u{1f600}'"), "ABC\u{1f600}");
        assert_eq!(seen("'one\\\ntwo\\\r\nthree'"), "onetwothree");
        assert_eq!(seen("`one\r\n  two\\n$`"), "one\n  two\n$");
        // What no program accepts must not stop the search.
        assert_eq!(seen(r"`\u{110000}\xZZ\u12`"), "ZZ12");
    }

    #[test]
    fn a_script_that_does_not_parse_still_has_its_credentials() {
        let source = "const apiKey = 'one';\nfunction (\nconst s = { password: 'two' };\n";
        let lines: Vec<_> = credentials("a.ts", source)
            .into_iter()
            .map(|(line, value, _)| (line, value))
            .collect();
        assert_eq!(lines, [(1, "one".into()), (3, "two".into())]);
    }

    #[test]
    fn it_finds_what_the_rule_reports() {
        let source = "const apiKey = 'a', other = 'b';\nlet x = { 'auth-token': `c`, password: '', Api_Key: ' ', apiKey: `d${x}`, privateKey: y, ['password']: 'e', \"PASSWORD\": \"f\" };\nx.password = 'g';\nclass A { password = 'h' }\n";
        let values: Vec<_> = credentials("a.js", source)
            .into_iter()
            .map(|(line, value, _)| (line, value))
            .collect();
        assert_eq!(values, [(1, "a".into()), (2, "c".into()), (2, "f".into())]);
    }
}
