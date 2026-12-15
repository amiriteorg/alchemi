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

// A root-level addition leaves every existing root entry identical, including
// subtree IDs, modes, gitlinks and files outside the Python source inventory.
fn addition(root: &Path, original: &str, head: &str) -> Result<(String, String)> {
    let commit = base::listing(root, &["cat-file", "commit", head])?;
    let mut headers = commit.lines().skip(1);
    ensure!(
        headers.next().and_then(|line| line.strip_prefix("parent ")) == Some(original)
            && headers
                .next()
                .is_some_and(|line| line.starts_with("author ")),
        "expected the approved commit as single parent"
    );
    let before = base::listing(root, &["ls-tree", "-z", original])?;
    let after = base::listing(root, &["ls-tree", "-z", head])?;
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
    Ok((file.to_owned(), source))
}

impl Request {
    pub(super) fn check_adoption(&self, root: &Path, original: &str) -> Result<()> {
        let Some(head) = &self.adopted_head else {
            return Ok(());
        };
        review::commit(root, original)?;
        review::commit(root, head)?;
        let (file, source) = addition(root, original, head)?;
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
