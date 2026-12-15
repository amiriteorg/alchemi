//! Prove a single additional assertion for a reproducible selected-suite gap.
mod adoption;
mod discovery;
use super::{
    Manifest, Runner, SelectedRuns, Status, Witness, classify, evaluate, python, witnesses,
};
use crate::audit::{Files, change::base, spec::Contract, strengthen};
use alchemi_core::{
    fingerprint,
    review::{FailureKind, FailureLine},
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct StrengthenArgs {
    #[command(flatten)]
    challenge: super::Args,
    #[command(flatten)]
    request: Request,
}

#[derive(clap::Args)]
pub(super) struct Request {
    /// Exact ID from test-challenge. Use the same sampling arguments.
    #[arg(long)]
    pub(super) mutation_id: String,
    /// Place the proposal beside an approved test, e.g. tests/unit. Defaults to the root.
    #[arg(long, value_parser = test_directory)]
    pub(super) test_directory: Option<String>,
    /// Verify a local child commit containing only the reviewed new test. JSON only.
    #[arg(long, requires = "diff_id")]
    adopted_head: Option<String>,
    /// Also collect all tracked files with pytest in Docker and replay the new case.
    #[arg(long, requires = "adopted_head")]
    pub(super) verify_pytest_discovery: bool,
    /// Also compare every default pytest outcome twice on the parent and adopted child.
    #[arg(
        long,
        requires = "verify_pytest_discovery",
        conflicts_with = "check_proposal_discovery"
    )]
    verify_pytest_suite: bool,
    /// Include private tracked test locations and compare failures by retained pytest identity.
    #[arg(
        long,
        requires = "verify_pytest_suite",
        conflicts_with = "check_proposal_discovery"
    )]
    pytest_failure_lines: bool,
    /// Group ordinary skips by tracked source location and phase on both snapshots.
    #[arg(long, requires = "verify_pytest_suite", conflicts_with_all = ["pytest_failure_lines", "check_proposal_discovery"])]
    pytest_skip_sites: bool,
    /// Require default pytest discovery before emitting a proposed test (JSON or bundle).
    #[arg(long, conflicts_with_all = ["adopted_head", "verify_pytest_discovery"])]
    pub(super) check_proposal_discovery: bool,
    /// Release the proposed test only if all default pytest cases pass twice.
    #[arg(long, requires = "check_proposal_discovery")]
    check_proposal_suite: bool,
    /// Exact diffId of the privately reviewed test proposal.
    #[arg(long, requires = "adopted_head")]
    diff_id: Option<String>,
    /// Patch and bundle output contain private example inputs. Review before sharing.
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

// These components also appear in unquoted patch headers and agent advice.
fn test_directory(value: &str) -> Result<String, String> {
    let mut parts = value.split('/');
    if parts.clone().count() > 8
        || !parts.all(|part| {
            (1..=32).contains(&part.len())
                && !part.starts_with('-')
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        })
    {
        return Err("expected a safe relative test directory".into());
    }
    Ok(value.to_owned())
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Json,
    Patch,
    Bundle,
}

pub fn run(args: StrengthenArgs) -> Result<ExitCode> {
    ensure!(
        !args.request.check_proposal_discovery || !matches!(args.request.format, Format::Patch),
        "proposal discovery requires JSON or bundle evidence"
    );
    if args.request.adopted_head.is_some() {
        ensure!(
            matches!(args.request.format, Format::Json),
            "adoption verification supports JSON only"
        );
        args.request
            .check_adoption(&args.challenge.path.canonicalize()?, &args.challenge.head)?;
    }
    super::run_sample(args.challenge, Some(args.request))
}

pub(super) struct Proof<'a> {
    pub root: &'a Path,
    pub args: &'a super::Args,
    pub contract: &'a Contract,
    pub runner: &'a Runner,
    pub manifest: Option<&'a Manifest>,
    pub selection: &'a super::super::Args,
    pub baseline: &'a SelectedRuns,
}

// Only a single repeatable assertion at the generated line counts. A
// collection error or a different assertion cannot demonstrate detection.
fn check(runs: &SelectedRuns, expected: Status, line: u32) -> Result<&str> {
    let [test] = runs.tests.as_slice() else {
        anyhow::bail!("expected one regression file")
    };
    let trial = test
        .first
        .as_ref()
        .context("missing regression observation")?;
    ensure!(
        test.status == expected
            && trial.collected == 1
            && trial.skipped == 0
            && test.second.as_ref() == Some(trial),
        "regression control did not reproduce"
    );
    if expected == Status::Failed {
        let location = FailureLine {
            line,
            count: 1,
            kind: FailureKind::Assertion,
        };
        ensure!(
            trial.failed == 1
                && test.diagnostics.as_ref().and_then(|d| d.lines.as_deref())
                    == Some(&[location][..]),
            "failure was not the generated assertion"
        );
    }
    Ok(&trial.suite_id)
}

impl Proof<'_> {
    fn vacant(&self, file: &str) -> Result<()> {
        // Object-only workers have no checkout. If parents do exist, never
        // follow a link outside the checkout to check the destination.
        let mut path = self.root.to_owned();
        if let Some((parent, _)) = file.rsplit_once('/') {
            for part in parent.split('/') {
                path.push(part);
                match path.symlink_metadata() {
                    Ok(info) => ensure!(info.is_dir(), "expected a real test directory"),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e.into()),
                }
            }
        }
        // A directory or gitlink may be absent from the source inventory.
        ensure!(
            base::listing(self.root, &["ls-tree", "-z", &self.args.head, "--", file])?.is_empty()
                && matches!(self.root.join(file).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
            "generated test path already exists or cannot be checked"
        );
        Ok(())
    }

    pub(super) fn verify(
        &self,
        request: &Request,
        clean: &Files,
        mutant: &Files,
        wrong: &[Witness],
    ) -> Result<ExitCode> {
        let witness = wrong.first().context("missing example")?;
        let case = &self.contract.requirements[witness.requirement - 1].cases[witness.case - 1];
        let candidate = strengthen::selected_candidate(
            self.contract,
            case,
            python(clean, self.manifest)?,
            self.runner,
            request.test_directory.as_deref(),
        )?;
        let file = &candidate.evidence.file;
        let patch = strengthen::patch(std::slice::from_ref(&candidate))?;
        let diff_id = fingerprint([patch.as_str()]);
        let adopted = request.adopted_head.as_deref();
        if let Some(head) = adopted {
            ensure!(
                request.diff_id.as_ref() == Some(&diff_id),
                "fresh proposal differs from reviewed diff"
            );
            let mut committed = super::trace::snapshot(self.root, Some(head))?;
            ensure!(
                committed.remove(file).as_ref() == Some(&candidate.source) && &committed == clean,
                "adopted snapshot differs from the original plus the generated test"
            );
        } else {
            self.vacant(file)?;
        }
        let mut extended = self.manifest.cloned();
        if let Some(m) = extended.as_mut() {
            ensure!(
                m.python_paths.len() < 512,
                "no room in the approved manifest for another file"
            );
            m.python_paths.push(file.clone());
            m.python_paths.sort();
        }
        let manifest = extended.as_ref();
        // Keep the approved minimum for every existing file. Only the new
        // standalone file has its own one-test minimum and location check.
        let mut generated = self.selection.clone();
        generated.test = vec![file.clone()];
        generated.min_tests = 1;
        generated.failure_lines = true;
        let run = |selection, files: &Files| -> Result<_> {
            Ok(evaluate(
                selection,
                manifest,
                self.root,
                Some(adopted.unwrap_or(&self.args.head).to_owned()),
                files,
                false,
            )?
            .report)
        };
        let mut suite = None;
        let mut adoption = None;
        let mut controls = serde_json::Map::new();
        for (name, snapshot, source, expected, expected_witnesses) in [
            (
                "original",
                clean,
                &candidate.source,
                Status::Passed,
                Some(&[][..]),
            ),
            (
                "mutant",
                mutant,
                &candidate.source,
                Status::Failed,
                Some(wrong),
            ),
            (
                "invertedOriginal",
                clean,
                &candidate.inverted,
                Status::Failed,
                None,
            ),
            (
                "invertedMutant",
                mutant,
                &candidate.inverted,
                Status::Passed,
                None,
            ),
        ] {
            let mut staged = snapshot.clone();
            ensure!(
                staged.insert(file.clone(), source.clone()).is_none(),
                "generated file collision"
            );
            if let Some(desired) = expected_witnesses {
                ensure!(
                    witnesses(self.contract, &staged, manifest, self.runner)?.as_deref()
                        == Some(desired),
                    "contract results changed after adding the regression"
                );
                ensure!(
                    classify(self.baseline, &run(self.selection, &staged)?) == super::Outcome::Gap,
                    "original selection changed after adding the regression"
                );
            }
            let observed = run(&generated, &staged)?;
            let id = check(&observed, expected, source.lines().count().try_into()?)?;
            if name == "original"
                && let Some(head) = adopted
            {
                let before: u64 = self
                    .baseline
                    .tests
                    .iter()
                    .filter_map(|t| t.first.as_ref())
                    .map(|r| u64::from(r.collected))
                    .sum();
                adoption = Some(json!({"headCommit":head,"snapshotId":observed.snapshot_id,
                    "beforeCollected":before,"afterCollected":before+1,
                    "original":"passed","mutation":"detected"}));
            }
            ensure!(
                suite.get_or_insert_with(|| id.to_owned()) == id,
                "regression collection changed"
            );
            controls.insert(name.to_string(), json!(observed.status));
        }
        let mut exit = ExitCode::SUCCESS;
        let mut discovery = None;
        let mut comparison = None;
        if request.check_proposal_discovery || request.verify_pytest_discovery {
            ensure!(
                !request.verify_pytest_discovery || adoption.is_some(),
                "missing adoption proof"
            );
            let discovered = self.discover(clean, mutant, file, &candidate.source)?;
            if request.check_proposal_suite || request.verify_pytest_suite {
                let (suite, code) = self.compare_suite(
                    &discovered,
                    file,
                    &candidate.source,
                    request.pytest_failure_lines,
                    request.pytest_skip_sites,
                )?;
                comparison = Some(suite);
                exit = code;
            }
            discovery = Some(discovered.proof);
        }
        self.args.check(self.root)?;
        if adopted.is_some() {
            request.check_adoption(self.root, &self.args.head)?;
        } else {
            self.vacant(file)?;
        }
        let mut out = io::stdout().lock();
        match request.format {
            Format::Patch => out.write_all(patch.as_bytes())?,
            Format::Json | Format::Bundle => {
                let release = adopted.is_none() && exit == ExitCode::SUCCESS;
                let mut report = json!({
                    "version":1,"headCommit":self.args.head,"selectionId":self.baseline.selection_id,
                    "snapshotId":self.baseline.snapshot_id,"image":self.args.sandbox_image,
                    "reportSha256":self.args.report_sha256,"specSha256":self.args.spec_sha256,
                    "mutationId":request.mutation_id,"witness":witness,"testFile":file,
                    "originalFiles":self.baseline.tests.len(),"originalCollectionPreserved":true,
                    "contractMismatches":wrong.len(),"assertionLine":candidate.source.lines().count(),
                    "suiteId":suite,"attemptsPerControl":2,"controls":controls,
                    "diffId":diff_id,"verifiedPatch":release,"behavior":"unverified"
                });
                if let Some(proof) = discovery {
                    let receipt = adoption.as_mut().unwrap_or(&mut report);
                    receipt["pytestDiscovery"] = proof;
                    if let Some(outcomes) = comparison {
                        receipt["pytestSuite"] = outcomes;
                    }
                }
                if let Some(evidence) = adoption {
                    report["adoption"] = evidence;
                }
                let output = match request.format {
                    Format::Bundle if release => json!({"proof":report,"patch":patch}),
                    Format::Bundle => json!({"proof":report}),
                    _ => report,
                };
                serde_json::to_writer_pretty(&mut out, &output)?;
                writeln!(out)?;
            }
        }
        Ok(exit)
    }
}
