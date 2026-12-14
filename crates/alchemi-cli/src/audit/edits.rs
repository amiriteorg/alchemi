//! Strict patch input and canonical output. Never use a patch path for filesystem I/O.
use super::{execute::Files, graph};
use crate::{patch, sources};
use anyhow::{Context, Result, ensure};
use std::fmt::Write;

pub const MAX_PATCH: usize = 65536;
pub const MAX_FILES: usize = 4;

pub fn eligible(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    sources::valid_relative_path(file)
        && !graph::test_candidate(&lower)
        && !graph::declaration(&lower)
        && !file
            .split('/')
            .any(|p| p.starts_with('.') || p.ends_with(' ') || p.starts_with(' '))
        && file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/ -_.".contains(&c))
        && matches!(
            file.rsplit_once('.').map(|s| s.1),
            Some(
                "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts" | "html" | "css" | "py"
            )
        )
}

fn sections(input: &str) -> Result<Vec<&str>> {
    ensure!(
        !input.is_empty() && input.len() <= MAX_PATCH && !input.contains('\0'),
        "invalid patch size or content"
    );
    let mut start = 0;
    let mut parts = vec![];
    for (pos, _) in input.match_indices("\ndiff --git ") {
        ensure!(parts.len() + 1 < MAX_FILES, "too many patch targets");
        parts.push(&input[start..=pos]);
        start = pos + 1;
    }
    parts.push(&input[start..]);
    Ok(parts)
}

pub fn parse(input: &str, original: &Files) -> Result<Files> {
    let mut edits = Files::new();
    for section in sections(input)? {
        let mut lines = section.lines();
        let mut header = lines.next().context("missing target")?;
        if header.starts_with("diff --git ") {
            header = lines.next().context("missing patch header")?;
            if header.starts_with("index ") {
                header = lines.next().context("missing file header")?;
            }
        }
        let name = header
            .strip_prefix("--- a/")
            .context("invalid target header")?;
        ensure!(
            eligible(name) && !edits.contains_key(name),
            "unsupported or repeated source target"
        );
        let text = original
            .get(name)
            .context("patch target absent from snapshot")?;
        let candidate = patch::apply(name, text, section)
            .map_err(|_| anyhow::anyhow!("patch did not apply exactly"))?;
        edits.insert(name.into(), candidate.text);
    }
    Ok(edits)
}

fn body(output: &mut String, prefix: char, lines: &[&str]) {
    for line in lines {
        output.push(prefix);
        output.push_str(line);
        if !line.ends_with('\n') {
            output.push_str("\n\\ No newline at end of file\n");
        }
    }
}

fn position(offset: usize, len: usize) -> usize {
    offset + usize::from(len > 0)
}

// Reconstruct the verified bytes from the two snapshots. No caller-supplied headers survive.
pub fn canonical(original: &Files, edits: &Files) -> Result<String> {
    ensure!(
        !edits.is_empty() && edits.len() <= MAX_FILES,
        "invalid repair target count"
    );
    let mut out = String::new();
    for (name, text) in edits {
        ensure!(eligible(name), "invalid repair target");
        let old: Vec<_> = original
            .get(name)
            .context("missing repair target")?
            .split_inclusive('\n')
            .collect();
        let new: Vec<_> = text.split_inclusive('\n').collect();
        let front = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let back = old[front..]
            .iter()
            .rev()
            .zip(new[front..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let start = front.saturating_sub(3);
        let tail = back.min(3);
        let left = old.len() - back;
        let right = new.len() - back;
        let removed = left + tail - start;
        let added = right + tail - start;
        writeln!(
            out,
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}"
        )?;
        writeln!(
            out,
            "@@ -{},{removed} +{},{added} @@",
            position(start, removed),
            position(start, added)
        )?;
        body(&mut out, ' ', &old[start..front]);
        body(&mut out, '-', &old[front..left]);
        body(&mut out, '+', &new[front..right]);
        body(&mut out, ' ', &old[left..left + tail]);
        ensure!(out.len() <= MAX_PATCH, "canonical patch exceeds 64 KiB");
    }
    ensure!(&parse(&out, original)? == edits, "patch round trip failed");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn files(a: &str, b: &str) -> Files {
        Files::from([("a.js".into(), a.into()), ("dir/b.py".into(), b.into())])
    }
    #[test]
    fn canonical_handles_empty_context_and_final_newlines() {
        let before = files("", "old\nlast");
        let after = files("first", "new\nlast");
        for (src, dst) in [(&before, &after), (&after, &before)] {
            let patch = canonical(src, dst).unwrap();
            assert_eq!(parse(&patch, src).unwrap(), *dst);
            assert!(parse(&format!("{patch}{patch}"), src).is_err());
        }
    }

    #[test]
    fn rejects_test_files_and_hidden_content() {
        for file in [
            "__tests__/x.js",
            "a.spec.ts",
            "src/e2e/run.mjs",
            "src/test-price.js",
            "src/cart.cy.ts",
            "src/api.d.mts",
            "src/.a.mjs",
            "src/../b.ts",
            "scripts/test.py",
            "tests/unit.py",
            "app_test.py",
            "test_cart.py",
            "data.json",
            "a.js\n",
        ] {
            assert!(!eligible(file), "{file}");
        }
    }
}
