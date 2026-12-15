//! Rebuild both test graphs from local commits, including removed inputs.
use super::{base, build, group, imports, inspect, links, snapshot};
use alchemi_core::{
    audit::Status,
    trace::{Change, ChangeKind, Comparison},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

pub(super) fn run(path: &Path, target: &str, head: &str) -> Result<ExitCode> {
    let root = path.canonicalize()?;
    let resolve = || -> Result<_> {
        let target = base::resolve(&root, target)?;
        let head = base::resolve(&root, head)?;
        let ancestor = base::merge_base(&root, &target, &head)?;
        ensure!(ancestor != head, "head already contained in target");
        Ok((target, head, ancestor))
    };
    let ids = resolve()?;
    let (target, head, ancestor) = &ids;
    let before = snapshot(&root, Some(ancestor))?;
    let after = snapshot(&root, Some(head))?;
    let mut changes = vec![];
    let mut old = BTreeSet::new();
    let mut new = BTreeSet::new();
    let mut size = 0;
    for file in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let a = before.get(file);
        let b = after.get(file);
        if a == b {
            continue;
        }
        size += file.len();
        ensure!(
            changes.len() < 256 && size <= 65536,
            "too many changed test graph inputs"
        );
        let traceable = !build::metadata(file) && !imports::declaration(file);
        if traceable {
            if a.is_some() {
                old.insert(file.as_str());
            }
            if b.is_some() {
                new.insert(file.as_str());
            }
        }
        let kind = if a.is_none() {
            ChangeKind::Added
        } else if b.is_none() {
            ChangeKind::Removed
        } else {
            ChangeKind::Modified
        };
        changes.push(Change {
            file,
            kind,
            traceable,
        });
    }
    let (left, _) = links(&before)?;
    let (right, _) = links(&after)?;
    let report = Comparison {
        version: 1,
        kind: "changedTestPlan",
        behavior: Status::Unverified,
        target_commit: target,
        base_commit: ancestor,
        head_commit: head,
        changes,
        before: group(
            &left,
            &old,
            inspect::identity(&before),
            Some(ancestor.clone()),
        )?,
        after: group(&right, &new, inspect::identity(&after), Some(head.clone()))?,
    };
    let mut json = io::Cursor::new(vec![0u8; 1024 * 1024 - 1].into_boxed_slice());
    serde_json::to_writer(&mut json, &report).context("combined test plan exceeds 1 MiB")?;
    ensure!(ids == resolve()?, "revision changed during test planning");
    let mut output = io::stdout().lock();
    output.write_all(&json.get_ref()[..json.position() as usize])?;
    writeln!(output)?;
    Ok(ExitCode::SUCCESS)
}
