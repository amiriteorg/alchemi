//! Evaluate one syntax mutation at a time in disposable audit containers.
mod locations;
use super::Format;
use super::{Files, Project, edits, graph, snapshot, spec, validate_spec_path};
use crate::analyzers::Reviews;
use crate::{sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax, challenge::Mutation};
use alchemi_core::{
    audit::{Audit, ReviewInputs, Runtime},
    challenge::{Evidence, Report, Review, Summary, Trial, classify},
    fingerprint,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

#[derive(clap::Args)]
pub(super) struct Selection {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Optional independent JSON acceptance contract.
    #[arg(long)]
    spec: Option<PathBuf>,
    /// Require every Markdown checklist item and run its additional examples.
    #[arg(long)]
    checklist: Option<PathBuf>,
    #[command(flatten)]
    documents: spec::Documents,
    /// Require the snapshot ID from the last audit.
    #[arg(long)]
    snapshot: Option<String>,
    #[command(flatten)]
    reviews: Reviews,
    /// Limit mutations to files changed against this Git revision. Always run the full suite.
    #[arg(long, conflicts_with = "Reviews")]
    diff: Option<String>,
    /// Maximum sampled changes. Review imports restrict selection to their line ranges.
    #[arg(long,default_value_t=6,value_parser=clap::value_parser!(u8).range(1..=16))]
    limit: u8,
    /// Local immutable Node or Python image ID.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute engine socket or macOS VM bundle path.
    #[arg(long, visible_alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
}

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    selection: Selection,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

fn eligible(name: &str, runtime: Runtime, syntax: &WebSyntax) -> bool {
    edits::eligible(name)
        && match runtime {
            Runtime::Node => syntax.supports(name),
            Runtime::Python => name.ends_with(".py"),
        }
        && ![".d.ts", ".d.mts", ".d.cts"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

fn sample(
    files: &Files,
    scope: Option<&BTreeSet<String>>,
    runtime: Runtime,
    limit: usize,
) -> Result<(usize, Vec<(String, Mutation)>)> {
    let mut syntax = WebSyntax::default();
    let mut py = alchemi_adapters::python::PythonSyntax::default();
    let mut groups = Vec::new();
    let mut available = 0;
    for (name, source) in files {
        if !eligible(name, runtime, &syntax) || scope.is_some_and(|s| !s.contains(name)) {
            continue;
        }
        let (count, sites) = match runtime {
            Runtime::Node => syntax.mutations(name, source, limit)?,
            Runtime::Python => py.mutations(source, limit)?,
        };
        available += count;
        if count > 0 && groups.len() < limit {
            groups.push((name, sites.into_iter()));
        }
    }
    let mut selected = vec![];
    while selected.len() < limit && selected.len() < available {
        for (file, sites) in &mut groups {
            if let Some(site) = sites.next() {
                selected.push(((*file).clone(), site));
                if selected.len() == limit {
                    break;
                }
            }
        }
    }
    Ok((available, selected))
}

fn evaluate(project: &Project, original: &Files, files: &Files) -> Result<Audit> {
    let result = project.evaluate(files, None, vec![], vec![])?;
    project.check_fresh(original)?;
    Ok(result)
}

pub(super) struct Experiment {
    pub project: Project,
    pub original: Files,
    scope: Option<BTreeSet<String>>,
    sources: Reviews,
    inputs: Option<ReviewInputs>,
    review: Option<Review>,
    diff: Option<String>,
    limit: usize,
}

impl Experiment {
    pub fn check_fresh(&self) -> Result<()> {
        self.project.check_fresh(&self.original)?;
        self.sources
            .check_imports(&self.project.root, &self.inputs)?;
        ensure!(
            self.scope == scope(&self.project, self.diff.as_deref())?,
            "changed file selection is stale"
        );
        Ok(())
    }

    fn select(
        &self,
        base: &Files,
        review: Option<&mut Review>,
    ) -> Result<(usize, Vec<(String, Mutation)>)> {
        if let Some(review) = review {
            locations::sample(base, self.project.spec.runtime, review, self.limit)
        } else {
            sample(
                base,
                self.scope.as_ref(),
                self.project.spec.runtime,
                self.limit,
            )
        }
    }

    // Reconstruct from the same deterministic sample, without trusting a report as patch input.
    pub fn replay(&self, base: &Files, trial: &Trial) -> Result<Files> {
        let (_, selected) = self.select(base, self.review.clone().as_mut())?;
        let (file, site) = selected
            .into_iter()
            .find(|(file, site)| {
                file == &trial.file && site.line == trial.line && site.column == trial.column
            })
            .context("mutation site missing")?;
        let mut files = base.clone();
        files
            .get_mut(&file)
            .context("missing target")?
            .replace_range(site.span, site.replacement);
        ensure!(
            self.project.snapshot_id(&files)? == trial.snapshot_id,
            "replay snapshot mismatch"
        );
        Ok(files)
    }

    // The baseline may include candidate tests. Freshness always refers to the unmodified checkout.
    pub fn measure(&self, base: &Files, strict: bool) -> Result<(Report, Option<u32>)> {
        let project = &self.project;
        let original = &self.original;
        let mut first = evaluate(project, original, base)?;
        let count = first.test_suite().map(|s| s.collected);
        if strict {
            ensure!(
                first.verdict == "passed",
                "strengthen requires a passing audit"
            );
        }
        let mut report = Report {
            review: self.review.clone(),
            version: 1,
            snapshot_id: first.snapshot_id.clone(),
            image: first.image.clone().context("missing image")?,
            contract: first.contract,
            python_tests: project.spec.python_tests,
            node_tests: project.spec.node_tests,
            baseline: vec![Evidence::collect(&first)],
            summary: Summary::default(),
            trials: vec![],
            verdict: "incomplete",
            reason: "",
        };
        if report.baseline[0].ready() {
            let second = evaluate(project, original, base)?;
            if strict {
                ensure!(second.verdict == "passed", "second baseline did not pass");
            }
            report.baseline.push(Evidence::collect(&second));
        }
        if !report.ready() {
            report.finish();
            return Ok((report, count));
        }
        let graph = graph::Graph::new(&mut first.modules, first.runtime == Runtime::Python);
        let (available, selected) = self.select(base, report.review.as_mut())?;
        report.summary.available = available;
        for (file, site) in selected {
            let related_tests = graph.affected(BTreeSet::from([file.clone()])).tests;
            let mut files = base.clone();
            let id = fingerprint([
                "mutation/v1",
                &file,
                &base[&file],
                &site.span.start.to_string(),
                site.replacement,
            ]);
            files
                .get_mut(&file)
                .context("missing target")?
                .replace_range(site.span, site.replacement);
            let snapshot_id = project.snapshot_id(&files)?;
            let mut runs = vec![];
            for _ in 0..2 {
                let audit = evaluate(project, original, &files)?;
                ensure!(
                    audit.snapshot_id == snapshot_id,
                    "mutation snapshot mismatch"
                );
                let mut evidence = Evidence::collect(&audit);
                if evidence.suite_id != report.baseline[0].suite_id {
                    evidence.complete = false;
                }
                let stop = !evidence.complete || !evidence.prerequisites;
                runs.push(evidence);
                if stop {
                    break;
                }
            }
            let (result, witnesses) = classify(&runs);
            report.trials.push(Trial {
                id,
                file,
                line: site.line,
                column: site.column,
                kind: site.kind,
                guidance: site.guidance,
                related_tests,
                snapshot_id,
                runs,
                result,
                witnesses,
            });
        }
        report.finish();
        Ok((report, count))
    }
}

pub(super) fn print_review(out: &mut impl Write, report: &Report) -> Result<()> {
    if let Some(review) = &report.review {
        writeln!(out, "Review inputs   {}", review.id)?;
        if let Some(proof) = review.sarif_integrity {
            super::render::integrity(out, proof)?;
        }
        writeln!(
            out,
            "Trials measure the tests. They cannot confirm or dismiss a review finding."
        )?;
        for t in &review.targets {
            let state = match t.available {
                None => "Baseline unavailable".into(),
                Some(0) => "No eligible operator".into(),
                Some(_) if t.trials.is_empty() => "Outside sample limit".into(),
                Some(n) => format!(
                    "{} of {n} operators sampled   Trials {}",
                    t.trials.len(),
                    t.trials
                        .iter()
                        .map(|i| (i + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            writeln!(
                out,
                "  {:?}   {}:{}-{}   {}   {}   {state}",
                t.priority, t.file, t.line, t.end_line, t.rule, t.evidence
            )?;
        }
    }
    Ok(())
}

fn print(report: &Report, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    if matches!(format, Format::Html) {
        return super::render::html(&mut out, include_str!("challenge.html"), report);
    }
    if matches!(format, Format::Json) {
        serde_json::to_writer_pretty(&mut out, report)?;
        writeln!(out)?;
        return Ok(());
    }
    let summary = &report.summary;
    writeln!(
        out,
        "Alchemi challenge  /  {}",
        report.verdict.to_uppercase()
    )?;
    writeln!(out, "{}", report.reason)?;
    writeln!(
        out,
        "Sampled {} of {} operators   {} detected   {} survived   {} confirmed gaps   {} inconclusive",
        report.trials.len(),
        summary.available,
        summary.detected,
        summary.survived,
        summary.confirmed_gaps,
        summary.inconclusive
    )?;
    print_review(&mut out, report)?;
    for (index, trial) in report.trials.iter().enumerate() {
        if report.review.is_some() {
            write!(out, "\nTrial {}", index + 1)?;
        }
        writeln!(
            out,
            "\n{:?}   {}:{}:{}   {}",
            trial.result, trial.file, trial.line, trial.column, trial.kind
        )?;
        if trial
            .runs
            .iter()
            .any(|r| r.suite_id.is_some() && r.suite_id != report.baseline[0].suite_id)
        {
            writeln!(out, "  The collected tests changed from the baseline.")?;
        }
        if !trial.witnesses.is_empty() {
            writeln!(
                out,
                "  Missed by {}   {}",
                report.python_tests.map_or(
                    if report.node_tests.is_some() {
                        "node:test"
                    } else {
                        "npm test"
                    },
                    |framework| framework.label()
                ),
                trial.witnesses.join(", ")
            )?;
        }
        if trial.result == alchemi_core::challenge::Outcome::Survived {
            writeln!(out, "  {}", trial.guidance)?;
            if !trial.related_tests.is_empty() {
                writeln!(out, "  Related tests   {}", trial.related_tests.join(", "))?;
            }
        }
    }
    writeln!(out, "\nOriginal snapshot   {}", report.snapshot_id)?;
    Ok(())
}

fn scope(project: &Project, diff: Option<&str>) -> Result<Option<BTreeSet<String>>> {
    diff.map(|base| sources::changed(&project.root, base))
        .transpose()
        .map(|set| set.map(|s| s.into_iter().collect()))
}

pub(super) fn prepare(args: Selection) -> Result<Experiment> {
    let root = args
        .path
        .canonicalize()
        .context("cannot open challenge root")?;
    ensure!(root.is_dir(), "challenge path must be a directory");
    validate_spec_path(&root, args.spec.as_deref())?;
    let spec::Loaded {
        spec,
        contract,
        checklist,
        examples,
        openapi,
    } = spec::load(
        &root,
        args.spec.as_deref(),
        None,
        args.checklist.as_deref(),
        &args.documents,
        false,
    )?;
    ensure!(
        spec.runtime == Runtime::Node || spec.python_tests.is_some(),
        "Python challenges require pythonTests in the audit contract"
    );
    let project = Project {
        config: sources::config(&root)?,
        root,
        spec,
        contract,
        runner: Some(Runner::new(
            args.sandbox_image,
            args.docker_socket,
            args.sandbox_backend.unwrap_or_default(),
        )?),
        spec_path: args.spec,
        documents: args.documents,
        examples,
        openapi,
        checklist_path: args.checklist,
        checklist,
        brief_path: None,
    };
    let files = snapshot(
        &project.root,
        &sources::inventory(&project.root)?,
        project.has_journeys(),
    )?;
    if let Some(id) = args.snapshot {
        ensure!(
            id == project.snapshot_id(&files)?,
            "stale audit snapshot, run audit again"
        );
    }
    let (inputs, review) = locations::load(&args.reviews, &project.root)?;
    Ok(Experiment {
        sources: args.reviews,
        inputs,
        review,
        scope: scope(&project, args.diff.as_deref())?,
        project,
        original: files,
        diff: args.diff,
        limit: args.limit.into(),
    })
}

pub fn run(args: Args) -> Result<ExitCode> {
    let experiment = prepare(args.selection)?;
    let (report, _) = experiment.measure(&experiment.original, false)?;
    experiment.check_fresh()?;
    print(&report, args.format)?;
    Ok(ExitCode::from(match report.verdict {
        "detected" => 0,
        "gaps" => 1,
        _ => 2,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_cycles_across_files_and_ignores_tests() {
        let files = [
            "a.ts",
            "b.ts",
            "c.test.ts",
            "Tests/x.ts",
            "src/.hidden.ts",
            "lib.d.mts",
        ]
        .map(|path| (path.to_string(), "const x = a+b*c;".to_string()))
        .into_iter()
        .collect();
        let (available, sites) = sample(&files, None, Runtime::Node, 3).unwrap();
        assert_eq!(available, 4);
        assert_eq!(
            sites.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
            ["a.ts", "b.ts", "a.ts"]
        );
        assert!(sites[0].1.span.start < sites[2].1.span.start);
    }
}
