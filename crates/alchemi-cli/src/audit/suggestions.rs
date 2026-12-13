//! Turn one current right-side range into an in-memory, reversible edit.
use super::{Files, edits};
use alchemi_adapters::reports::Proposal;
use alchemi_core::{audit::Suggestion, fingerprint};
use anyhow::{Context, Result, ensure};

fn replacement(source: &str, first: usize, last: usize, value: &str) -> Option<String> {
    if source.contains(['\r', '\0']) || first == 0 || last < first {
        return None;
    }
    let mut lines = source.split_inclusive('\n');
    let start = lines.by_ref().take(first - 1).map(str::len).sum::<usize>();
    let mut end = start;
    for _ in first..=last {
        end += lines.next()?.len();
    }
    let mut result = String::from(&source[..start]);
    result.push_str(value);
    if source[..end].ends_with('\n') {
        result.push('\n');
    }
    result.push_str(&source[end..]);
    (result != source).then_some(result)
}

pub(super) fn prepare(files: &Files, proposal: Proposal) -> Result<(Suggestion, String)> {
    let path = proposal.file;
    ensure!(edits::eligible(&path), "unsupported suggestion target");
    let source = files
        .get(&path)
        .context("suggestion target outside project snapshot")?;
    let text = replacement(source, proposal.line, proposal.end, &proposal.replacement)
        .context("unsupported or unchanged suggestion")?;
    let diff = edits::canonical(files, &Files::from([(path.clone(), text)]))?;
    let item = Suggestion {
        comment_id: proposal.id,
        source: proposal.source,
        file: path,
        line: proposal.line,
        end_line: proposal.end,
        diff_id: fingerprint([diff.as_str()]),
    };
    Ok((item, diff))
}

pub(super) fn previews(files: &Files, items: Vec<Proposal>) -> Result<Vec<Suggestion>> {
    let mut budget = 64 * 1024 * 1024usize;
    let mut previews = vec![];
    for proposal in items {
        if let Some(source) = files.get(&proposal.file) {
            budget = budget
                .checked_sub(source.len())
                .context("suggestion targets exceed 64 MiB combined")?;
        }
        // A non-applicable comment remains visible as an ordinary finding.
        if let Ok((item, _)) = prepare(files, proposal) {
            previews.push(item);
        }
    }
    Ok(previews)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_range_preserves_neighbors_and_terminal_newline() {
        for (src, i, j, repl, result) in [
            ("a\nb\nc\nd\n", 2, 3, "x", "a\nx\nd\n"),
            ("a\nb", 2, 2, "x\ny", "a\nx\ny"),
            ("a\nb\n", 1, 2, "x\n", "x\n\n"),
            ("🍋\nb", 2, 2, "  c", "🍋\n  c"),
        ] {
            assert_eq!(replacement(src, i, j, repl).as_deref(), Some(result));
        }
        assert!(replacement("a\n", 1, 2, "x").is_none());
        assert!(replacement("a\n", 1, 1, "a").is_none());
        assert!(replacement("a\r\n", 1, 1, "b").is_none());
    }
}
