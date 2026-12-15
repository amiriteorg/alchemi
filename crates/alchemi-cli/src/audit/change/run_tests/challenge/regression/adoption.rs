//! Match a reviewed test to the only change in a local child commit.
use super::{Request, base, strengthen};
use crate::audit::change::run_tests::review;
use alchemi_core::fingerprint;
use anyhow::{Context, Result, ensure};
use std::path::Path;

fn generated(name: &str) -> bool {
    name.strip_prefix("test_alchemi_")
        .and_then(|s| s.strip_suffix(".py"))
        .is_some_and(|id| {
            id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

// Every ancestor must already be a tree. Only its object ID may differ.
// Comparing all siblings at each level also covers empty trees, gitlinks,
// modes and paths excluded from the execution snapshot.
fn descend(before: &str, after: &str, part: &str) -> Result<(String, String)> {
    let old = before.split_terminator('\0');
    let mut new = after.split_terminator('\0');
    let mut child = None;
    let message = "expected only one new test under an existing directory";
    for a in old {
        let b = new.next().context(message)?;
        if a == b {
            continue;
        }
        let tree = |entry: &str| {
            let (header, name) = entry.split_once('\t')?;
            if name != part {
                return None;
            }
            header.strip_prefix("040000 tree ").map(str::to_owned)
        };
        ensure!(child.is_none(), "{message}");
        child = Some((tree(a).context(message)?, tree(b).context(message)?));
    }
    ensure!(new.next().is_none(), "{message}");
    child.context(message)
}

fn addition(
    root: &Path,
    original: &str,
    head: &str,
    dir: Option<&str>,
) -> Result<(String, String)> {
    let commit = base::listing(root, &["cat-file", "commit", head])?;
    let mut headers = commit.lines().skip(1);
    ensure!(
        headers.next().and_then(|line| line.strip_prefix("parent ")) == Some(original)
            && headers
                .next()
                .is_some_and(|line| line.starts_with("author ")),
        "expected the approved commit as single parent"
    );
    let list = |id: &str| base::listing(root, &["ls-tree", "-z", id]);
    let (mut before, mut after) = (list(original)?, list(head)?);
    if let Some(path) = dir {
        for part in path.split('/') {
            let (a, b) = descend(&before, &after, part)?;
            (before, after) = (list(&a)?, list(&b)?);
        }
    }
    let mut existing = before.split_terminator('\0').peekable();
    let mut added = None;
    let message = "expected only one new test with regular mode 100644";
    for entry in after.split_terminator('\0') {
        if existing.next_if_eq(&entry).is_some() {
            continue;
        }
        let (header, file) = entry.split_once('\t').context(message)?;
        ensure!(added.is_none() && generated(file), "{message}");
        let oid = header.strip_prefix("100644 blob ").context(message)?;
        added = Some((file, oid));
    }
    ensure!(existing.next().is_none(), "{message}");
    let (file, oid) = added.context(message)?;
    let source = base::read_blobs(root, vec![(file, oid)], 64 * 1024)?
        .remove(file)
        .context(message)?;
    let file = match dir {
        Some(path) => format!("{path}/{file}"),
        None => file.to_owned(),
    };
    Ok((file, source))
}

impl Request {
    pub(super) fn check_adoption(&self, root: &Path, original: &str) -> Result<()> {
        let Some(head) = &self.adopted_head else {
            return Ok(());
        };
        review::commit(root, original)?;
        review::commit(root, head)?;
        let (file, source) = addition(root, original, head, self.test_directory.as_deref())?;
        let mut patch = String::new();
        strengthen::append_patch(&mut patch, &file, &source)?;
        // lines() normalizes CRLF and an absent final LF. Never let a
        // different committed blob have the reviewed patch fingerprint.
        ensure!(
            source.ends_with('\n')
                && !source.contains('\r')
                && self.diff_id.as_ref() == Some(&fingerprint([patch.as_str()])),
            "committed test does not match the reviewed diff"
        );
        Ok(())
    }
}
