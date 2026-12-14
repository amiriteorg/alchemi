//! Probe one independent check against immutable first-parent Git snapshots.
use super::super::{Selection, api, browser, execute, spec, suite};
use super::base;
use crate::sandbox::{Backend, Runner};
use alchemi_core::{
    audit::{Case, Status},
    bisect::{Attempt, Report, Signal, Verdict},
    fingerprint,
};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Expected passing ancestor, at most 32 first-parent steps behind --bad.
    #[arg(long)]
    good: String,
    /// Expected failing revision.
    #[arg(long, default_value = "HEAD")]
    bad: String,
    /// Exact review outcome key or configured native suite (node:test, unittest, pytest).
    #[arg(long)]
    test: String,
    /// Trusted JSON acceptance contract outside the checkout.
    #[arg(long)]
    spec: PathBuf,
    #[arg(long)]
    sandbox_image: String,
    #[arg(long, visible_alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    #[arg(long, value_enum, default_value = "docker")]
    sandbox_backend: Backend,
}

pub(super) enum Target<'a> {
    Case(&'a Case<Value>, bool),
    Step(&'a alchemi_core::api::Scenario<Value>, usize),
    Journey(&'a alchemi_core::journey::Journey, &'a str, usize),
    Native,
}

impl<'a> Target<'a> {
    pub(super) fn select(contract: &'a spec::Contract, key: &str) -> Result<Self> {
        if (key == "node:test" && contract.node_tests.is_some())
            || contract.python_tests.is_some_and(|p| p.label() == key)
        {
            return Ok(Self::Native);
        }
        for r in &contract.requirements {
            for (i, c) in r.cases.iter().enumerate() {
                let name = format!("{} case {}", r.id, i + 1);
                if key == name {
                    return Ok(Self::Case(c, false));
                }
                if c.preserve_args && key == format!("{name} inputs") {
                    return Ok(Self::Case(c, true));
                }
            }
            for (i, s) in r.api.iter().enumerate() {
                for j in 0..s.steps.len() {
                    if key == alchemi_core::api::key(&r.id, i, j) {
                        return Ok(Self::Step(s, j));
                    }
                }
            }
            for (i, j) in r.journeys.iter().enumerate() {
                if key == format!("{} journey {}", r.id, i + 1) {
                    return Ok(Self::Journey(j, &r.id, i + 1));
                }
            }
        }
        anyhow::bail!("select an exact case, API step, journey or native suite from the contract")
    }

    pub(super) fn probe(
        &self,
        contract: &spec::Contract,
        serialized: &str,
        files: &execute::Files,
        runner: &Runner,
    ) -> Result<(String, [Attempt; 2])> {
        let selected = if matches!(self, Self::Journey(..)) {
            execute::select(contract, files, true)?
                .into_iter()
                .filter(|(k, _)| browser::available(k))
                .collect()
        } else {
            execute::runtime_files(contract, files)?
        };
        let snapshot_id = fingerprint(
            ["bisect/v1", &runner.identity, serialized]
                .into_iter()
                .chain(selected.iter().flat_map(|(&k, &v)| [k, v])),
        );
        let attempt = || self.observe(contract, &selected, runner);
        Ok((snapshot_id, [attempt(), attempt()]))
    }

    fn observe(
        &self,
        contract: &spec::Contract,
        selected: &std::collections::BTreeMap<&str, &str>,
        runner: &Runner,
    ) -> Attempt {
        use Signal::*;
        let mut suite = None;
        let signal = match *self {
            Self::Case(case, inputs) => {
                let result = execute::observe(contract.runtime, case, selected, Some(runner));
                if result.samples == 0 || result.status == Status::Unverified {
                    Unverified
                } else if inputs {
                    match result.input_check.map(|c| c.status) {
                        Some(Status::Passed) => Passed,
                        Some(Status::Failed) => InputMutation,
                        _ => Unverified,
                    }
                } else if result.status == Status::Passed {
                    Passed
                } else if result.mutated() {
                    InputMutation
                } else if result.output_mismatch && result.error_check.is_some() {
                    ErrorMismatch
                } else if result.output_mismatch {
                    OutputMismatch
                } else {
                    Performance
                }
            }
            Self::Step(s, i) => {
                let result = api::observe(contract.runtime, s, selected, Some(runner));
                if result.steps.len() != s.steps.len()
                    || result.steps[..i]
                        .iter()
                        .any(|step| step.status != Status::Passed)
                {
                    Unverified
                } else {
                    let step = &result.steps[i];
                    match step.status {
                        Status::Passed => Passed,
                        Status::Failed if step.witnessed() => ResponseMismatch,
                        _ => Unverified,
                    }
                }
            }
            Self::Journey(j, id, i) => {
                let result = browser::observe(j, selected, Some(runner), id, i, &mut vec![]);
                match result.status {
                    Status::Passed => Passed,
                    Status::Failed
                        if result.blocked_requests == Some(0) && result.page_errors == Some(0) =>
                    {
                        JourneyMismatch
                    }
                    _ => Unverified,
                }
            }
            Self::Native => {
                suite = suite::replay(contract, selected, runner);
                match &suite {
                    Some(t) if t.collected > 0 && t.skipped == 0 => {
                        if t.failed == 0 {
                            Passed
                        } else {
                            TestFailures
                        }
                    }
                    _ => Unverified,
                }
            }
        };
        Attempt { signal, suite }
    }
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args.path.canonicalize()?;
    let good = base::resolve(&root, &args.good)?;
    let bad = base::resolve(&root, &args.bad)?;
    let history = base::first_parent(&root, &good, &bad)?;
    let load = || -> Result<spec::Contract> {
        ensure!(
            !args.spec.canonicalize()?.starts_with(&root),
            "bisect requires an external contract"
        );
        Ok(spec::load(
            &root,
            Some(&args.spec),
            None,
            None,
            &spec::Documents::default(),
            false,
        )?
        .spec)
    };
    let contract = load()?;
    let serialized = serde_json::to_string(&contract)?;
    let target = Target::select(&contract, &args.test)?;
    let selection = Selection {
        browser: matches!(target, Target::Journey(..)),
        ..Default::default()
    };
    let runner = Runner::new(args.sandbox_image, args.docker_socket, args.sandbox_backend)?;
    let report = Report::search(
        args.test,
        runner.image.clone(),
        history,
        |commit| -> Result<_> {
            let files = base::load(&root, commit, selection)?;
            target.probe(&contract, &serialized, &files, &runner)
        },
    )?;
    ensure!(
        base::resolve(&root, &args.good)? == good
            && base::resolve(&root, &args.bad)? == bad
            && serde_json::to_string(&load()?)? == serialized,
        "bisect inputs changed, rerun with pinned revisions and a stable contract"
    );
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &report)?;
    writeln!(out)?;
    Ok(if report.verdict == Verdict::Located {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}
