//! A project inventory and optional independent repeated contract at one Git commit.
mod secrets;
use super::{Format, Runtime, base};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::quality::{Quality, SecretScan, security};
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
    /// Require a Gitleaks scan of committed blobs using this local sha256 image ID.
    #[arg(long, requires = "analyzer_socket")]
    secrets_image: Option<String>,
    /// Absolute local Docker socket for the secret scan, independent of product tests.
    #[arg(long, requires = "secrets_image")]
    analyzer_socket: Option<PathBuf>,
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
    let scanner = match (args.secrets_image, args.analyzer_socket) {
        (Some(image), Some(socket)) => {
            let runner = crate::sandbox::Runner::new(
                image.clone(),
                socket,
                crate::sandbox::Backend::Docker,
            )?;
            Some((image, runner))
        }
        (None, None) => None,
        _ => anyhow::bail!("supply both --secrets-image and --analyzer-socket"),
    };
    let observe = |runtime| {
        super::evaluate(
            super::Args {
                path: root.clone(),
                base: head.clone(),
                head: Some(head.clone()),
                merge_base: false,
                scope: Default::default(),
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
        .files
        .keys()
        .filter(|file| {
            web.supports(file)
                && !alchemi_graph::imports::declaration(file)
                && !alchemi_graph::imports::test_candidate(file)
        })
        .count();
    drop(files);
    let secret_scan =
        scanner.map(|(image, runner)| SecretScan::new(image, secrets::run(&root, &head, runner)));
    let verification = if args.runtime.spec.is_some() {
        Some(observe(args.runtime)?.0)
    } else {
        None
    };
    ensure!(
        base::resolve(&root, &args.head)? == head,
        "quality revision changed"
    );
    let report = Quality::assess_with_secrets(
        head,
        web_implementation_files,
        product,
        inventory,
        verification,
        secret_scan,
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
    if let Some(scan) = &r.secret_scan {
        write!(out, "Secret scan    {:?}  (Gitleaks", scan.status)?;
        if let (Some(count), Some(sites)) = (scan.submitted_files, &scan.findings) {
            writeln!(out, ", {} matches, {count} files submitted)", sites.len())?;
            for site in sites.iter().take(10) {
                writeln!(out, "  {:?}:{}  {}", site.file, site.line, site.rule)?;
            }
        } else {
            writeln!(out, ")")?;
        }
    }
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
    if findings.len() > seen.len() || r.verification.is_some() || r.secret_scan.is_some() {
        writeln!(out, "Use --format json for the complete evidence.")?;
    }
    Ok(())
}
