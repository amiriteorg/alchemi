use super::{Audit, Format};
use anyhow::Result;
use std::io::{self, Write};

pub(super) fn print(a: &Audit, format: Format) -> Result<()> {
    let mut out = io::stdout().lock();
    match format {
        Format::Json => serde_json::to_writer_pretty(&mut out, a)?,
        Format::Text => text(&mut out, a)?,
        Format::Html => {
            // A fresh token keeps the two inline assets independent of repository data.
            let temp = tempfile::Builder::new()
                .prefix("")
                .rand_bytes(32)
                .tempdir()?;
            let nonce = temp.path().file_name().unwrap().to_string_lossy();
            let page = include_str!("report.html").replace("@NONCE@", &nonce);
            let data = serde_json::to_string(a)?.replace('<', "\\u003c");
            out.write_all(page.replace("@DATA@", &data).as_bytes())?;
        }
    }
    writeln!(out)?;
    Ok(())
}

fn text(out: &mut impl Write, a: &Audit) -> io::Result<()> {
    let s = &a.summary;
    let count = |n: usize, label: &str| format!("{n} {label}{}", if n == 1 { "" } else { "s" });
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
        count(s.source_files, "source file"),
        count(s.test_files, "test file"),
        a.contract,
        a.runtime
    )?;
    let tools = if a.external_analyzers.is_empty() {
        "none".into()
    } else {
        a.external_analyzers.join(", ")
    };
    writeln!(out, "External analyzers   {tools}")?;
    if a.requirements.is_empty() {
        writeln!(
            out,
            "\nNo requirements. Add cases to alchemi.audit.json or supply --spec."
        )?;
    }
    for r in &a.requirements {
        writeln!(out, "\n{:?}  {}  {}", r.status, r.id, r.title)?;
        if r.cases.is_empty() {
            writeln!(
                out,
                "  Add an example with module, export, args and expect."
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
            if let Some(ms) = c.median_ms {
                write!(out, "  {ms:.3} ms (n={})", c.samples)?;
            }
            writeln!(out)?;
        }
    }
    for check in &a.checks {
        writeln!(
            out,
            "\nnpm run {}   {:?}   {}",
            check.name, check.status, check.evidence
        )?;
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
    }
    writeln!(
        out,
        "\nResults apply only to the listed checks and examples."
    )
}
