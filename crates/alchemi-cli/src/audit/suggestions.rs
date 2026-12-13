//! Turn current right-side ranges into an in-memory, reversible edit.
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

fn prepare(files: &Files, proposal: &Proposal) -> Result<Suggestion> {
    let path = proposal.file.clone();
    ensure!(edits::eligible(&path), "unsupported suggestion target");
    let source = files
        .get(&path)
        .context("suggestion target outside project snapshot")?;
    let text = replacement(source, proposal.line, proposal.end, &proposal.replacement)
        .context("unsupported or unchanged suggestion")?;
    let diff = edits::canonical(files, &Files::from([(path.clone(), text)]))?;
    Ok(Suggestion {
        comment_id: proposal.id.clone(),
        source: proposal.source,
        file: path,
        line: proposal.line,
        end_line: proposal.end,
        diff_id: fingerprint([diff.as_str()]),
    })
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
        if let Ok(item) = prepare(files, &proposal) {
            previews.push(item);
        }
    }
    Ok(previews)
}

pub(super) struct Selection {
    pub items: Vec<Suggestion>,
    proposals: Vec<Proposal>,
}

impl Selection {
    pub fn new(files: &Files, mut available: Vec<Proposal>, ids: &[u64]) -> Result<Self> {
        ensure!(
            (1..=4).contains(&ids.len()),
            "select one to four suggestions"
        );
        let mut proposals = Vec::new();
        let mut items = Vec::new();
        for id in ids {
            let key = id.to_string();
            let index = available
                .iter()
                .position(|p| p.id == key)
                .context("missing, unsupported or repeated suggestion")?;
            let proposal = available.swap_remove(index);
            items.push(prepare(files, &proposal)?);
            proposals.push(proposal);
        }
        // Edit bottom-up so a multiline replacement cannot shift another range.
        proposals.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| b.line.cmp(&a.line)));
        for pair in proposals.windows(2) {
            ensure!(
                pair[0].file != pair[1].file || pair[1].end < pair[0].line,
                "suggestions overlap in the original file"
            );
        }
        Ok(Self { items, proposals })
    }

    pub fn compose(&self, files: &Files, omit: Option<&str>) -> Result<Files> {
        let mut changed = Files::new();
        for p in &self.proposals {
            if Some(p.id.as_str()) == omit {
                continue;
            }
            let source = changed.get(&p.file).unwrap_or(&files[&p.file]);
            let text = replacement(source, p.line, p.end, &p.replacement)
                .context("could not combine selected suggestions")?;
            changed.insert(p.file.clone(), text);
        }
        ensure!(
            changed.iter().all(|(path, text)| text != &files[path]),
            "suggestions cancel out"
        );
        Ok(changed)
    }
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
