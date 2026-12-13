//! Extract one literal replacement from a validated GitHub line comment.
//! No Markdown rendering or interpretation of surrounding prose.
use super::decode;
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::Value;

pub struct Proposal {
    pub id: String,
    pub source: &'static str,
    pub file: String,
    pub line: usize,
    pub end: usize,
    pub replacement: String,
}

// The enclosing importer already checked the author, revision, line range,
// side, comment kind, ID uniqueness and paths in these exact bytes.
pub(super) fn extract(data: &str) -> Result<Vec<Proposal>> {
    #[derive(Deserialize)]
    struct Comment {
        id: u64,
        user: Author,
        path: String,
        start_line: Option<usize>,
        line: usize,
        body: Option<Value>,
    }
    #[derive(Deserialize)]
    struct Author {
        login: String,
    }
    let mut items = vec![];
    for c in decode::<Vec<Comment>>(data)? {
        let Some(replacement) = c.body.as_ref().and_then(Value::as_str).and_then(block) else {
            continue;
        };
        ensure!(items.len() < 32, "select at most 32 suggestion blocks");
        items.push(Proposal {
            id: c.id.to_string(),
            source: super::imports::author(&c.user.login).0,
            file: c.path,
            line: c.start_line.unwrap_or(c.line),
            end: c.line,
            replacement,
        });
    }
    Ok(items)
}

fn block(body: &str) -> Option<String> {
    let text = body.replace("\r\n", "\n");
    if text.contains(['\r', '\0']) || text.contains("~~~") || text.contains("<!--") {
        return None;
    }
    let mut parts = text.split("```");
    let prefix = parts.next()?;
    let code = parts.next()?.strip_prefix("suggestion\n")?;
    let suffix = parts.next()?;
    if parts.next().is_some()
        || !(prefix.is_empty() || prefix.ends_with('\n'))
        || !(suffix.is_empty() || suffix.starts_with('\n'))
        || code.len() > 65_536
    {
        return None;
    }
    let replacement = code.strip_suffix('\n')?;
    (!replacement.trim().is_empty()).then(|| replacement.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_single_standalone_fence_can_supply_a_replacement() {
        assert_eq!(
            block("Prose\r\n```suggestion\r\n  a\r\nb\r\n```\r\nMore").as_deref(),
            Some("  a\nb")
        );
        for body in [
            "plain text",
            "```diff\n-x\n+y\n```",
            "  ```suggestion\nx\n```",
            "```suggestion\nx\n```\n```suggestion\ny\n```",
            "```suggestion\n\n```",
            "```suggestion\nx",
            "```suggestion\nx\n```suffix",
            "<!--\n```suggestion\nx\n```\n-->",
            "```suggestion\nx\0y\n```",
            "```suggestion:-1+1\nx\n```",
        ] {
            assert!(block(body).is_none());
        }
    }
}
