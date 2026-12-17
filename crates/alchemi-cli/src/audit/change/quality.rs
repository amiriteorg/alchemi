//! A project inventory and optional independent repeated contract at one Git commit.
use super::{Format, Runtime, base};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::quality::{Quality, security};
use anyhow::{Result, ensure};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(Clone, Copy, clap::ValueEnum, PartialEq)]
enum Profile {
    /// Require the source inventory and built-in web security checks. Never execute code.
    Static,
    /// Also require an external contract and repeatable collection of project tests.
    Product,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Output {
    Text,
    Json,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Local Git revision. Working edits are excluded.
    #[arg(long, default_value = "HEAD")]
    head: String,
    #[arg(long, value_enum, default_value = "static")]
    profile: Profile,
    #[command(flatten)]
    runtime: Runtime,
    #[arg(long, value_enum, default_value = "text")]
    format: Output,
}

pub fn run(args: Args) -> Result<ExitCode> {
    let product = args.profile == Profile::Product;
    ensure!(
        product || args.runtime.spec.is_none(),
        "sandbox execution requires --profile product"
    );
    let root = args.path.canonicalize()?;
    let head = base::resolve(&root, &args.head)?;
    let observe = |runtime| {
        super::evaluate(
            super::Args {
                path: root.clone(),
                base: head.clone(),
                head: Some(head.clone()),
                merge_base: false,
                runtime,
                format: Format::Json,
            },
            true,
            None,
            None,
            None,
        )
    };
    let (inventory, _, files) = observe(Runtime::default())?;
    let web = WebSyntax::default();
    let web_implementation_files = files
        .keys()
        .filter(|file| {
            web.supports(file)
                && !alchemi_graph::imports::declaration(file)
                && !alchemi_graph::imports::test_candidate(file)
        })
        .count();
    drop(files);
    let verification = if args.runtime.spec.is_some() {
        Some(observe(args.runtime)?.0)
    } else {
        None
    };
    ensure!(
        base::resolve(&root, &args.head)? == head,
        "quality revision changed"
    );
    let report = Quality::assess(
        head,
        web_implementation_files,
        product,
        inventory,
        verification,
    )
    .map_err(anyhow::Error::msg)?;
    let mut out = io::stdout().lock();
    match args.format {
        Output::Json => {
            serde_json::to_writer_pretty(&mut out, &report)?;
            writeln!(out)?;
        }
        Output::Text => text(&mut out, &report)?,
    }
    Ok(ExitCode::from(report.exit_code))
}

fn text(out: &mut impl Write, r: &Quality) -> Result<()> {
    writeln!(
        out,
        "Alchemi quality  /  {}  /  {}",
        r.profile, r.head_commit
    )?;
    writeln!(
        out,
        "Web security   {:?}  ({} findings, {} JS/TS implementation files, default syntax checks)",
        r.web_security, r.security_findings, r.web_implementation_files
    )?;
    writeln!(
        out,
        "Source review  {:?}  ({} other findings)",
        r.source_review,
        r.inventory.findings.len() - r.security_findings
    )?;
    writeln!(out, "Requirements   {:?}", r.requirements)?;
    writeln!(out, "Project tests  {:?}", r.project_tests)?;
    if let Some(review) = &r.verification {
        writeln!(out, "Runtime review  {}", review.verdict)?;
        if let Some(pair) = &review.comparison {
            for (name, status) in &pair.current.outcomes {
                if *status != super::Status::Passed {
                    writeln!(out, "  {name:?}  {status:?}")?;
                }
            }
        }
    }
    for action in &r.actions {
        writeln!(out, "- {action}")?;
    }
    let findings = &r.inventory.findings;
    // A long run of the same advisory must not crowd other rules out of the preview.
    let mut seen = std::collections::BTreeSet::new();
    for item in findings
        .iter()
        .filter(|i| security(i))
        .chain(findings.iter().filter(|i| !security(i)))
        .filter(|item| seen.insert(&item.rule))
        .take(10)
    {
        writeln!(
            out,
            "{:?}:{}  {}  {}",
            item.file,
            item.line,
            item.rule,
            item.action.escape_debug()
        )?;
    }
    if findings.len() > seen.len() || r.verification.is_some() {
        writeln!(out, "Use --format json for the complete evidence.")?;
    }
    Ok(())
}
