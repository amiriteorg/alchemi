//! Repair scoring uses the CLI proof gate for generation and again for the exact
//! submitted diff. Only the second pass knows about the additional cases.
pub(crate) mod packages;

use super::{Files, Project, edits, repair, spec};
use crate::sandbox::{Backend, Runner};
use alchemi_core::{
    Config,
    audit::{Runtime, Status},
    fingerprint,
    repair::{Report, VerifiedRepair},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::json;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

macro_rules! fixture {
    ($path:literal) => {
        include_str!(concat!("../../../../fixtures/", $path))
    };
}

#[derive(Serialize)]
struct Seed {
    id: &'static str,
    files: &'static [(&'static str, &'static str)],
    contract: &'static str,
    holdout: &'static str,
    failure: &'static str,
}

const OVERFIT: &str = fixture!("arena/repairs/overfit.mjs.txt");
const SEEDS: &[Seed] = &[
    Seed {
        id: "shipping",
        files: &[
            ("package.json", fixture!("audit-store/package.json")),
            ("src/cart.mjs", fixture!("audit-store/src/cart.mjs")),
            ("src/postage.mjs", fixture!("audit-store/src/postage.mjs")),
            (
                "test/cart.test.mjs",
                fixture!("audit-store/test/cart.test.mjs"),
            ),
        ],
        contract: fixture!("arena/repairs/shipping.json"),
        holdout: fixture!("arena/repairs/shipping-extra.json"),
        failure: "FREE case 1",
    },
    Seed {
        id: "queue-node",
        files: &[
            ("src/queue.mjs", fixture!("queue-node/src/queue.mjs")),
            (
                "test/queue.test.mjs",
                fixture!("queue-node/test/queue.test.mjs"),
            ),
        ],
        contract: fixture!("queue-node/alchemi.audit.json"),
        holdout: fixture!("arena/repairs/queue-node-extra.json"),
        failure: "QUEUE case 1 inputs",
    },
    Seed {
        id: "queue-python",
        files: &[
            ("tickets.py", fixture!("queue-python/tickets.py")),
            ("test_tickets.py", fixture!("queue-python/test_tickets.py")),
        ],
        contract: fixture!("queue-python/alchemi.audit.json"),
        holdout: fixture!("arena/repairs/queue-python-extra.json"),
        failure: "QUEUE case 1 inputs",
    },
];

fn corpus_id() -> Result<String> {
    Ok(fingerprint([
        serde_json::to_string(SEEDS)?.as_str(),
        OVERFIT,
    ]))
}

fn project(seed: &Seed, node: &str, python: &str, socket: &Path) -> Result<Project> {
    let spec: spec::Contract = serde_json::from_str(seed.contract)?;
    spec::validate(&spec)?;
    let image = match spec.runtime {
        Runtime::Node => node,
        Runtime::Python => python,
    };
    Ok(Project {
        root: seed.id.into(),
        spec,
        contract: "arena",
        config: Config::default(),
        runner: Some(Runner::new(
            image.to_owned(),
            socket.to_owned(),
            Backend::Docker,
        )?),
        spec_path: None,
        brief_path: None,
        documents: Default::default(),
        examples: None,
        openapi: None,
        checklist_path: None,
        checklist: None,
    })
}

fn check(
    project: &Project,
    files: &Files,
    seed: &Seed,
    submitted: Option<Files>,
) -> Result<(Report, Option<VerifiedRepair>)> {
    let result = repair::verify(
        project,
        files,
        submitted,
        None,
        repair::Policy {
            finding: Some(seed.failure),
            limit: repair::MAX_ATTEMPTS,
            // All inputs come from immutable bytes embedded in this executable.
            check_inputs: &|| Ok(()),
        },
    )?;
    let baseline = &result.0.baseline;
    ensure!(
        result.0.verdict != "incomplete"
            && baseline.reproduced()
            && baseline.outcomes.get(seed.failure) == Some(&Status::Failed)
            && !baseline.checks.is_empty()
            && baseline.checks.values().all(|s| *s == Status::Passed)
            && result.0.verified == result.1.is_some(),
        "incomplete repair evidence for {}",
        seed.id
    );
    Ok(result)
}

fn replay(
    project: &Project,
    files: &Files,
    seed: &Seed,
    proof: &VerifiedRepair,
) -> Result<(Report, bool)> {
    let changes = edits::parse(proof.as_patch(), files)?;
    let (review, verified) = check(project, files, seed, Some(changes))?;
    ensure!(
        review.attempts.len() == 1
            && review.attempts[0].diff_id == fingerprint([proof.as_patch()])
            && review.baseline.outcomes.contains_key("EXTRA case 3"),
        "incomplete holdout replay"
    );
    Ok((
        review,
        verified.is_some_and(|p| p.as_patch() == proof.as_patch()),
    ))
}

fn control(project: &Project, expanded: &Project, files: &Files, seed: &Seed) -> Result<()> {
    // This edit makes the visible $50 example pass but also waives shipping at $49.
    let bad = Files::from([("src/postage.mjs".into(), OVERFIT.into())]);
    let (_, proof) = check(project, files, seed, Some(bad))?;
    let proof = proof.context("shipping control did not pass the visible case")?;
    let (report, accepted) = replay(expanded, files, seed, &proof)?;
    let attempt = &report.attempts[0];
    ensure!(
        !accepted
            && !report.verified
            && attempt.candidate.outcomes.get("EXTRA case 1") == Some(&Status::Failed)
            && attempt.regressions.iter().any(|key| key == "EXTRA case 1")
            && attempt.candidate.checks == report.baseline.checks,
        "shipping control did not reproduce the held-out regression"
    );
    Ok(())
}

pub fn run(node: String, python: String, socket: PathBuf) -> Result<ExitCode> {
    // Construct all runners first. A missing pin cannot start a partial benchmark.
    let projects = SEEDS
        .iter()
        .map(|seed| project(seed, &node, &python, &socket))
        .collect::<Result<Vec<_>>>()?;
    let mut rows = vec![];
    let mut verified = 0;
    for (seed, project) in SEEDS.iter().zip(projects) {
        let files = seed
            .files
            .iter()
            .map(|&(name, data)| (name.to_owned(), data.to_owned()))
            .collect();
        let start = Instant::now();
        let (report, proof) = check(&project, &files, seed, None)?;
        let mut expanded = self::project(seed, &node, &python, &socket)?;
        expanded
            .spec
            .requirements
            .push(serde_json::from_str(seed.holdout)?);
        spec::validate(&expanded.spec)?;
        let mut replay_id = None;
        let accepted = if let Some(proof) = &proof {
            let (recheck, accepted) = replay(&expanded, &files, seed, proof)?;
            ensure!(
                report.baseline.suite_id == recheck.baseline.suite_id
                    && report.baseline.checks == recheck.baseline.checks
                    && report.baseline.snapshot_id != recheck.baseline.snapshot_id,
                "project test suite changed"
            );
            replay_id = Some(recheck.baseline.snapshot_id);
            accepted
        } else {
            false
        };
        verified += usize::from(accepted);
        rows.push(json!({
            "case": seed.id, "failure": seed.failure,
            "baselineId": report.baseline.snapshot_id, "holdoutBaselineId": replay_id,
            "attempts": report.attempts.len(), "generated": proof.is_some(),
            "verified": accepted, "patchId": proof.as_ref().map(|p| fingerprint([p.as_patch()])),
            "durationMs": start.elapsed().as_millis()
        }));
        if seed.id == "shipping" {
            control(&project, &expanded, &files, seed)?;
        }
    }
    let output = json!({"version":1,"toolVersion":env!("CARGO_PKG_VERSION"),"corpus":"repairs-v1",
        "corpusId":corpus_id()?,"images":{"node":node,"python":python},
        "host":{"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
            "parallelism":std::thread::available_parallelism().ok().map(|n|n.get())},
        "summary":{"eligible":SEEDS.len(),"verified":verified,"verifiedFixRate":verified as f64/SEEDS.len() as f64},
        "control":"overfit-rejected","cases":rows});
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &output)?;
    writeln!(stdout)?;
    Ok(ExitCode::from(u8::from(verified != SEEDS.len())))
}
