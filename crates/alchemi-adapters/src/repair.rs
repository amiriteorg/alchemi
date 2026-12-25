//! Candidate edits for observed failures. These are never proofs of correctness.
use super::{Config, WebSyntax};
use anyhow::Result;
use std::ops::Range;

pub struct Edit {
    pub span: Range<usize>,
    pub replacement: String,
}

impl WebSyntax {
    /// Only copy when the call result is consumed. Copying an unused
    /// in-place sort would silently discard the result.
    pub fn copying_calls(&mut self, file: &str, source: &str) -> Result<Vec<Edit>> {
        let mut edits = vec![];
        self.inspect(file, source, &Config::default(), |_, n| {
            if n.kind() == "call_expression"
                && edits.len() < 6
                && n.parent().is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "return_statement"
                            | "arrow_function"
                            | "subscript_expression"
                            | "variable_declarator"
                    )
                })
                && let Some(f) = n.child_by_field_name("function")
                && f.kind() == "member_expression"
                && let Some(prop) = f.child_by_field_name("property")
                && matches!(&source[prop.byte_range()], "sort" | "reverse")
                && let Some(obj) = f.child_by_field_name("object")
                && obj.kind() == "identifier"
            {
                edits.push(Edit {
                    span: obj.byte_range(),
                    replacement: format!("{}.slice()", &source[obj.byte_range()]),
                });
            }
        })?;
        Ok(edits)
    }

    /// Look for a comparison at the failing numeric input, or a stale form property.
    pub fn candidates(
        &mut self,
        file: &str,
        source: &str,
        numbers: &[f64],
        form: bool,
    ) -> Result<Vec<Edit>> {
        let mut edits = vec![];
        self.inspect(file, source, &Config::default(), |_, node| {
            if edits.len() >= 6 {
                return;
            }
            if node.kind() == "binary_expression" && !numbers.is_empty() {
                let Some(op) = node.child_by_field_name("operator") else {
                    return;
                };
                let replacement = match &source[op.byte_range()] {
                    ">" => ">=",
                    "<" => "<=",
                    ">=" => ">",
                    "<=" => "<",
                    _ => return,
                };
                if ["left", "right"]
                    .iter()
                    .filter_map(|field| node.child_by_field_name(field))
                    .any(|operand| {
                        operand.kind() == "number"
                            && source[operand.byte_range()]
                                .parse::<f64>()
                                .is_ok_and(|n| numbers.contains(&n))
                    })
                {
                    edits.push(Edit {
                        span: op.byte_range(),
                        replacement: replacement.into(),
                    });
                }
            } else if form
                && node.kind() == "member_expression"
                && let Some(prop) = node.child_by_field_name("property")
            {
                let replacement = match &source[prop.byte_range()] {
                    "defaultValue" => "value",
                    "defaultChecked" => "checked",
                    _ => return,
                };
                if node.parent().is_some_and(|p| {
                    p.child_by_field_name("left") == Some(node)
                        && matches!(
                            p.kind(),
                            "assignment_expression" | "augmented_assignment_expression"
                        )
                }) {
                    return;
                }
                edits.push(Edit {
                    span: prop.byte_range(),
                    replacement: replacement.into(),
                });
            }
        })?;
        edits.sort_by_key(|edit| edit.span.start);
        Ok(edits)
    }
}

/// Restrict CSS proposals to simple pixel declarations matching observed overflow.
pub fn widths(source: &str, widths: &[u32]) -> Vec<Edit> {
    if widths.is_empty() {
        return vec![];
    }
    let mut edits = vec![];
    let mut comment = false;
    let mut quote = None;
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() && edits.len() < 6 {
        let c = bytes[i];
        if comment {
            if bytes[i..].starts_with(b"*/") {
                comment = false;
                i += 1;
            }
        } else if let Some(q) = quote {
            if c == b'\\' {
                i += 1;
            } else if c == q {
                quote = None;
            }
        } else if c == b'\'' || c == b'"' {
            quote = Some(c);
        } else if bytes[i..].starts_with(b"/*") {
            comment = true;
            i += 1;
        } else if matches!(c, b'{' | b';') {
            let rest = source[i + 1..].trim_start();
            if let Some(val) = rest
                .strip_prefix("width")
                .and_then(|v| v.trim_start().strip_prefix(':'))
                .map(str::trim_start)
            {
                let digits = val.bytes().take_while(u8::is_ascii_digit).count();
                if let Ok(px) = val[..digits].parse::<u32>()
                    && widths.contains(&px)
                    && val[digits..]
                        .strip_prefix("px")
                        .is_some_and(|s| s.trim_start().starts_with([';', '}']))
                {
                    let start = source.len() - val.len();
                    edits.push(Edit {
                        span: start..start + digits + 2,
                        replacement: format!("min({px}px, 100%)"),
                    });
                }
            }
        }
        i += 1;
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proposals_are_anchored_to_evidence_and_ignore_comments() {
        let src = "// a > 9\nconst q = 'input.defaultValue'; input.defaultValue = 'x'; return input.defaultValue > 9 && n < 7;";
        let edits = WebSyntax::default()
            .candidates("a.js", src, &[9.0], true)
            .unwrap();
        let changes: Vec<_> = edits
            .iter()
            .map(|e| (&src[e.span.clone()], e.replacement.as_str()))
            .collect();
        assert_eq!(changes, [("defaultValue", "value"), (">", ">=")]);
        let css = r#"/* a { width: 510px; } */ b { content: "{ width: 510px;"; min-width: 510px; width: 510px; }"#;
        assert_eq!(widths(css, &[510]).len(), 1);
        assert!(widths(css, &[520]).is_empty());
    }
}
