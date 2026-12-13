//! Evaluate one syntax mutation at a time in disposable audit containers.
use super::Format;
use super::{Files, Project, edits, graph, snapshot, spec, validate_spec_path};
use crate::{sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax, challenge::Mutation};
use alchemi_core::{
    audit::{Audit, Runtime},
    challenge::{Evidence, Report, Summary, Trial, classify},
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
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Optional independent JSON acceptance contract.
    #[arg(long)]
    spec: Option<PathBuf>,
    /// Require every Markdown checklist item and run its additional examples.
    #[arg(long)]
    checklist: Option<PathBuf>,
    /// Check literal calls documented in JavaScript, TypeScript or Python Markdown fences.
    #[arg(long)]
    examples: Option<PathBuf>,
    /// Require the snapshot ID from the last audit.
    #[arg(long)]
    snapshot: Option<String>,
    /// Limit mutations to files changed against this Git revision. Always run the full suite.
    #[arg(long)]
    diff: Option<String>,
    /// Maximum sampled changes, cycling through files in path order.
    #[arg(long,default_value_t=6,value_parser=clap::value_parser!(u8).range(1..=16))]
    limit: u8,
    /// Local immutable Node or Python image ID.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute path to a local Docker socket.
    #[arg(long)]
    docker_socket: PathBuf,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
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
        if !edits::eligible(name)
            || (runtime == Runtime::Node && !syntax.supports(name))
            || (runtime == Runtime::Python && !name.ends_with(".py"))
            || scope.is_some_and(|s| !s.contains(name))
            || [".d.ts", ".d.mts", ".d.cts"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        {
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

fn challenge(
    project: &Project,
    original: &Files,
    scope: Option<&BTreeSet<String>>,
    limit: usize,
) -> Result<Report> {
    let mut first = evaluate(project, original, original)?;
    let mut report = Report {
        version: 1,
        snapshot_id: first.snapshot_id.clone(),
        image: first.image.clone().context("missing image")?,
        contract: first.contract,
        python_tests: project.spec.python_tests,
        baseline: vec![Evidence::collect(&first)],
        summary: Summary::default(),
        trials: vec![],
        verdict: "incomplete",
        reason: "",
    };
    if report.baseline[0].ready() {
        report
            .baseline
            .push(Evidence::collect(&evaluate(project, original, original)?));
    }
    if !report.ready() {
        report.finish();
        return Ok(report);
    }
    let graph = graph::Graph::new(&mut first.modules, first.runtime == Runtime::Python);
    let (available, selected) = sample(original, scope, first.runtime, limit)?;
    report.summary.available = available;
    for (file, site) in selected {
        let related_tests = graph.affected(BTreeSet::from([file.clone()])).tests;
        let mut files = original.clone();
        let id = fingerprint([
            "mutation/v1",
            &file,
            &original[&file],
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
    Ok(report)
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
    for trial in &report.trials {
        writeln!(
            out,
            "\n{:?}   {}:{}:{}   {}",
            trial.result, trial.file, trial.line, trial.column, trial.kind
        )?;
        if !trial.witnesses.is_empty() {
            writeln!(
                out,
                "  Missed by {}   {}",
                report
                    .python_tests
                    .map_or("npm test", |framework| framework.label()),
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

pub fn run(args: Args) -> Result<ExitCode> {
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
    } = spec::load(
        &root,
        args.spec.as_deref(),
        None,
        args.checklist.as_deref(),
        args.examples.as_deref(),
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
        runner: Some(Runner::new(args.sandbox_image, args.docker_socket)?),
        spec_path: args.spec,
        examples_path: args.examples,
        examples,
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
    let changed = || {
        args.diff
            .as_deref()
            .map(|base| sources::changed(&project.root, base))
            .transpose()
            .map(|set| set.map(|s| s.into_iter().collect::<BTreeSet<_>>()))
    };
    let scope = changed()?;
    let report = challenge(&project, &files, scope.as_ref(), args.limit.into())?;
    ensure!(scope == changed()?, "changed file selection is stale");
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
