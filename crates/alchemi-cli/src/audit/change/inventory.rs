//! Reproduce static nightly findings without writing a CI bundle.
use super::{Budgets, Format, Priority, Report, base};
use alchemi_core::audit::Issue;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full lowercase Git commit ID. Branches and abbreviated IDs are rejected.
    #[arg(long)]
    head: String,
    /// Also inventory the current files under the commit's rules. Exit for the working inventory.
    #[arg(long)]
    working: bool,
    /// Also compare the head against its unique merge base with this full target commit ID.
    #[arg(long, conflicts_with_all = ["working", "exclude"])]
    target: Option<String>,
    #[command(flatten)]
    scope: base::Scope,
}

/// All readers of an inventory share this limit.
const MOST: usize = 10_000;

#[derive(Serialize)]
struct Location<'a> {
    rule: &'a str,
    file: &'a str,
    line: usize,
    priority: &'a Priority,
}

/// The deepest folder or file with most of the findings, if any has.
fn crowded(findings: &[Issue]) -> Option<&str> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for finding in findings {
        let folders = finding.file.match_indices('/').map(|(at, _)| at);
        for end in folders.chain([finding.file.len()]) {
            *counts.entry(&finding.file[..end]).or_default() += 1;
        }
    }
    counts.retain(|_, count| *count > findings.len() / 2);
    // Each of these is inside of the one before.
    counts.into_keys().next_back()
}

fn snapshot(report: &Report) -> Result<serde_json::Value> {
    let count = report.findings.len();
    ensure!(
        count <= MOST,
        "too many inventory findings, {count} of at most {MOST}{}",
        crowded(&report.findings).map_or_else(String::new, |path| format!(
            ". Most are in {path:?}, see --exclude"
        ))
    );
    let findings: Vec<_> = report
        .findings
        .iter()
        .map(|f| Location {
            rule: &f.rule,
            file: &f.file,
            line: f.line,
            priority: &f.priority,
        })
        .collect();
    Ok(serde_json::json!({
        "snapshotId":report.snapshot_id,"verdict":report.verdict,
        "behavior":report.behavior,"findings":findings,
    }))
}

fn check_id(head: &str) -> Result<()> {
    ensure!(
        matches!(head.len(), 40 | 64)
            && head
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "expected a full commit ID"
    );
    Ok(())
}

pub fn run(args: Args) -> Result<ExitCode> {
    let head = args.head;
    check_id(&head)?;
    if let Some(target) = &args.target {
        check_id(target)?;
    }
    let root = args.path.canonicalize()?;
    let (report, code, before) = super::evaluate(
        super::Args {
            path: root.clone(),
            base: head.clone(),
            head: Some(head.clone()),
            merge_base: false,
            scope: args.scope.clone(),
            runtime: Default::default(),
            format: Format::Json,
        },
        true,
        None,
        None,
        None,
    )?;
    super::parsed(&report)?;
    ensure!(
        code < 2 && report.base_commit == head && report.head_commit.as_ref() == Some(&head),
        "incomplete static inventory"
    );
    let mut output = snapshot(&report)?;
    if !report.excluded.is_empty() {
        output["excluded"] = serde_json::to_value(&report.excluded)?;
    }
    output["version"] = 1.into();
    output["headCommit"] = head.clone().into();
    let code = if let Some(target) = args.target {
        // Inventory uses head policy. The diff independently uses merge-base
        // policy for both sides, exactly as the hourly PR worker does.
        drop(before);
        drop(report);
        let mut growth = super::ci::Growth::default();
        let (delta, status, inputs) = super::evaluate(
            super::Args {
                path: root.clone(),
                base: target.clone(),
                head: Some(head.clone()),
                merge_base: true,
                scope: args.scope,
                runtime: Default::default(),
                format: Format::Json,
            },
            false,
            None,
            None,
            Some(&mut growth),
        )?;
        super::parsed(&delta)?;
        ensure!(
            status < 2
                && delta.target_commit.as_ref() == Some(&target)
                && delta.head_commit.as_ref() == Some(&head)
                && delta.base_commit != head,
            "incomplete comparison or head already in target"
        );
        let mut comparison = snapshot(&delta)?;
        comparison["growth"] = growth.observations(&root, &delta, &inputs.files)?;
        comparison["impact"] = serde_json::to_value(delta.impact)?;
        comparison["targetCommit"] = target.into();
        comparison["baseCommit"] = delta.base_commit.into();
        output["comparison"] = comparison;
        status
    } else if args.working {
        let mut policy = base::policy(&root, &head)?;
        let selection = super::review_selection(None, &policy.rules);
        let after = base::working_tree(&root, &before, selection, &args.scope)?;
        ensure!(!after.files.is_empty(), "no supported working inputs");
        let (_, excluded) = args.scope.excluded(&root, &head, None, selection)?;
        // Compare with an empty baseline just as nightly does. Delta-only
        // issues, such as a removed export, belong to the separate review.
        let mut current = super::compare(
            head.clone(),
            &base::Snapshot::default(),
            &after,
            super::Rules {
                policy: &mut policy,
                budgets: &Budgets::default(),
                scope: &args.scope,
                build: selection.build,
            },
            super::StaticOptions {
                excluded,
                ..Default::default()
            },
        )?;
        let status = current.decide();
        super::parsed(&current)?;
        ensure!(status < 2, "incomplete working inventory");
        let removed: BTreeSet<_> = report
            .findings
            .iter()
            .map(|f| &f.file)
            .filter(|path| !after.files.contains_key(*path) && !after.links.contains_key(*path))
            .collect();
        output["working"] = snapshot(&current)?;
        output["working"]["removedFiles"] = serde_json::to_value(removed)?;
        ensure!(
            base::resolve(&root, &head)? == head
                && base::working_tree(&root, &before, selection, &args.scope)? == after,
            "inventory inputs changed, rerun on a stable checkout"
        );
        status
    } else {
        code
    };
    let mut bytes = serde_json::to_vec(&output)?;
    bytes.push(b'\n');
    ensure!(bytes.len() <= 2 * 1024 * 1024, "inventory exceeds 2 MiB");
    std::io::stdout().lock().write_all(&bytes)?;
    Ok(ExitCode::from(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepest_place_with_more_than_half_of_all_findings_has_most() {
        let most = |files: &[&str]| {
            let unread = |file: &&str| super::super::syntax::unread(file, "", "");
            let findings: Vec<_> = files.iter().map(unread).collect();
            crowded(&findings).map(str::to_owned)
        };
        for (files, place) in [
            (&["a/b/c.rs", "a/b/d.rs", "a/e.rs"][..], Some("a/b")),
            (&["a/b.rs", "a/b.rs", "c.rs"], Some("a/b.rs")),
            (&["a/b.rs", "a/c.rs", "a/b.rs", "a/c.rs"], Some("a")),
            (&["a/b.rs", "ab.rs", "c.rs"], None),
            (&["a.rs", "b.rs"], None),
        ] {
            assert_eq!(most(files).as_deref(), place, "{files:?}");
        }
    }
}
