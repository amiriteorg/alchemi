//! Challenge a pinned, independently replayed selection with one in-memory change at a time.
pub mod regression;
use super::{
    Backend, Manifest, Runner, SelectedRuns, Status, evaluate, execute, fingerprint, inspect,
    python, review, trace,
};
use crate::audit::{Files, challenge, change::trial, edits, spec};
use alchemi_core::{audit::Runtime, review::FailureKind};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Full local commit ID in the approved report.
    #[arg(long)]
    head: String,
    /// Absolute path to a passing run-tests --diagnose report outside the checkout.
    #[arg(long)]
    report: PathBuf,
    #[arg(long)]
    report_sha256: String,
    /// Independent Python function contract outside the checkout.
    #[arg(long)]
    spec: PathBuf,
    #[arg(long)]
    spec_sha256: String,
    /// Immutable local Docker image ID, matching the approval.
    #[arg(long)]
    sandbox_image: String,
    #[arg(long)]
    docker_socket: PathBuf,
    /// Restrict sampling to a one-based line in a contract module.
    #[arg(long,value_name="FILE:LINE",value_parser=trial::target)]
    at: Option<trial::Target>,
    /// Maximum number of independent mutations to try.
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u8).range(1..=6))]
    limit: u8,
}

impl Args {
    fn check(&self, root: &Path) -> Result<()> {
        review::commit(root, &self.head)?;
        ensure!(
            trial::external(root, &self.report)? == self.report_sha256,
            "report digest mismatch"
        );
        ensure!(
            trial::external(root, &self.spec)? == self.spec_sha256,
            "contract digest mismatch"
        );
        Ok(())
    }

    fn selection(&self, report: &Value, input: &Files) -> Result<(super::Args, Option<Manifest>)> {
        let (fixture, manifest) = review::scope(report)?;
        let snapshot_id = inspect::identity(input);
        ensure!(
            report["headCommit"] == self.head
                && report["snapshotId"] == snapshot_id
                && report["status"] == "passed"
                && report["image"] == self.sandbox_image,
            "expected a passing approval for this commit, snapshot and image"
        );
        let min_tests: u32 = serde_json::from_value(report["minTests"].clone())?;
        let framework: String = serde_json::from_value(report["framework"].clone())?;
        let flag = |name: &str| {
            report.get(name).map_or(Ok(false), |v| {
                v.as_bool().context("invalid diagnostic flag")
            })
        };
        let pytest_asyncio = flag("pytestAsyncio")?;
        ensure!(
            (1..=1_000_000).contains(&min_tests) && (!pytest_asyncio || framework == "pytest"),
            "invalid approved test options"
        );
        let test = report["tests"]
            .as_array()
            .context("missing tests")?
            .iter()
            .map(|t| serde_json::from_value(t["test"].clone()))
            .collect::<Result<_, _>>()?;
        Ok((
            super::Args {
                path: self.path.clone(),
                head: Some(self.head.clone()),
                snapshot_id,
                test,
                framework,
                pytest_asyncio,
                python_root: serde_json::from_value(report["pythonRoot"].clone())?,
                fixture,
                input_manifest: manifest.is_some(),
                probe_fixture: vec![],
                diagnose: true,
                diagnose_inputs: flag("diagnoseInputs")?,
                failure_lines: flag("failureLines")?,
                replay_from: None,
                compare_cases: false,
                replay_snapshot_id: None,
                min_tests,
                sandbox_image: self.sandbox_image.clone(),
                docker_socket: self.docker_socket.clone(),
                sandbox_backend: Backend::Docker,
            },
            manifest,
        ))
    }
}

fn modules(
    contract: &spec::Contract,
    input: &Files,
    manifest: Option<&Manifest>,
) -> Result<BTreeSet<String>> {
    ensure!(
        contract.runtime == Runtime::Python
            && contract.python_tests.is_none()
            && contract.budgets.max_module_bytes.is_none()
            && contract.budgets.max_function_lines.is_none(),
        "use a Python value contract without suites or budgets"
    );
    let files = python(input, manifest)?;
    let mut modules = BTreeSet::new();
    let mut count = 0;
    for req in &contract.requirements {
        ensure!(
            !req.cases.is_empty() && req.journeys.is_empty() && req.api.is_empty(),
            "expected function examples for every requirement"
        );
        for case in &req.cases {
            ensure!(
                case.expect.is_some()
                    && case.expect_error.is_none()
                    && case.scaling.is_none()
                    && case.max_median_ms.is_none(),
                "only ordinary value examples are supported"
            );
            ensure!(
                files.contains_key(case.module.as_str()) && edits::eligible(&case.module),
                "expected a staged implementation module"
            );
            modules.insert(case.module.clone());
            count += 1;
        }
    }
    ensure!((1..=32).contains(&count), "expected 1 to 32 contract cases");
    Ok(modules)
}

#[derive(PartialEq, Serialize)]
struct Witness {
    requirement: usize,
    case: usize,
}

// The guest sees only arguments and source. Keep case coordinates only when
// both complete passes disagree with the contract at exactly the same places.
fn witnesses(
    contract: &spec::Contract,
    input: &Files,
    manifest: Option<&Manifest>,
    runner: &Runner,
) -> Result<Option<Vec<Witness>>> {
    let files = python(input, manifest)?;
    execute::bounded_inputs(&files)?;
    let observe = || {
        let mut wrong = Vec::new();
        for (i, req) in contract.requirements.iter().enumerate() {
            for (j, case) in req.cases.iter().enumerate() {
                let call = execute::observe(contract, case, &files, Some(runner));
                match call.status {
                    Status::Passed => (),
                    Status::Failed if call.output_mismatch && !call.mutated() => {
                        wrong.push(Witness {
                            requirement: i + 1,
                            case: j + 1,
                        })
                    }
                    _ => return None,
                }
            }
        }
        Some(wrong)
    };
    let first = observe();
    let second = observe();
    Ok(first.filter(|v| Some(v) == second.as_ref()))
}

#[derive(PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Gap,
    Detected,
    Unverified,
}

fn classify(base: &SelectedRuns, changed: &SelectedRuns) -> Outcome {
    if base.tests.len() != changed.tests.len() || changed.tests.is_empty() {
        return Outcome::Unverified;
    }
    let mut detected = false;
    for (a, b) in base.tests.iter().zip(&changed.tests) {
        let (Some(before), Some(after)) = (&a.first, &b.first) else {
            return Outcome::Unverified;
        };
        // evaluate already requires identical trials, no skips and the minimum count.
        if a.test != b.test
            || before.suite_id != after.suite_id
            || before.collected != after.collected
        {
            return Outcome::Unverified;
        }
        match b.status {
            Status::Passed => (),
            Status::Failed
                if b.diagnostics.as_ref().is_some_and(|d| {
                    d.failures.get(&FailureKind::Assertion) == Some(&after.failed)
                }) =>
            {
                detected = true
            }
            _ => return Outcome::Unverified,
        }
    }
    if detected {
        Outcome::Detected
    } else {
        Outcome::Gap
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    run_sample(args, None)
}

fn run_sample(args: Args, request: Option<regression::Request>) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    args.check(&root)?;
    let data = crate::sources::read(&args.report)?;
    ensure!(
        alchemi_core::strengthen::digest(&data) == args.report_sha256,
        "report changed during load"
    );
    let approved = alchemi_adapters::openapi::unique_json(&data)
        .map_err(|_| anyhow::anyhow!("invalid diagnostic report"))?;
    let input = trace::snapshot(&root, Some(&args.head))?;
    let (selection, manifest) = args.selection(&approved, &input)?;
    let manifest = manifest.as_ref();
    let contract = spec::load_checked(
        &root,
        Some(&args.spec),
        None,
        None,
        &spec::Documents::default(),
        false,
        Some(&args.spec_sha256),
    )?
    .spec;
    let scope = modules(&contract, &input, manifest)?;
    let (available, sites) = challenge::sample(
        &input,
        Some(&scope),
        Runtime::Python,
        args.at.as_ref(),
        args.limit.into(),
    )?;
    ensure!(
        !sites.is_empty(),
        "no eligible mutation in contract modules"
    );
    let sites: Vec<_> = sites
        .into_iter()
        .filter_map(|(file, site)| {
            let id = fingerprint([
                "mutation/v1",
                &file,
                &input[&file],
                &site.span.start.to_string(),
                site.replacement,
            ]);
            request
                .as_ref()
                .is_none_or(|r| r.mutation_id == id)
                .then_some((file, site, id))
        })
        .collect();
    ensure!(
        request.is_none() || sites.len() == 1,
        "mutation ID must identify exactly one sampled change"
    );
    let runner = Runner::new(
        args.sandbox_image.clone(),
        args.docker_socket.clone(),
        Backend::Docker,
    )?;
    let run_tests = |files: &Files| -> Result<_> {
        Ok(evaluate(
            &selection,
            manifest,
            &root,
            Some(args.head.clone()),
            files,
            false,
        )?
        .report)
    };
    let baseline = run_tests(&input)?;
    ensure!(
        baseline.status == Status::Passed && serde_json::to_value(&baseline)? == approved,
        "approved tests did not reproduce"
    );
    ensure!(
        witnesses(&contract, &input, manifest, &runner)?.is_some_and(|w| w.is_empty()),
        "contract baseline did not pass twice"
    );
    let mut trials = vec![];
    let collected: u64 = baseline
        .tests
        .iter()
        .filter_map(|t| t.first.as_ref())
        .map(|t| u64::from(t.collected))
        .sum();
    let cases: usize = contract.requirements.iter().map(|r| r.cases.len()).sum();
    let mut gaps = 0;
    let mut detected = 0;
    for (file, site, id) in sites {
        let mut changed = input.clone();
        changed
            .get_mut(&file)
            .context("missing mutation target")?
            .replace_range(site.span, site.replacement);
        let wrong = witnesses(&contract, &changed, manifest, &runner)?;
        let (status, attempts) = match &wrong {
            Some(w) if !w.is_empty() => (classify(&baseline, &run_tests(&changed)?), 2),
            _ => (Outcome::Unverified, 0),
        };
        if let Some(request) = &request {
            ensure!(
                status == Outcome::Gap,
                "mutation did not reproduce a confirmed gap"
            );
            let proof = regression::Proof {
                root: &root,
                args: &args,
                contract: &contract,
                runner: &runner,
                manifest,
                selection: &selection,
                baseline: &baseline,
            };
            return proof.verify(
                request,
                &input,
                &changed,
                wrong.as_deref().context("missing witnesses")?,
            );
        }
        gaps += usize::from(status == Outcome::Gap);
        detected += usize::from(status == Outcome::Detected);
        trials.push(json!({
            "id": id, "file": file, "line": site.line, "column": site.column,
            "kind": site.kind, "guidance": site.guidance, "status": status,
            "witnesses": wrong, "testAttemptsPerFile": attempts,
        }));
    }
    args.check(&root)?;
    let unverified = trials.len() - gaps - detected;
    let report = json!({
        "version": 1, "headCommit": args.head, "snapshotId": baseline.snapshot_id,
        "selectionId": baseline.selection_id, "image": args.sandbox_image,
        "reportSha256": args.report_sha256, "specSha256": args.spec_sha256,
        "baseline": {"attempts": 2, "contractCases": cases, "testFiles": baseline.tests.len(), "collected": collected},
        "summary": {"available": available, "sampled": trials.len(), "gaps": gaps, "detected": detected, "unverified": unverified},
        "trials": trials, "behavior": "unverified", "verifiedPatch": false
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(ExitCode::from(if unverified > 0 {
        2
    } else {
        u8::from(gaps > 0)
    }))
}
