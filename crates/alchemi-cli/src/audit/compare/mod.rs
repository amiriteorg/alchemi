//! Each sample or scaling pass uses a fresh sandbox. Only the host sees both implementations.
mod http;
mod inputs;

use super::{Files, Project, execute, render, scaling, snapshot, spec, validate_spec_path};
use crate::{sandbox::Runner, sources};
use alchemi_core::{
    audit::{Case, Requirement},
    compare::{Comparison, Observation, Outcome, Probe, Report, Workload},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Separate local directory containing the reference implementation.
    #[arg(long)]
    against: PathBuf,
    /// Shared contract. Defaults to alchemi.audit.json in the reference directory.
    #[arg(long)]
    spec: Option<PathBuf>,
    /// Additional shared acceptance checklist.
    #[arg(long)]
    checklist: Option<PathBuf>,
    #[command(flatten)]
    documents: spec::Documents,
    /// Compare the shared contract's HTTP scenarios as well as function cases.
    #[arg(long)]
    api: bool,
    /// Require this candidate audit snapshot.
    #[arg(long)]
    snapshot: Option<String>,
    /// Require this reference snapshot.
    #[arg(long)]
    reference_snapshot: Option<String>,
    /// Maximum additional inputs, beyond all function examples.
    #[arg(long, default_value_t=8, value_parser=clap::value_parser!(u8).range(0..=16))]
    limit: u8,
    /// Compare scaling workloads after outputs match. Requires scaling cases.
    #[arg(long)]
    performance: bool,
    /// Full immutable ID of a local Node or Python image.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute engine socket or macOS VM bundle path.
    #[arg(long, visible_alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
    /// Spec output contains private inputs and reference answers. Review before use.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Text,
    Json,
    Html,
    Spec,
}

struct Side {
    project: Project,
    files: Files,
    id: String,
}

impl Side {
    fn load(root: PathBuf, args: &Args, expected: Option<&str>) -> Result<Self> {
        validate_spec_path(&root, args.spec.as_deref())?;
        let documents = args.documents.clone();
        let loaded = spec::load(
            &root,
            args.spec.as_deref(),
            None,
            args.checklist.as_deref(),
            &documents,
            false,
        )?;
        let project = Project {
            config: sources::config(&root)?,
            root,
            spec: loaded.spec,
            contract: loaded.contract,
            runner: Some(Runner::new(
                args.sandbox_image.clone(),
                args.docker_socket.clone(),
                args.sandbox_backend.unwrap_or_default(),
            )?),
            spec_path: args.spec.clone(),
            brief_path: None,
            checklist_path: args.checklist.clone(),
            checklist: loaded.checklist,
            documents,
            examples: loaded.examples,
            openapi: loaded.openapi,
        };
        let files = snapshot(
            &project.root,
            &sources::inventory(&project.root)?,
            project.has_journeys(),
        )?;
        let id = project.snapshot_id(&files)?;
        ensure!(
            expected.is_none_or(|s| s == id),
            "stale comparison snapshot"
        );
        Ok(Self { project, files, id })
    }

    fn observe(
        &self,
        call: &inputs::Input,
        reference: bool,
    ) -> Result<(Observation, Option<Value>)> {
        use Observation::*;
        let project = &self.project;
        let files = execute::runtime_files(&project.spec, &self.files)?;
        if !files.contains_key(call.seed.module.as_str()) {
            return Ok((Missing, None));
        }
        let runner = project
            .runner
            .as_ref()
            .context("missing comparison runner")?;
        let data = json!({
            "files":files, "module":call.seed.module, "export":call.seed.export,
            "args":call.args, "samples":1, "checkInputs":call.seed.preserve_args
        })
        .to_string();
        let run = || -> Result<Option<(Observation, Value, Vec<usize>)>> {
            let Some(bytes) = runner.example(project.spec.runtime, &data)? else {
                return Ok(None);
            };
            let mut reply: execute::Reply = serde_json::from_slice(&bytes)
                .ok()
                .context("invalid comparison response")?;
            ensure!(
                reply.valid_call(1, project.spec.runtime, call.seed),
                "invalid comparison samples"
            );
            ensure!(
                reply.values.iter().all(inputs::representable),
                "comparison output outside the safe numeric range"
            );
            let changed = reply
                .changed_args
                .and_then(|mut rows| rows.pop())
                .unwrap_or_default();
            if let Some(error) = reply.raised {
                // Unexpected exceptions on ordinary probes stay inconclusive.
                return Ok(call
                    .seed
                    .expect_error
                    .map(|_| (Raised, json!(error), changed)));
            }
            Ok(reply.values.pop().map(|value| (Returned, value, changed)))
        };
        let first = run()?;
        let second = run()?;
        match (first, second) {
            (Some((left, a, x)), Some((right, b, y)))
                if left == right && x == y && execute::matches_value(&a, &b) =>
            {
                if !x.is_empty() {
                    return Ok((Mutated, None));
                }
                if reference
                    && call.variation.is_none()
                    && !match &call.seed.expect {
                        Some(expected) => left == Returned && execute::matches_value(&a, expected),
                        None => left == Raised && json!(call.seed.expect_error) == a,
                    }
                {
                    Ok((Conflict, None))
                } else {
                    Ok((left, Some(a)))
                }
            }
            (None, None) => Ok((Failed, None)),
            _ => Ok((Unstable, None)),
        }
    }
}

// Only summarize the top-level change. Never include a field name, length or value.
fn describe(reference: &Value, candidate: &Value) -> Comparison {
    if execute::matches_value(reference, candidate) {
        return Comparison::Same;
    }
    match (reference, candidate) {
        (Value::Number(a), Value::Number(b)) if a.as_f64() < b.as_f64() => Comparison::Higher,
        (Value::Number(_), Value::Number(_)) => Comparison::Lower,
        (Value::Array(a), Value::Array(b)) if a.len() < b.len() => Comparison::LongerArray,
        (Value::Array(a), Value::Array(b)) if a.len() > b.len() => Comparison::ShorterArray,
        (Value::Object(a), Value::Object(b)) if a.keys().ne(b.keys()) => Comparison::ObjectKeys,
        (a, b) if std::mem::discriminant(a) != std::mem::discriminant(b) => Comparison::JsonType,
        _ => Comparison::Value,
    }
}

fn compare(
    reference: &Side,
    candidate: &Side,
    limit: u8,
    performance: bool,
    api: bool,
) -> Result<(Report, Vec<Requirement<Value>>)> {
    let contract = &reference.project.spec;
    ensure!(
        contract
            .requirements
            .iter()
            .flat_map(|r| &r.cases)
            .all(|c| c.args.iter().all(inputs::representable)
                && c.expect.as_ref().is_none_or(inputs::representable)),
        "comparison input outside the safe numeric range"
    );
    let calls = inputs::sample(contract, limit);
    if api {
        ensure!(
            contract.requirements.iter().any(|r| !r.api.is_empty()),
            "--api requires at least one HTTP scenario"
        );
        for step in contract
            .requirements
            .iter()
            .flat_map(|r| &r.api)
            .flat_map(|s| &s.steps)
        {
            use alchemi_core::api::Expected;
            let answer = match &step.expect {
                Expected::Schema { json, .. } => json.as_ref(),
                Expected::Json { json, .. } => Some(json),
                Expected::Empty { .. } => None,
            };
            ensure!(
                step.json.as_ref().is_none_or(inputs::representable)
                    && answer.is_none_or(inputs::representable),
                "HTTP comparison input outside the safe numeric range"
            );
        }
    } else {
        ensure!(
            !calls.is_empty(),
            "comparison requires at least one function case or --api with HTTP scenarios"
        );
    }
    if performance {
        let mut workloads = calls
            .iter()
            .filter(|c| c.variation.is_none())
            .filter_map(|c| c.seed.scaling.as_ref())
            .peekable();
        ensure!(
            workloads.peek().is_some(),
            "--performance requires at least one scaling case"
        );
        ensure!(
            workloads.all(|s| s.expected.iter().all(inputs::representable)),
            "scaling output outside the safe numeric range"
        );
    }
    let mut probes = vec![];
    let mut additions = vec![];
    for (i, call) in calls.iter().enumerate() {
        let (left, answer) = reference.observe(call, true)?;
        let (right, actual) = candidate.observe(call, false)?;
        let probe = Probe {
            requirement_id: call.requirement.to_string(),
            case: call.index,
            module: call.seed.module.clone(),
            export: call.seed.export.clone(),
            variation: call.variation,
            preserve_args: call.seed.preserve_args,
            reference: left,
            candidate: right,
            comparison: match (left, right) {
                (Observation::Returned | Observation::Raised, Observation::Mutated) => {
                    Some(Comparison::ChangedArgs)
                }
                (Observation::Raised, Observation::Returned) => Some(Comparison::Accepted),
                (Observation::Raised, Observation::Raised) if answer != actual => {
                    Some(Comparison::ErrorClass)
                }
                _ => answer
                    .as_ref()
                    .zip(actual.as_ref())
                    .map(|(a, b)| describe(a, b)),
            },
        };
        ensure!(
            reference.id != candidate.id || probe.outcome() != Outcome::Changed,
            "identical snapshots returned different results"
        );
        if probe.outcome() == Outcome::Changed && call.variation.is_some() {
            additions.push(Requirement {
                id: format!("REPLAY-{:03}", i + 1),
                title: format!(
                    "Preserve reference behavior near {} case {}",
                    call.requirement, call.index
                ),
                cases: vec![Case {
                    module: probe.module.clone(),
                    export: probe.export.clone(),
                    args: call.args.clone(),
                    expect: Some(answer.context("missing reference observation")?),
                    expect_error: None,
                    preserve_args: call.seed.preserve_args,
                    max_median_ms: None,
                    scaling: None,
                }],
                table: None,
                invariants: vec![],
                generated: vec![],
                journeys: vec![],
                api: vec![],
            });
        }
        probes.push(probe);
    }
    let mut report = Report {
        version: 1,
        snapshot_id: candidate.id.clone(),
        reference_snapshot_id: reference.id.clone(),
        image: reference
            .project
            .runner
            .as_ref()
            .context("missing runner")?
            .image
            .clone(),
        runtime: contract.runtime,
        limit,
        trials: vec![],
        http: if api {
            http::compare(reference, candidate)?
        } else {
            vec![]
        },
        performance: None,
        summary: Default::default(),
        verdict: "incomplete",
    };
    report.finish(probes);
    if performance {
        let mut workloads = vec![];
        if report.verdict == "matched" {
            let left = execute::runtime_files(contract, &reference.files)?;
            let right = execute::runtime_files(contract, &candidate.files)?;
            let runner = reference
                .project
                .runner
                .as_ref()
                .context("missing comparison runner")?;
            for (i, call) in calls.iter().take(report.summary.seeds).enumerate() {
                let Some(config) = &call.seed.scaling else {
                    continue;
                };
                let [reference, candidate] = scaling::measure_sides(
                    contract.runtime,
                    call.seed,
                    config,
                    [&left, &right],
                    runner,
                );
                workloads.push(Workload {
                    trial: i + 1,
                    reference,
                    candidate,
                    trends: None,
                });
            }
        }
        report.assess_performance(workloads);
    }
    Ok((report, additions))
}

fn write_performance(out: &mut impl Write, workloads: &[Workload]) -> io::Result<()> {
    if workloads.is_empty() {
        return writeln!(
            out,
            "Performance comparison skipped until sampled behavior matches."
        );
    }
    for w in workloads {
        writeln!(
            out,
            "\nWorkload #{}   Reference {:?}   Candidate {:?}",
            w.trial, w.reference.reason, w.candidate.reason
        )?;
        if let Some(trends) = w.trends {
            for (i, trend) in trends.iter().enumerate() {
                let times = |m: &alchemi_core::scaling::Measurement| {
                    let [a, b] = [0, 1].map(|j| &m.runs[j].levels[i]);
                    format!(
                        "{:.3}/{:.3} ms (p95 {:.3}/{:.3})",
                        a.median_ms, b.median_ms, a.p95_ms, b.p95_ms
                    )
                };
                writeln!(
                    out,
                    "  Size {}  {:?}   medians {} → {}",
                    w.reference.sizes[i],
                    trend,
                    times(&w.reference),
                    times(&w.candidate)
                )?;
            }
        } else {
            for (side, m) in [("Reference", &w.reference), ("Candidate", &w.candidate)] {
                if !m.mutated_sizes.is_empty() {
                    writeln!(
                        out,
                        "  {side} changed caller inputs at sizes {:?}",
                        m.mutated_sizes
                    )?;
                }
                if !m.mismatch_sizes.is_empty() {
                    writeln!(
                        out,
                        "  {side} returned incorrect results at sizes {:?}",
                        m.mismatch_sizes
                    )?;
                }
            }
        }
    }
    if workloads[0].trends.is_none() {
        writeln!(
            out,
            "Timing withheld. Verify every scaled result on both projects."
        )
    } else {
        writeln!(
            out,
            "Two passes of 21 samples per size. Material changes exceed both 25% and 0.5 ms."
        )
    }
}

fn print(report: &Report, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Html => return render::html(&mut out, include_str!("report.html"), report),
        Format::Json => serde_json::to_writer_pretty(&mut out, report)?,
        Format::Text => {
            let s = &report.summary;
            writeln!(out, "Alchemi compare  /  {}", report.verdict.to_uppercase())?;
            writeln!(
                out,
                "{} examples   {} generated   {} matched   {} changed   {} inconclusive",
                s.seeds, s.generated, s.matched, s.changed, s.inconclusive
            )?;
            if !report.http.is_empty() {
                writeln!(out, "{} HTTP requests included in the totals", s.requests)?;
                for row in &report.http {
                    let status = |r: &alchemi_core::compare::HttpObservation| {
                        r.status.map_or_else(
                            || format!("{:?}", r.state),
                            |code| format!("{code} {:?}", r.state),
                        )
                    };
                    writeln!(
                        out,
                        "  {} api {} step {}   {}   {:?}   {} → {}   {}",
                        row.requirement_id,
                        row.scenario,
                        row.step,
                        row.method.label(),
                        row.result,
                        status(&row.reference),
                        status(&row.candidate),
                        row.comparison
                            .map_or_else(|| "unclear".into(), |change| format!("{change:?}"))
                    )?;
                }
                writeln!(
                    out,
                    "A change can still satisfy the contract. Review client expectations before accepting it."
                )?;
            }
            if let Some(workloads) = &report.performance {
                write_performance(&mut out, workloads)?;
            }
            for (i, t) in report.trials.iter().enumerate() {
                let p = &t.probe;
                let origin = p.variation.map_or_else(
                    || "Original example".into(),
                    |v| {
                        format!(
                            "{:?} argument {} at depth {}",
                            v.change, v.argument, v.depth
                        )
                    },
                );
                writeln!(
                    out,
                    "\n#{}  {:?}   {} case {}   {} / {}",
                    i + 1,
                    t.result,
                    p.requirement_id,
                    p.case,
                    p.module,
                    p.export
                )?;
                if p.comparison == Some(Comparison::ChangedArgs) {
                    writeln!(out, "  Candidate changed caller inputs on both runs.")?;
                } else if let Some(comparison) = p.comparison {
                    writeln!(out, "  Output   {comparison:?}")?;
                }
                writeln!(
                    out,
                    "  {origin}   Reference {:?}   Candidate {:?}",
                    p.reference, p.candidate
                )?;
            }
            writeln!(
                out,
                "\nReference   {}\nCandidate   {}",
                report.reference_snapshot_id, report.snapshot_id
            )?;
            if report.performance.is_some() {
                write!(
                    out,
                    "Review scaling budgets and repeat uncertain timings on an idle machine."
                )?;
            } else if report.http.is_empty() {
                write!(
                    out,
                    "Review changed behavior before adopting reference answers. Results cover sampled function outputs and requested input checks."
                )?;
            }
        }
        Format::Spec => unreachable!(),
    }
    writeln!(out)?;
    Ok(())
}

pub fn run(mut args: Args) -> Result<ExitCode> {
    ensure!(
        !args.performance || !matches!(args.format, Format::Spec),
        "--performance cannot export a contract"
    );
    let root = args.path.canonicalize().context("cannot open candidate")?;
    let base = args
        .against
        .canonicalize()
        .context("cannot open reference")?;
    ensure!(
        root.is_dir() && base.is_dir() && !root.starts_with(&base) && !base.starts_with(&root),
        "use two separate, non-overlapping project directories"
    );
    let api = args.api || args.documents.openapi.is_some();
    ensure!(
        !api || !matches!(args.format, Format::Spec),
        "HTTP comparisons cannot export a contract"
    );
    if args.spec.is_none()
        && (args.documents.openapi.is_none() || base.join("alchemi.audit.json").try_exists()?)
    {
        args.spec = Some(base.join("alchemi.audit.json"));
    }
    if args.documents.markdown.promises && args.documents.markdown.examples.is_none() {
        args.documents.markdown.examples = Some(base.join("README.md"));
    }
    let mut reference = Side::load(base, &args, args.reference_snapshot.as_deref())?;
    let candidate = Side::load(root, &args, args.snapshot.as_deref())?;
    // A concurrent edit between the two reads must never select different contracts.
    reference.project.check_fresh(&reference.files)?;
    ensure!(
        serde_json::to_string(&reference.project.spec)?
            == serde_json::to_string(&candidate.project.spec)?
            && reference.project.examples == candidate.project.examples
            && reference.project.checklist == candidate.project.checklist
            && reference.project.openapi == candidate.project.openapi,
        "comparison inputs changed"
    );
    if args.documents.markdown.promises {
        let docs = reference
            .project
            .examples
            .as_ref()
            .context("missing promise evidence")?;
        ensure!(
            docs.entries.iter().all(|e| !e.example_lines.is_empty()),
            "comparison requires examples for every promise and supported documentation block. Run audit --promises to review gaps"
        );
    }
    if let Some(doc) = &reference.project.openapi {
        ensure!(
            doc.entries.iter().all(|op| op.gap.is_none()),
            "comparison requires complete OpenAPI coverage. Run audit to review gaps"
        );
    }
    let (report, additions) = compare(&reference, &candidate, args.limit, args.performance, api)?;
    for side in [&reference, &candidate] {
        side.project.check_fresh(&side.files)?;
    }
    if matches!(args.format, Format::Spec) {
        ensure!(
            report.verdict != "incomplete",
            "cannot export incomplete evidence"
        );
        if additions.is_empty() {
            eprintln!("No new changed inputs to export.");
            return Ok(ExitCode::from(1));
        }
        let contract = &mut reference.project.spec;
        contract.requirements.extend(additions);
        spec::validate(contract)?;
        super::table::check_conflicts(contract)?;
        super::table::restore(contract);
        let text = serde_json::to_string_pretty(contract)?;
        ensure!(
            text.len() < 2 * 1024 * 1024,
            "expanded contract exceeds 2 MiB"
        );
        writeln!(io::stdout().lock(), "{text}")?;
        return Ok(ExitCode::SUCCESS);
    }
    print(&report, args.format)?;
    Ok(ExitCode::from(match report.verdict {
        "matched" => 0,
        "changed" | "regressed" | "overBudget" => 1,
        _ => 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn describe_changes_without_values() {
        for (a, b, kind) in [
            (json!(2), json!(2.0), Comparison::Same),
            (json!(3), json!(2.5), Comparison::Lower),
            (json!([3]), json!([]), Comparison::ShorterArray),
            (json!([3]), json!([2]), Comparison::Value),
            (
                json!({"key":true}),
                json!({"other":true}),
                Comparison::ObjectKeys,
            ),
            (json!(false), json!(0), Comparison::JsonType),
            (json!(null), json!(null), Comparison::Same),
        ] {
            assert_eq!(describe(&a, &b), kind);
        }
    }
}
