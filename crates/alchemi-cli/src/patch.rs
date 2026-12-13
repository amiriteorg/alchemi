//! Strict single-file unified diffs. The path is checked as text and never opened.
use anyhow::{Context, Result, ensure};

fn range(token: &str, sign: char) -> Result<(usize, usize)> {
    let value = token.strip_prefix(sign).context("missing sign")?;
    let (start, count) = value.split_once(',').unwrap_or((value, "1"));
    let start = start.parse::<usize>()?;
    let count = count.parse::<usize>()?;
    // Empty ranges point after a line, nonempty ranges are one-based.
    let index = if count == 0 {
        start
    } else {
        start.checked_sub(1).context("invalid start")?
    };
    Ok((index, count))
}

pub struct Candidate {
    pub text: String,
    pub removed_lines: Vec<usize>,
}

pub fn apply(file: &str, source: &str, diff: &str) -> Result<Candidate> {
    ensure!(
        diff.len() <= 65536 && !diff.contains('\0'),
        "invalid diff size or data"
    );
    let mut lines = diff.split_inclusive('\n').peekable();
    if lines.peek().is_some_and(|l| l.starts_with("diff --git ")) {
        ensure!(
            lines.next() == Some(format!("diff --git a/{file} b/{file}\n").as_str()),
            "wrong Git target"
        );
        if lines.peek().is_some_and(|l| l.starts_with("index ")) {
            lines.next();
        }
    }
    ensure!(
        lines.next() == Some(format!("--- a/{file}\n").as_str())
            && lines.next() == Some(format!("+++ b/{file}\n").as_str()),
        "wrong patch target"
    );

    let original: Vec<_> = source.split_inclusive('\n').collect();
    let mut output = String::new();
    let mut removed_lines = Vec::new();
    let (mut old, mut new) = (0, 0);
    while let Some(header) = lines.next() {
        let header = header.strip_prefix("@@ ").context("expected hunk")?;
        let (ranges, _) = header
            .split_once(" @@")
            .context("missing hunk terminator")?;
        let (left, right) = ranges.split_once(' ').context("missing ranges")?;
        let (start, removed) = range(left, '-')?;
        let (target, added) = range(right, '+')?;
        ensure!(
            start >= old && start <= original.len() && removed <= original.len() - start,
            "invalid old range"
        );
        ensure!(
            target >= new && target - new == start - old,
            "invalid new range"
        );
        ensure!(removed != 0 || added != 0, "empty hunk");
        for line in &original[old..start] {
            output.push_str(line);
        }
        old = start;
        new = target;
        let mut consumed = 0;
        let mut produced = 0;
        while consumed < removed || produced < added {
            let line = lines.next().context("missing hunk body")?;
            let (prefix, mut body) = line.split_at_checked(1).context("invalid line prefix")?;
            ensure!(matches!(prefix, " " | "-" | "+"), "unexpected line");
            if lines
                .peek()
                .is_some_and(|s| s.trim_end() == "\\ No newline at end of file")
            {
                lines.next();
                body = body.strip_suffix('\n').context("invalid EOF marker")?;
            }
            if prefix != "+" {
                ensure!(
                    consumed < removed && original.get(old) == Some(&body),
                    "context mismatch"
                );
                if prefix == "-" {
                    removed_lines.push(old + 1);
                }
                consumed += 1;
                old += 1;
            }
            if prefix != "-" {
                ensure!(
                    produced < added && (output.is_empty() || output.ends_with('\n')),
                    "invalid new line"
                );
                output.push_str(body);
                produced += 1;
                new += 1;
            }
        }
        ensure!(
            old == original.len() || output.is_empty() || output.ends_with('\n'),
            "premature EOF"
        );
    }
    for line in &original[old..] {
        output.push_str(line);
    }
    ensure!(
        source != output && output.len() <= 2 * 1024 * 1024,
        "unchanged or oversized candidate"
    );
    Ok(Candidate {
        text: output,
        removed_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const HEADER: &str = "--- a/a.js\n+++ b/a.js\n";

    #[test]
    fn exact_hunks_with_insertions_and_deletions() {
        let diff = format!(
            "diff --git a/a.js b/a.js\nindex abc..def 100644\n{HEADER}@@ -0,0 +1 @@\n+one\n@@ -2 +2,0 @@\n-three\n"
        );
        assert_eq!(
            apply("a.js", "two\nthree\nfour\n", &diff).unwrap().text,
            "one\ntwo\nfour\n"
        );
    }

    #[test]
    fn missing_final_newline() {
        let diff = format!("{HEADER}@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n");
        assert_eq!(apply("a.js", "a", &diff).unwrap().text, "b\n");
    }

    #[test]
    fn refuses_mismatches_excess_input_and_invalid_ranges() {
        for body in [
            "@@ -1 +1 @@\n-b\n+c\n",
            "@@ -1 +1 @@\n-a\n+c\nextra\n",
            "@@ -1 +1 @@\n a\n",
            "@@ -0 +1 @@\n-a\n+b\n",
            "@@ -1 +2 @@\n-a\n+b\n",
            "@@ -1,18446744073709551615 +1 @@\n-a\n+b\n",
            "@@ -1 +1 @@\nλ\n",
        ] {
            assert!(apply("a.js", "a\n", &format!("{HEADER}{body}")).is_err());
        }
    }
}
