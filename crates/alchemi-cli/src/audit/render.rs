use super::{Audit, Format};
use anyhow::Result;
use std::io::{self, Write};

pub(super) fn print(a: &Audit, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Json => serde_json::to_writer_pretty(&mut out, a)?,
        Format::Text => text(&mut out, a)?,
        Format::Html => html(&mut out, include_str!("report.html"), a)?,
    }
    writeln!(out)?;
    Ok(())
}

pub(super) fn html(
    out: &mut impl Write,
    template: &str,
    data: &impl serde::Serialize,
) -> Result<()> {
    let temp = tempfile::Builder::new()
        .prefix("")
        .rand_bytes(32)
        .tempdir()?;
    let nonce = temp.path().file_name().unwrap().to_string_lossy();
    let page = template
        .replace("@NONCE@", &nonce)
        .replace("@MARK@", include_str!("../../../../assets/icon.svg").trim())
        .replace("@REPORT_ACTIONS@", r#"<button id="menu" aria-controls="jump" aria-expanded="false">Menu</button><div id="jump" role="navigation" aria-label="Jump to section"></div><button id="print" aria-label="Print report">@PRINT_ICON@<span>Print report</span></button>"#)
        .replace("@NAVIGATION@", include_str!("navigation.js"))
        .replace("@PRINT_ICON@", r#"<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><path d="M6 9V3h12v6M6 17H3V9h18v8h-3M6 14h12v7H6zM17 11.5h2"/></svg>"#)
        .replace("@STYLE@", include_str!("report.css"))
        .replace("@REVIEW_SCRIPT@", include_str!("challenge/locations.js"));
    // Repository data is inserted last, as inert JSON. Never interpolate in executable script.
    let encoded = serde_json::to_string(data)?.replace('<', "\\u003c");
    out.write_all(page.replace("@DATA@", &encoded).as_bytes())?;
    Ok(())
}

fn count(n: usize, label: &str) -> String {
    format!("{n} {label}{}", if n == 1 { "" } else { "s" })
}

pub(super) fn integrity(
    out: &mut impl Write,
    proof: alchemi_core::audit::SarifIntegrity,
) -> io::Result<()> {
    writeln!(
        out,
        "SARIF SHA-256 matched   {}   {}   {}",
        count(proof.files, "file"),
        count(proof.runs, "run"),
        if proof.scope == "web" {
            "all current web sources included"
        } else {
            "listed files only"
        }
    )
}

fn schema_result(out: &mut impl Write, check: &alchemi_core::api::SchemaCheck) -> io::Result<()> {
    use alchemi_core::api::Position;
    let mode = if check.exact {
        "schema and exact JSON"
    } else {
        "schema only"
    };
    write!(out, "   {mode}   {:?}", check.status)?;
    if let Some(v) = &check.violation {
        write!(out, "   {}", v.rule)?;
        for part in &v.at {
            match part {
                Position::Property(i) => write!(out, " / property {i}")?,
                Position::Item(i) => write!(out, " / item {i}")?,
                Position::Required(i) => write!(out, " / required key {i}")?,
            }
        }
    }
    Ok(())
}

fn text(out: &mut impl Write, a: &Audit) -> io::Result<()> {
    let s = &a.summary;
    writeln!(
        out,
        "Alchemi  /  {:?}  /  {}  /  {}",
        a.project,
        a.verdict.to_uppercase(),
        &a.snapshot_id[..12]
    )?;
    writeln!(
        out,
        "{} passed   {} failed   {} unverified   {}",
        s.passed,
        s.failed,
        s.unverified,
        count(s.blockers, "blocking finding")
    )?;
    writeln!(
        out,
        "{}   {}   {} contract   {:?} runtime",
        count(s.source_files, "code module"),
        count(s.test_files, "test file"),
        a.contract,
        a.runtime
    )?;
    if let Some(assets) = s.browser_assets {
        writeln!(
            out,
            "{} available in the snapshot",
            count(assets, "browser asset")
        )?;
    }
    let tools = if a.external_analyzers.is_empty() {
        "none".into()
    } else {
        a.external_analyzers.join(", ")
    };
    writeln!(out, "External analyzers   {tools}")?;
    if let Some(inputs) = &a.snyk_inputs {
        writeln!(
            out,
            "Snyk Open Source   {} of {} npm lockfiles   scope {}   {}",
            inputs.projects.len(),
            inputs.lockfiles,
            inputs.scope,
            inputs.id
        )?;
        for path in &inputs.unlisted {
            writeln!(out, "  No report for {path:?}")?;
        }
        for p in &inputs.projects {
            writeln!(
                out,
                "  {:?}   {} dependencies reported   {} advisories   {}",
                p.lockfile,
                p.reported_dependencies,
                p.advisories,
                count(p.paths, "matched path")
            )?;
        }
        writeln!(
            out,
            "  Report age and coverage of unreported packages are unverified."
        )?;
    }
    if let Some(inputs) = &a.review_inputs {
        writeln!(
            out,
            "Review inputs   {}   {}   {}   {}",
            &inputs.id[..12],
            count(inputs.sarif_reports, "SARIF report"),
            count(inputs.sarif_findings, "SARIF location"),
            count(inputs.comments, "inline comment")
        )?;
        if let Some(proof) = inputs.sarif_integrity {
            integrity(out, proof)?;
        }
        if let Some(head) = &inputs.revision {
            writeln!(out, "Reviewed revision   {head}")?;
        }
        if let Some(items) = &inputs.suggestions {
            writeln!(out, "Review ID   {}", inputs.id)?;
            writeln!(out, "{} · unverified", count(items.len(), "suggested edit"))?;
            for item in items {
                writeln!(
                    out,
                    "  #{}  {}  {}:{}–{}  {}",
                    item.comment_id, item.source, item.file, item.line, item.end_line, item.diff_id
                )?;
            }
        }
        for group in &inputs.overlaps {
            let item = &a.issues[group[0]];
            let rules = group
                .iter()
                .map(|&i| a.issues[i].rule.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "Same line   {:?}:{}  {rules}", item.file, item.line)?;
        }
        writeln!(
            out,
            "Check the original reports. Overlap alone cannot confirm a defect."
        )?;
    }
    if a.requirements.is_empty() {
        writeln!(
            out,
            "\nNo requirements. Try --examples README.md for documented calls, add cases to alchemi.audit.json or supply --spec."
        )?;
    }
    if let Some(list) = &a.checklist {
        let passed = list
            .entries
            .iter()
            .filter(|e| {
                a.requirements.iter().any(|r| {
                    r.id == e.requirement_id && r.status == alchemi_core::audit::Status::Passed
                })
            })
            .count();
        writeln!(
            out,
            "\nAcceptance checklist   {passed} of {} passed   {}",
            list.entries.len(),
            &list.id[..12]
        )?;
    }
    if let Some(doc) = &a.openapi {
        let covered = doc.entries.iter().filter(|e| e.gap.is_none()).count();
        let requests = doc.entries.iter().map(|e| e.examples).sum();
        let schemas: usize = doc.entries.iter().filter_map(|e| e.schema_checks).sum();
        let label = if schemas == 0 {
            "examples".to_owned()
        } else {
            format!("checks   {}", count(schemas, "schema check"))
        };
        writeln!(
            out,
            "\nOpenAPI   {covered} of {} operations with {label}   {}   {}",
            doc.entries.len(),
            count(requests, "request"),
            &doc.id[..12]
        )?;
    }
    if let Some(docs) = &a.examples {
        let promises: Vec<_> = docs
            .entries
            .iter()
            .filter(|e| e.promise_line.is_some())
            .collect();
        if !promises.is_empty() {
            let gaps = promises
                .iter()
                .filter(|e| e.example_lines.is_empty())
                .count();
            writeln!(
                out,
                "\nPromise coverage   {} of {} with examples   {gaps} missing",
                promises.len() - gaps,
                promises.len()
            )?;
        }
        writeln!(
            out,
            "\nDocumentation   {}   {}",
            count(
                docs.entries
                    .iter()
                    .filter(|e| e.promise_line != Some(e.line))
                    .count(),
                "block"
            ),
            &docs.id[..12]
        )?;
    }
    for r in &a.requirements {
        writeln!(out, "\n{:?}  {}  {}", r.status, r.id, r.title)?;
        let entry = a
            .checklist
            .as_ref()
            .and_then(|list| list.entries.iter().find(|e| e.requirement_id == r.id));
        let block = a
            .examples
            .as_ref()
            .and_then(|docs| docs.entries.iter().find(|e| e.requirement_id == r.id));
        let mut lines = block.map_or(&[][..], |b| b.example_lines.as_slice());
        if let Some(e) = entry {
            use alchemi_core::audit::Link;
            let source = match e.kind {
                Link::Linked => "Matched the contract".into(),
                Link::Added => "Additional requirement".into(),
                Link::Changed => format!(
                    "Wording differs from {}. Evaluated separately.",
                    e.requested_id.as_deref().unwrap_or_default()
                ),
                Link::Ambiguous => "Multiple titles matched. Evaluated separately.".into(),
            };
            lines = &e.example_lines;
            writeln!(
                out,
                "  Checklist line {}   {}   {}",
                e.line,
                source,
                count(lines.len() + e.scenarios.len(), "additional example")
            )?;
        }
        let gap = a
            .openapi
            .as_ref()
            .and_then(|doc| doc.entries.iter().find(|e| e.requirement_id == r.id))
            .and_then(|e| e.gap);
        if let Some(message) = gap {
            writeln!(out, "  {message}")?;
        } else if let Some(e) =
            block.filter(|e| e.promise_line.is_some() && e.example_lines.is_empty())
        {
            if let Some(line) = e.unsupported_line {
                writeln!(
                    out,
                    "  Unsupported example on line {line}. Use one local import and literal calls with expected results."
                )?;
            } else {
                writeln!(
                    out,
                    "  Add an indented example directly below the promise on line {}.",
                    e.line
                )?;
            }
        } else if r.cases.is_empty() && r.journeys.is_empty() && r.api.is_empty() {
            writeln!(
                out,
                "  Add a function example, API scenario or browser journey to verify this requirement."
            )?;
        }
        if let Some(t) = &r.table {
            writeln!(
                out,
                "  Decision table   {}   {}   input sizes {:?}",
                count(t.row_count, "row"),
                count(t.cells.len(), "combination"),
                t.shape
            )?;
        }
        for (i, c) in r.cases.iter().enumerate() {
            write!(
                out,
                "  #{}  {} / {}   {:?}   {}",
                i + 1,
                c.module,
                c.export,
                c.status,
                c.evidence
            )?;
            if let Some(cell) = r.table.as_ref().and_then(|t| t.cell(i + 1)) {
                write!(out, "  [row {}, positions {:?}]", cell.row, cell.positions)?;
            }
            for group in &r.invariants {
                if let Some(order) = group.order(i + 1) {
                    write!(
                        out,
                        "  [{} from case {} · order {:?}]",
                        group.invariant.rule, group.invariant.case, order
                    )?;
                }
            }
            if let Some(index) = i.checked_sub(r.cases.len() - lines.len()) {
                let origin = if block.is_some() {
                    "documentation"
                } else {
                    "checklist"
                };
                write!(out, "  [{origin} line {}]", lines[index])?;
            }
            if let Some(check) = &c.error_check
                && check.observed.is_none()
            {
                write!(out, "  Expected error   {}", check.expected.label())?;
            }
            if let Some(check) = &c.input_check {
                use alchemi_core::audit::Status;
                match check.status {
                    Status::Passed if c.scaling.is_some() => {
                        write!(out, "  Seed inputs preserved")?
                    }
                    Status::Passed => write!(out, "  Inputs preserved")?,
                    Status::Unverified => write!(out, "  Inputs unverified")?,
                    Status::Failed if c.error_check.is_some() => {
                        write!(out, "  Changed arguments {:?}", check.changed_args)?
                    }
                    Status::Failed => {} // Positions are already in the failure message.
                }
            }
            if let Some(ms) = c.median_ms {
                write!(out, "  {ms:.3} ms (n={})", c.samples)?;
            }
            writeln!(out)?;
            if let Some(data) = &c.scaling {
                scaling(out, data)?;
            }
        }
        for (i, api) in r.api.iter().enumerate() {
            writeln!(
                out,
                "  API {}  {} / {}   {:?}   {}",
                i + 1,
                api.module,
                api.export,
                api.status,
                api.evidence
            )?;
            for (j, step) in api.steps.iter().enumerate() {
                write!(
                    out,
                    "    {}  {:6}  {:?}   expected {} {}",
                    j + 1,
                    step.method.label(),
                    step.status,
                    step.expected_status,
                    if step.expects_json { "JSON" } else { "empty" }
                )?;
                if let (Some(code), Some(ms)) = (step.actual_status, step.elapsed_ms) {
                    write!(out, "   received {code} in {ms} ms")?;
                }
                if !step.mismatches.is_empty() {
                    write!(out, "   mismatch in {}", step.mismatches.join(", "))?;
                }
                if let Some(check) = &step.schema_check {
                    schema_result(out, check)?;
                }
                writeln!(out)?;
            }
        }
        for (index, j) in r.journeys.iter().enumerate() {
            writeln!(
                out,
                "  Journey {}  {} / {:?}   {:?}   {}",
                index + 1,
                j.page,
                j.viewport,
                j.status,
                j.evidence
            )?;
            for check in &j.reload_checks {
                write!(
                    out,
                    "    Step {}   Distinct start {:?}   Before reload {:?}   After reload {:?}",
                    check.step, check.distinct_start, check.before_reload, check.after_reload
                )?;
                if let Some(restart) = check.after_restart {
                    write!(out, "   After restart {restart:?}")?;
                }
                writeln!(out)?;
            }
            if let Some(t) = &j.transition {
                for c in &t.checks {
                    writeln!(
                        out,
                        "    Assertion {}   Before {} {:?}   After {:?}   Without step {} {:?}",
                        c.assertion, t.action, c.before, c.after, t.step, c.without_action
                    )?;
                }
                if let Some(ms) = t.control_ms {
                    writeln!(out, "    Separate replay   {ms} ms without step {}", t.step)?;
                }
            }
            if let Some(s) = entry.and_then(|e| {
                e.scenarios.iter().find(|s| {
                    (s.first_journey..s.first_journey + s.viewports.len()).contains(&(index + 1))
                })
            }) {
                writeln!(out, "    Checklist journey at line {}", s.line)?;
                if j.load_ms.is_some() {
                    if let Some(step) = s.steps.get(j.completed_steps) {
                        writeln!(
                            out,
                            "    Failed action at line {} ({})",
                            step.line, step.action
                        )?;
                    }
                    for check in &j.reload_checks {
                        if check.after_restart == Some(alchemi_core::audit::Status::Failed) {
                            writeln!(
                                out,
                                "    Failed restart check at line {}",
                                s.steps[check.step - 1].line
                            )?;
                        }
                        if [
                            check.distinct_start,
                            check.before_reload,
                            check.after_reload,
                        ]
                        .contains(&alchemi_core::audit::Status::Failed)
                        {
                            writeln!(
                                out,
                                "    Failed reload check at line {}",
                                s.steps[check.step - 1].line
                            )?;
                        }
                    }
                    for check in &s.assertions {
                        if j.mismatches.contains(&check.id)
                            || j.transition.as_ref().is_some_and(|t| {
                                t.checks.iter().any(|c| {
                                    c.reference == check.id
                                        && [c.before, c.without_action]
                                            .contains(&alchemi_core::audit::Status::Failed)
                                })
                            })
                        {
                            writeln!(
                                out,
                                "    Failed assertion at line {} ({})",
                                check.line,
                                if let Some(position) = check.id.strip_prefix('@') {
                                    format!("assertion {position}")
                                } else {
                                    format!("#{}", check.id)
                                }
                            )?;
                        }
                    }
                }
            }
            if let Some(perf) = &j.performance {
                let l = perf.limits;
                let s = perf.sample.as_ref();
                for (name, value, limit) in [
                    ("Script (ms)", s.and_then(|m| m.script_ms), l.max_script_ms),
                    ("Layout (ms)", s.and_then(|m| m.layout_ms), l.max_layout_ms),
                    (
                        "Layout passes",
                        s.and_then(|m| m.layout_count),
                        l.max_layout_count,
                    ),
                    (
                        "Blocking resources",
                        s.and_then(|m| m.blocking_resources),
                        l.max_blocking_resources,
                    ),
                    (
                        "Assets (bytes)",
                        s.map(|m| m.asset_bytes),
                        l.max_asset_bytes,
                    ),
                    (
                        "Slowest interaction (ms)",
                        j.worst_interaction_ms,
                        l.max_interaction_ms,
                    ),
                ] {
                    let observed = value.map_or_else(|| "no sample".to_owned(), |v| v.to_string());
                    write!(out, "    {name}  {observed}")?;
                    if let Some(max) = limit {
                        write!(out, "  (limit {max})")?;
                    }
                    writeln!(out)?;
                }
            }
            if let (Some(load), Some(overflow), Some(axe)) =
                (j.load_ms, j.overflow_px, &j.accessibility)
            {
                writeln!(
                    out,
                    "    {load} ms to load   {overflow} px overflow   {}   {}",
                    count(j.completed_steps, "step"),
                    count(axe.len(), "axe violation")
                )?;
                if let Some(ms) = j.lcp_ms {
                    writeln!(out, "    LCP {ms} ms")?;
                }
                if let Some(shift) = j.layout_shift {
                    writeln!(out, "    CLS {shift:.4}")?;
                }
                if let Some(ms) = j.worst_interaction_ms
                    && j.performance.is_none()
                {
                    writeln!(out, "    Slowest recorded interaction {ms} ms")?;
                }
                if let Some(files) = &j.changed_assets
                    && !files.is_empty()
                {
                    writeln!(out, "    Loaded changed assets {files:?}")?;
                }
            }
        }
    }
    for check in &a.checks {
        let label = if a.runtime == alchemi_core::audit::Runtime::Python {
            check
                .suite
                .as_ref()
                .map_or("Python tests", |s| s.framework)
                .to_owned()
        } else if check.name == "node:test" {
            check.name.to_owned()
        } else {
            format!("npm run {}", check.name)
        };
        writeln!(out, "\n{label}   {:?}   {}", check.status, check.evidence)?;
        if let Some(s) = &check.suite {
            writeln!(
                out,
                "  {} collected   {} passed   {} failed   {} skipped",
                s.collected, s.passed, s.failed, s.skipped
            )?;
            if let Some(min) = s.min_tests {
                writeln!(out, "  Minimum {min}   Suite {}", s.id)?;
            }
        }
    }
    if let Some(impact) = &a.impact {
        writeln!(
            out,
            "\nChanged {:?}\nDependents {:?}\nAffected tests {:?}",
            impact.changed, impact.dependents, impact.tests
        )?;
    }
    for i in &a.issues {
        writeln!(
            out,
            "\n{:?}  {:?}:{}  {}  {}\n  {} {}",
            i.priority, i.file, i.line, i.rule, i.title, i.evidence, i.action
        )?;
        if let Some(d) = &i.dependency {
            writeln!(
                out,
                "  {:?} severity   {} via {}",
                d.severity,
                count(d.paths, "matched path"),
                d.via.join(", ")
            )?;
        }
    }
    writeln!(
        out,
        "\nResults apply only to the listed checks and examples."
    )
}

pub(super) fn scaling(
    out: &mut impl Write,
    m: &alchemi_core::scaling::Measurement,
) -> io::Result<()> {
    write!(
        out,
        "    Workload {:?} {:?}  {:?}",
        m.input, m.sizes, m.reason
    )?;
    if let Some(max) = m.max_growth {
        write!(out, "  growth limit {max}x")?;
    }
    if let Some(max) = m.max_p95_ms {
        write!(out, "  p95 limit {max} ms")?;
    }
    writeln!(out)?;
    for (i, run) in m.runs.iter().enumerate() {
        let [lo, hi] = run.growth_interval;
        writeln!(
            out,
            "    Run {}  growth {:.2}x [{lo:.2}, {hi:.2}]",
            i + 1,
            run.growth
        )?;
        for level in &run.levels {
            writeln!(
                out,
                "      {:5}  median {:.3}  p95 {:.3}  MAD {:.3} ms (n={})",
                level.size,
                level.median_ms,
                level.p95_ms,
                level.mad_ms,
                level.samples_ms.len()
            )?;
        }
    }
    Ok(())
}
