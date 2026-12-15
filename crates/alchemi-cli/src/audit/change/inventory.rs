//! Reproduce static nightly findings without writing a CI bundle.
use super::{Budgets, Files, Format, Priority, Report, base};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{collections::BTreeSet, io::Write, path::PathBuf, process::ExitCode};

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
}

#[derive(Serialize)]
struct Location<'a> {
    rule: &'a str,
    file: &'a str,
    line: usize,
    priority: &'a Priority,
}

fn snapshot(report: &Report) -> Result<serde_json::Value> {
    ensure!(
        report.findings.len() <= 10_000,
        "too many inventory findings"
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

pub fn run(args: Args) -> Result<ExitCode> {
    let head = args.head;
    ensure!(
        matches!(head.len(), 40 | 64)
            && head
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "expected a full commit ID"
    );
    let root = args.path.canonicalize()?;
    let (report, code, before) = super::evaluate(
        super::Args {
            path: root.clone(),
            base: head.clone(),
            head: Some(head.clone()),
            merge_base: false,
            runtime: Default::default(),
            format: Format::Json,
        },
        true,
        None,
        None,
        None,
    )?;
    ensure!(
        code < 2 && report.base_commit == head && report.head_commit.as_ref() == Some(&head),
        "incomplete static inventory"
    );
    let mut output = snapshot(&report)?;
    output["version"] = 1.into();
    output["headCommit"] = head.clone().into();
    let code = if args.working {
        let mut rules = base::policy(&root, &head)?;
        let selection = super::review_selection(None, &rules);
        let after = base::working_tree(&root, &before, selection)?;
        ensure!(!after.is_empty(), "no supported working inputs");
        // Compare with an empty baseline just as nightly does. Delta-only
        // issues, such as a removed export, belong to the separate review.
        let mut current = super::compare(
            head.clone(),
            &Files::new(),
            &after,
            &Budgets::default(),
            &mut rules,
            super::StaticOptions {
                build: selection.build,
                ..Default::default()
            },
        )?;
        let status = current.decide();
        ensure!(status < 2, "incomplete working inventory");
        let removed: BTreeSet<_> = report
            .findings
            .iter()
            .map(|f| &f.file)
            .filter(|path| !after.contains_key(*path))
            .collect();
        output["working"] = snapshot(&current)?;
        output["working"]["removedFiles"] = serde_json::to_value(removed)?;
        ensure!(
            base::resolve(&root, &head)? == head
                && base::working_tree(&root, &before, selection)? == after,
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
