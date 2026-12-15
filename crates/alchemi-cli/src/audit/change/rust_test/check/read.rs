//! Read a reviewed compiler report. No runner or runtime arguments.
use super::{fixture_pins, snapshot, sources_at};
use alchemi_core::{
    rust_check::{Attempt, CompilerCandidate, Diagnostic, RegistrySource, registry_source},
    strengthen::digest,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// SHA-256 of the original rust-check result on standard input.
    #[arg(long)]
    report_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ResultFile {
    version: u8,
    kind: String,
    head_commit: String,
    snapshot_id: String,
    package: String,
    image: String,
    inputs: Vec<String>,
    fixtures: BTreeMap<String, String>,
    build_profile: String,
    cargo_jobs: u8,
    attempts: [String; 2],
    status: String,
    behavior: String,
    targets: Option<u32>,
    diagnostics: Vec<Diagnostic>,
    #[serde(rename = "oomLimitMiB")]
    oom: Option<u32>,
    #[serde(rename = "lowSpaceLimitMiB")]
    space: Option<u32>,
    unreadable_registry_source: Option<RegistrySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    large_compiler_candidate: Option<CompilerCandidate>,
}

impl ResultFile {
    fn validate(&self, root: &Path) -> Result<()> {
        ensure!(
            self.version == 1
                && self.kind == "cargoTestCheck"
                && self.behavior == "unverified"
                && self.build_profile == "test"
                && self.cargo_jobs == 2
        );
        alchemi_sandbox::validate_image(&self.image)?;
        let pins: Vec<_> = self
            .fixtures
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        ensure!(fixture_pins(&pins)? == self.fixtures);
        let files = sources_at(
            root,
            None,
            Some(&self.package),
            &self.head_commit,
            &self.fixtures,
        )?;
        ensure!(files.keys().eq(&self.inputs));
        ensure!(
            snapshot(&files, &self.package, &self.head_commit, &self.image).0 == self.snapshot_id
        );
        let pair = |s: &str| self.attempts.iter().all(|a| a == s);
        ensure!(self.attempts.iter().all(|s| matches!(
            s.as_str(),
            "checked"
                | "diagnostics"
                | "registryUnavailable"
                | "buildUnavailable"
                | "runnerDeadline"
                | "runnerUnavailable"
        )));
        // Equal public stages cannot establish equality of private target signatures.
        match self.status.as_str() {
            "checked" => ensure!(pair("checked") && matches!(self.targets, Some(1..=64))),
            "diagnostics" => ensure!(pair("diagnostics") && !self.diagnostics.is_empty()),
            "unverified" => (),
            _ => anyhow::bail!("unexpected status"),
        }
        ensure!(self.targets.is_some() == (self.status == "checked"));
        ensure!(self.diagnostics.is_empty() == (self.status != "diagnostics"));
        if !self.diagnostics.is_empty() {
            ensure!(self.diagnostics.len() <= 64);
            let mut errors = vec![];
            for d in &self.diagnostics {
                ensure!(d.code.as_deref() != Some(""));
                let index = self
                    .inputs
                    .binary_search(&d.file)
                    .ok()
                    .context("missing input")?;
                errors.push((index, d.line, d.code.clone().unwrap_or_default()));
            }
            ensure!((Attempt::Diagnostics { errors }).valid(&files));
        }
        if let Some(dep) = &self.unreadable_registry_source {
            ensure!(
                pair("registryUnavailable")
                    && registry_source(&files, dep.line).as_ref() == Some(dep)
            );
        }
        if self.oom.is_some() || self.space.is_some() {
            ensure!(
                pair("buildUnavailable")
                    && self.oom.is_none_or(|v| v == 6144)
                    && self.space.is_none_or(|v| v == 3072)
            );
        }
        if let Some(dep) = &self.large_compiler_candidate {
            ensure!(self.oom.is_some() && dep.matches_lock(&files));
        }
        Ok(())
    }
}

fn summary(args: Args) -> Result<Value> {
    let mut text = String::new();
    let limit = 1024 * 1024;
    io::stdin()
        .lock()
        .take(limit + 1)
        .read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= limit && digest(&text) == args.report_sha256);
    let r: ResultFile = serde_json::from_str(&text)?;
    let mut doc = serde_json::to_value(&r)?;
    ensure!(serde_json::to_string_pretty(&doc)? + "\n" == text);
    r.validate(&args.path)?;
    let fields = doc.as_object_mut().unwrap();
    for key in ["inputs", "fixtures", "image"] {
        fields.remove(key);
    }
    doc["reportSha256"] = json!(args.report_sha256);
    doc["verifiedPatch"] = json!(false);
    Ok(doc)
}

pub fn run(args: Args) -> Result<ExitCode> {
    let doc = summary(args).map_err(|_| {
        anyhow::anyhow!("cannot validate the pinned Cargo check result against local Git")
    })?;
    serde_json::to_writer(io::stdout().lock(), &doc)?;
    println!();
    Ok(ExitCode::SUCCESS)
}
