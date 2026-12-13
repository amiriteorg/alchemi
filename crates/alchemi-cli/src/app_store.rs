use crate::{Format, ReportVersion, report};
use alchemi_adapters::reports::apple::bundle::{APIS, USAGE, inspect};
use alchemi_core::{app_store::Report, fingerprint};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(clap::Args)]
pub struct Args {
    /// Flat iOS .app directory or .ipa with a single Payload app.
    path: PathBuf,
    /// Require this purpose string even if the executable lacks recognizable markers. Repeatable.
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(USAGE))]
    require_usage: Vec<String>,
    /// Require a declared privacy API category and reason. Repeatable.
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(APIS))]
    require_api: Vec<String>,
    /// Require PrivacyInfo.xcprivacy even without an inferred API reference.
    #[arg(long)]
    require_manifest: bool,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

// Standard library only, no site packages or imports from the checkout.
// Suppress the image scanner's entry point. Reuse its dictionary and metadata validators.
const INSPECTOR: &str = concat!(
    "__name__ = 'app_store'\n",
    include_str!("../../../tools/analyzers/apple.py"),
    "\n",
    include_str!("app_store.py")
);

fn inspect_artifact(path: &Path) -> Result<String> {
    let path = std::path::absolute(path)?;
    ensure!(
        !path.is_symlink() && path.to_str().is_some(),
        "expected a local app or IPA"
    );
    let mut child = Command::new("/usr/bin/python3")
        .current_dir("/")
        .env_clear()
        .args(["-I", "-S", "-B", "-c", INSPECTOR])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("app-store-check requires /usr/bin/python3 with the standard library")?;
    let stdout = child.stdout.take().expect("piped output");
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(8193).read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "app inspection incomplete. Check the iOS archive layout, executable and property lists"
            );
            break;
        }
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("app inspection timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("could not read app results"))??;
    ensure!(bytes.len() <= 8192, "excessive app results");
    String::from_utf8(bytes).context("invalid app results")
}

pub fn run(mut args: Args) -> Result<ExitCode> {
    args.require_usage.sort();
    args.require_usage.dedup();
    args.require_api.sort();
    args.require_api.dedup();
    let data = inspect_artifact(&args.path)?;
    let (observed, findings) = inspect(
        &data,
        &args.require_usage,
        &args.require_api,
        args.require_manifest,
    )?;
    let required =
        args.require_manifest || !args.require_api.is_empty() || !observed.references.is_empty();
    let snapshot_id = fingerprint(
        [
            "main-ios-app-v1",
            &observed.digest,
            if args.require_manifest {
                "required"
            } else {
                "auto"
            },
        ]
        .into_iter()
        .chain(args.require_usage.iter().map(String::as_str))
        .chain(["apis"])
        .chain(args.require_api.iter().map(String::as_str)),
    );
    let report = Report {
        version: 1,
        scope: "main-ios-app",
        snapshot_id,
        signature: observed.signature,
        signature_verified: false,
        manifest: observed.manifest,
        detected_apis: &observed.references,
        declared_apis: &observed.declared,
        required_apis: &args.require_api,
        manifest_required: required,
        required_usage: &args.require_usage,
        detected_usage: &observed.detected,
        described_usage: &observed.described,
        findings: findings.iter().map(|f| f.v2()).collect(),
    };
    let output = match args.format {
        Format::Json => serde_json::to_value(report)?,
        Format::Sarif => {
            let mut sarif = report::sarif(&findings, ReportVersion::V2);
            let properties = &mut sarif["runs"][0]["properties"];
            properties["scope"] = report.scope.into();
            properties["snapshotId"] = report.snapshot_id.into();
            properties["signatureVerified"] = false.into();
            sarif
        }
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(ExitCode::from(u8::from(!findings.is_empty())))
}
