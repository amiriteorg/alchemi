//! Evaluate bounded changes in memory. All runtime work goes through the audit runner.
use super::{
    Files, Project, edits, graph, snapshot, spec, suggestions::Selection, validate_spec_path,
};
use crate::{sandbox::Runner, sources};
use alchemi_adapters::{
    AnalyzerAdapter, WebSyntax,
    repair::{Edit, widths},
};
use alchemi_core::{
    audit::{Audit, Status},
    journey::{Step, Viewport},
    repair::{Attempt, Contribution, Control, Omission, Report, Run, VerifiedRepair},
};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Use an independent audit contract instead of alchemi.audit.json.
    #[arg(long)]
    spec: Option<PathBuf>,
    /// Require every Markdown checklist item and run its additional examples.
    #[arg(long)]
    checklist: Option<PathBuf>,
    #[command(flatten)]
    documents: spec::Documents,
    /// Verify a unified diff from a file or stdin (-). Omit to generate targeted repairs.
    #[arg(long)]
    patch: Option<PathBuf>,
    /// Verify a pinned GitHub suggestion. Repeat to test up to four together.
    #[arg(long, value_name="COMMENT_ID",requires_all=["github_reviews","review_id","snapshot"],conflicts_with="patch")]
    suggestion: Vec<u64>,
    #[command(flatten)]
    reviews: crate::analyzers::Reviews,
    /// Require the snapshot ID from a previous audit with the same image and contract.
    #[arg(long)]
    snapshot: Option<String>,
    /// Local immutable runtime image ID.
    #[arg(long)]
    sandbox_image: String,
    /// Absolute engine socket or macOS VM bundle path.
    #[arg(long, visible_alias = "sandbox-endpoint")]
    docker_socket: PathBuf,
    /// Isolation backend chosen by the operator at startup.
    #[arg(long, value_enum, requires = "sandbox_image")]
    sandbox_backend: Option<crate::sandbox::Backend>,
    /// Only patch mode emits source, and only after two passing candidate runs.
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
    Html,
    Patch,
}

pub(super) fn read_patch(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut input = String::new();
        io::stdin()
            .take(edits::MAX_PATCH as u64 + 1)
            .read_to_string(&mut input)?;
        Ok(input)
    } else {
        sources::read(path).context("cannot read patch")
    }
}

#[derive(Default)]
struct Signals {
    numbers: Vec<f64>,
    form: bool,
    mutated: bool,
    scaling: bool,
    widths: Vec<u32>,
}

fn collect_numbers(body: &serde_json::Value, out: &mut Vec<f64>) {
    use serde_json::Value;
    if out.len() >= 128 {
        return;
    }
    match body {
        Value::Array(values) => values.iter().for_each(|v| collect_numbers(v, out)),
        Value::Object(values) => values.values().for_each(|v| collect_numbers(v, out)),
        Value::Number(n) => out.extend(n.as_f64().filter(|v| !out.contains(v))),
        _ => {}
    }
}

// Restrict changes to the failing behavior's modules and actually requested browser files.
fn targets(report: &Audit, spec: &spec::Contract, baseline: &Audit) -> BTreeMap<String, Signals> {
    let graph = report
        .modules
        .iter()
        .map(|m| (m.file.clone(), m.imports.clone()))
        .collect();
    let mut files = BTreeMap::<String, Signals>::new();
    for ((r, req), prior) in report
        .requirements
        .iter()
        .zip(&spec.requirements)
        .zip(&baseline.requirements)
    {
        for ((c, case), old) in r.cases.iter().zip(&req.cases).zip(&prior.cases) {
            if old.status != Status::Failed {
                continue;
            }
            for file in graph::reach(&graph, vec![c.module.clone()]) {
                let signals = files.entry(file).or_default();
                signals.mutated |= old.mutated();
                if old.scaling.as_ref().is_some_and(|m| m.timing_failure()) {
                    signals.scaling = true;
                } else {
                    signals
                        .numbers
                        .extend(case.args.iter().filter_map(|v| v.as_f64()));
                }
            }
        }
        for ((observed, scenario), old) in r.api.iter().zip(&req.api).zip(&prior.api) {
            let Some(last) = old
                .steps
                .iter()
                .rposition(|step| step.status == Status::Failed)
            else {
                continue;
            };
            // Earlier writes may explain a later failing read. Never use expected
            // values or response data as candidate inputs.
            let mut numbers = vec![];
            for body in scenario.steps[..=last]
                .iter()
                .filter_map(|s| s.json.as_ref())
            {
                collect_numbers(body, &mut numbers);
            }
            for file in graph::reach(&graph, vec![observed.module.clone()]) {
                files
                    .entry(file)
                    .or_default()
                    .numbers
                    .extend_from_slice(&numbers);
            }
        }
        for ((j, journey), old) in r.journeys.iter().zip(&req.journeys).zip(&prior.journeys) {
            if old.status != Status::Failed {
                continue;
            }
            for file in j.loaded_assets.iter().flatten() {
                let signals = files.entry(file.clone()).or_default();
                signals.form |= !j.mismatches.is_empty()
                    && journey
                        .steps
                        .iter()
                        .any(|s| matches!(s, Step::Fill(_) | Step::Click(_)));
                if let Some(px) = j.overflow_px
                    && px > 0
                {
                    let width = match j.viewport {
                        Viewport::Desktop => 1440,
                        Viewport::Mobile => 390,
                    };
                    signals.widths.push(px.saturating_add(width));
                }
            }
        }
    }
    files.retain(|file, _| edits::eligible(file));
    files
}

pub(super) const MAX_ATTEMPTS: usize = 6;
fn suggestions(original: &Files, targets: &BTreeMap<String, Signals>) -> Vec<Files> {
    let mut syntax = WebSyntax::default();
    let mut py = alchemi_adapters::python::PythonSyntax::default();
    let mut proposals = vec![];
    for (file, signals) in targets {
        let Some(source) = original.get(file) else {
            continue;
        };
        let changes = if file.ends_with(".css") {
            widths(source, &signals.widths)
        } else if file.ends_with(".py") {
            let mut candidates = vec![];
            if signals.mutated {
                candidates.extend(py.copying_sorts(source).unwrap_or_default());
            }
            if !signals.numbers.is_empty() {
                candidates.extend(py.candidates(source, &signals.numbers).unwrap_or_default());
            }
            candidates
        } else if syntax.supports(file) {
            let mut candidates = vec![];
            if signals.mutated {
                candidates.extend(syntax.copying_calls(file, source).unwrap_or_default());
            }
            if signals.scaling {
                candidates.extend(syntax.distinct_counts(file, source).unwrap_or_default());
            }
            if signals.form || !signals.numbers.is_empty() {
                candidates.extend(
                    syntax
                        .candidates(file, source, &signals.numbers, signals.form)
                        .unwrap_or_default(),
                );
            }
            candidates
        } else {
            continue;
        };
        for Edit { span, replacement } in changes {
            let mut candidate = source.clone();
            candidate.replace_range(span, &replacement);
            proposals.push(Files::from([(file.clone(), candidate)]));
            if proposals.len() == MAX_ATTEMPTS {
                return proposals;
            }
        }
    }
    let singles = proposals.len();
    for a in 0..singles {
        for b in a + 1..singles {
            let mut pair = proposals[a].clone();
            pair.extend(proposals[b].clone());
            if pair.len() == 2
                && pair.keys().any(|f| f.ends_with(".css"))
                && pair.keys().any(|f| syntax.supports(f))
            {
                proposals.push(pair);
                if proposals.len() == MAX_ATTEMPTS {
                    return proposals;
                }
            }
        }
    }
    proposals
}

fn check_contributions(
    project: &Project,
    original: &Files,
    evaluate: &dyn Fn(&Files) -> Result<Audit>,
    selected: &Selection,
    before: &Audit,
    report: &mut Report,
) -> Result<bool> {
    report.original_mismatches = alchemi_core::challenge::Evidence::collect(before).mismatches;
    let candidate = &report.attempts[0].candidate.snapshot_id;
    let mut snapshots =
        std::collections::BTreeSet::from([candidate.clone(), before.snapshot_id.clone()]);
    for item in &selected.items {
        let changes = selected.compose(original, Some(&item.comment_id))?;
        let mut files = original.clone();
        files.extend(changes);
        ensure!(
            snapshots.insert(project.snapshot_id(&files)?),
            "indistinguishable suggestion controls"
        );
        let run = || -> Result<Control> {
            let audit = evaluate(&files)?;
            Ok(Control::collect(&report.baseline, &audit))
        };
        report.omissions.push(Omission::assess(
            item.comment_id.clone(),
            [run()?, run()?],
            &report.original_mismatches,
        ));
    }
    if report
        .omissions
        .iter()
        .any(|o| o.status == Contribution::Inconclusive)
    {
        report.verdict = "incomplete";
        report.reason =
            "At least one omission did not give reliable evidence. No patch is available.";
    } else if report
        .omissions
        .iter()
        .any(|o| o.status == Contribution::Unnecessary)
    {
        report.reason =
            "The audit still passed twice without at least one edit. Retry with fewer suggestions.";
    } else {
        return Ok(true);
    }
    Ok(false)
}

pub(super) struct Policy<'a> {
    pub finding: Option<&'a str>,
    pub limit: usize,
    pub check_inputs: &'a dyn Fn() -> Result<()>,
}

pub(super) fn verify(
    project: &Project,
    original: &Files,
    submitted: Option<Files>,
    selection: Option<&Selection>,
    policy: Policy<'_>,
) -> Result<(Report, Option<VerifiedRepair>)> {
    let audit = |files: &Files| -> Result<Audit> {
        let result = project.evaluate(files, None, vec![], vec![])?;
        (policy.check_inputs)()?;
        Ok(result)
    };
    let before = audit(original)?;
    let mut report = Report {
        version: 1,
        image: before.image.clone().context("missing image")?,
        submission_id: None,
        suggestion: None,
        suggestions: vec![],
        original_mismatches: vec![],
        omissions: vec![],
        review_id: None,
        baseline: Run::from_audit(&before),
        mode: if submitted.is_some() {
            "submitted"
        } else {
            "automatic"
        },
        attempts: vec![],
        verdict: "rejected",
        verified: false,
        reason: "No candidate satisfied all requirements.",
    };
    if report.baseline.incomplete() {
        report.verdict = "incomplete";
        report.reason = "The baseline is missing evidence. Complete all examples and checks first.";
        return Ok((report, None));
    }
    if !report.baseline.reproduced() {
        report.reason = "No failed requirement was reproduced.";
        return Ok((report, None));
    }
    if let Some(key) = policy.finding
        && report.baseline.outcomes.get(key) != Some(&Status::Failed)
    {
        report.reason = "The selected outcome did not fail.";
        return Ok((report, None));
    }
    let allowed = targets(&before, &project.spec, &before);
    let proposals = match submitted {
        Some(changes) => {
            ensure!(
                changes.keys().all(|file| allowed.contains_key(file)),
                "patch includes files outside the failed behavior"
            );
            vec![changes]
        }
        None => suggestions(original, &allowed),
    };
    if proposals.is_empty() {
        report.reason =
            "No automatic edit matched the observed failures. Supply a targeted diff with --patch.";
    }
    for changes in proposals.into_iter().take(policy.limit) {
        let diff = edits::canonical(original, &changes)?;
        let mut updated = original.clone();
        let paths = changes.keys().cloned().collect();
        updated.extend(changes);
        let after = audit(&updated)?;
        let mut attempt = Attempt::compare(&before, &after, &diff, paths);
        let covered = |audit: &Audit, files: &[String]| {
            let relevant = targets(audit, &project.spec, &before);
            files.iter().all(|p| relevant.contains_key(p))
        };
        if attempt.can_confirm(&report.baseline) {
            if !covered(&after, &attempt.files) {
                attempt.reason = "The candidate lost coverage of a changed file.";
            } else {
                let repeat = audit(&updated)?;
                if !covered(&repeat, &attempt.files) {
                    attempt.confirmation = Some(Run::from_audit(&repeat));
                    attempt.reason = "The confirmation lost coverage of a changed file.";
                } else if let Some(verified) = attempt.confirm(&before, &repeat, diff) {
                    report.attempts.push(attempt);
                    if let Some(set) = selection.filter(|s| s.items.len() > 1)
                        && !check_contributions(
                            project,
                            original,
                            &audit,
                            set,
                            &before,
                            &mut report,
                        )?
                    {
                        return Ok((report, None));
                    }
                    report.verified = true;
                    report.verdict = "verified";
                    report.reason = if report.omissions.is_empty() {
                        "The failed behavior is fixed and both complete candidate runs passed."
                    } else {
                        "The combined edit passed twice. Removing each suggestion brought back an original failure twice."
                    };
                    return Ok((report, Some(verified)));
                }
            }
        }
        let incomplete = attempt.candidate.incomplete()
            || attempt.confirmation.as_ref().is_some_and(Run::incomplete);
        report.attempts.push(attempt);
        if incomplete {
            report.verdict = "incomplete";
            report.reason = "A candidate run is missing evidence.";
            break;
        }
    }
    Ok((report, None))
}

fn print(report: &Report, proof: Option<VerifiedRepair>, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Html => return super::render::html(&mut out, include_str!("repair.html"), report),
        Format::Patch => {
            if let Some(proof) = proof {
                out.write_all(proof.as_patch().as_bytes())?;
            } else {
                eprintln!("alchemi: {}", report.reason);
            }
        }
        Format::Json => {
            serde_json::to_writer_pretty(&mut out, &report)?;
            writeln!(out)?;
        }
        Format::Text => {
            writeln!(
                out,
                "Alchemi repair  /  {}  /  {}",
                report.verdict.to_uppercase(),
                report.mode
            )?;
            writeln!(
                out,
                "{}\nOriginal snapshot  {}",
                report.reason, report.baseline.snapshot_id
            )?;
            if let Some(id) = &report.review_id {
                writeln!(out, "Review ID   {id}")?;
                for item in report.suggestion.iter().chain(&report.suggestions) {
                    writeln!(
                        out,
                        "Suggestion   {} #{}   {}:{}–{}",
                        item.source, item.comment_id, item.file, item.line, item.end_line
                    )?;
                }
                for o in &report.omissions {
                    writeln!(out, "  Without #{}   {:?}", o.comment_id, o.status)?;
                    for (i, run) in o.runs.iter().enumerate() {
                        writeln!(
                            out,
                            "    Run {}   {}   Mismatches [{}]",
                            i + 1,
                            run.snapshot_id,
                            run.mismatches.join(", ")
                        )?;
                    }
                }
                writeln!(out, "Imported findings still need separate review.")?;
            }
            for (key, m) in &report.baseline.scaling {
                writeln!(out, "  Original  {key}")?;
                super::render::scaling(&mut out, m)?;
            }
            for (i, t) in report.attempts.iter().enumerate() {
                writeln!(
                    out,
                    "\nAttempt {}   {}\n  {}",
                    i + 1,
                    t.files.join(", "),
                    t.reason
                )?;
                if !t.resolved.is_empty() {
                    writeln!(out, "  Resolved   {}", t.resolved.join(", "))?;
                }
                if !t.regressions.is_empty() {
                    writeln!(out, "  Regressed  {}", t.regressions.join(", "))?;
                }
                for (stage, run) in [
                    ("Candidate", Some(&t.candidate)),
                    ("Confirmation", t.confirmation.as_ref()),
                ] {
                    if let Some(run) = run {
                        for (key, m) in &run.scaling {
                            writeln!(out, "  {stage}  {key}")?;
                            super::render::scaling(&mut out, m)?;
                        }
                    }
                }
                for added in &t.new_issues {
                    writeln!(
                        out,
                        "  New finding   {}  {:?}:{}",
                        added.rule, added.file, added.line
                    )?;
                }
                writeln!(
                    out,
                    "  Candidate snapshot  {}\n  Diff ID             {}",
                    t.candidate.snapshot_id, t.diff_id
                )?;
            }
            writeln!(
                out,
                "\nCheckout unchanged. Verification covers the declared examples, project checks and local rules."
            )?;
        }
    }
    Ok(())
}

pub fn run(args: Args) -> Result<ExitCode> {
    let root = args
        .path
        .canonicalize()
        .context("cannot open repair root")?;
    ensure!(root.is_dir(), "repair path must be a directory");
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
        contract != "draft",
        "repair needs a reviewed JSON audit contract, Markdown checklist or examples"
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
    let original = snapshot(
        &project.root,
        &sources::inventory(&project.root)?,
        project.has_journeys(),
    )?;
    if let Some(expected) = args.snapshot {
        ensure!(
            expected == project.snapshot_id(&original)?,
            "stale audit snapshot, run audit again"
        );
    }
    ensure!(
        !args.suggestion.is_empty() || !args.reviews.selected(),
        "review inputs require --suggestion with a pinned review and snapshot"
    );
    let mut review = None;
    let mut selection = None;
    let input = if !args.suggestion.is_empty() {
        let mut reports = alchemi_adapters::reports::Reports::default();
        reports.suggestions = Some(Vec::new());
        review = args.reviews.load(&project.root, &mut reports)?;
        let selected = Selection::new(
            &original,
            reports.suggestions.unwrap_or_default(),
            &args.suggestion,
        )?;
        let diff = edits::canonical(&original, &selected.compose(&original, None)?)?;
        project.check_fresh(&original)?;
        selection = Some(selected);
        Some(diff)
    } else {
        args.patch.as_deref().map(read_patch).transpose()?
    };
    let submitted = input
        .as_deref()
        .map(|text| edits::parse(text, &original))
        .transpose()?;
    let (mut report, proof) = verify(
        &project,
        &original,
        submitted,
        selection.as_ref(),
        Policy {
            finding: None,
            limit: MAX_ATTEMPTS,
            check_inputs: &|| project.check_fresh(&original),
        },
    )?;
    report.submission_id = input
        .as_deref()
        .map(|text| alchemi_core::fingerprint([text]));
    if let Some(mut set) = selection {
        args.reviews.check_imports(&project.root, &review)?;
        project.check_fresh(&original)?;
        let paths = set
            .items
            .iter()
            .map(|s| &s.file)
            .collect::<std::collections::BTreeSet<_>>();
        ensure!(
            report.attempts.iter().all(|trial| Some(&trial.diff_id)
                == report.submission_id.as_ref()
                && trial.files.iter().eq(paths.iter().copied())),
            "suggestions do not match the evaluated edit"
        );
        report.review_id = Some(review.context("missing review input")?.id);
        if set.items.len() == 1 {
            ensure!(
                report.submission_id.as_ref() == Some(&set.items[0].diff_id),
                "suggestion does not match the evaluated edit"
            );
            report.mode = "suggestion";
            report.suggestion = set.items.pop();
        } else {
            report.mode = "suggestions";
            report.suggestions = set.items;
        }
    }
    let code = match report.verdict {
        "verified" => 0,
        "rejected" => 1,
        _ => 2,
    };
    print(&report, proof, args.format)?;
    Ok(ExitCode::from(code))
}
