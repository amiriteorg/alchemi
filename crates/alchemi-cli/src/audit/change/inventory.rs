//! Reproduce static nightly findings without writing a CI bundle.
use super::{Format, Priority};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{io::Write, path::PathBuf, process::ExitCode};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full lowercase Git commit ID. Branches and abbreviated IDs are rejected.
    #[arg(long)]
    head: String,
}

#[derive(Serialize)]
struct Location<'a> {
    rule: &'a str,
    file: &'a str,
    line: usize,
    priority: &'a Priority,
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
    let (report, code, _) = super::evaluate(
        super::Args {
            path: args.path,
            base: head.clone(),
            head: Some(head.clone()),
            merge_base: false,
            runtime: Default::default(),
            format: Format::Json,
        },
        true,
        None,
        None,
    )?;
    ensure!(
        code < 2 && report.base_commit == head && report.head_commit.as_ref() == Some(&head),
        "incomplete static inventory"
    );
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
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "version":1,"headCommit":head,"snapshotId":report.snapshot_id,
        "verdict":report.verdict,"behavior":report.behavior,"findings":findings,
    }))?;
    bytes.push(b'\n');
    ensure!(bytes.len() <= 2 * 1024 * 1024, "inventory exceeds 2 MiB");
    std::io::stdout().lock().write_all(&bytes)?;
    Ok(ExitCode::from(code))
}
