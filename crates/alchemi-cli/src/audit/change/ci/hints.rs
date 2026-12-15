//! Optional, unverified test leads. No influence on budgets or execution.
use super::{Report, growth::Decision};
use crate::{
    audit::{Files, change::trace::embedded_many},
    report::PATH,
};
use alchemi_adapters::python::inspections;
use alchemi_core::trace::EmbeddedPython;
use alchemi_graph::{build::Build, trace::candidate};
use anyhow::{Context, Result, ensure};
use percent_encoding::utf8_percent_encode;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    io::Cursor,
};

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
struct Inspection<'a> {
    test: &'a str,
    path_line: usize,
    parse_line: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Leads<'a> {
    file: &'a str,
    embedded: EmbeddedPython<'a>,
    inspection_count: usize,
    inspections: Vec<Inspection<'a>>,
}

pub(super) fn collect<'a>(input: &'a Files, paths: &'a [String]) -> Result<Vec<Leads<'a>>> {
    ensure!(paths.len() <= 10_000, "too many test targets");
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let build = Build::for_contract(input, None);
    let mut embedded = embedded_many(
        input,
        &build,
        paths.iter().map(String::as_str).collect(),
        None,
    )?;
    let known = input.keys().cloned().collect();
    let mut found = BTreeMap::<String, BTreeSet<Inspection>>::new();
    let mut count = 0;
    for (test, text) in input {
        if !test.ends_with(".py") || !candidate(test) {
            continue;
        }
        for hint in inspections::extract(text)? {
            count += 1;
            ensure!(count <= 500_000, "too many inspection sites");
            if let Some(path) = build.resolve(test, &format!("file:{}", hint.relative), &known)
                && path != *test
                && embedded.contains_key(path.as_str())
            {
                found.entry(path).or_default().insert(Inspection {
                    test,
                    path_line: hint.path_line,
                    parse_line: hint.parse_line,
                });
            }
        }
    }
    paths
        .iter()
        .map(|file| {
            let sites = found.remove(file).unwrap_or_default();
            Ok(Leads {
                file,
                embedded: embedded
                    .remove(file.as_str())
                    .context("missing growth target")?,
                inspection_count: sites.len(),
                inspections: sites.into_iter().take(50).collect(),
            })
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Evidence<'a> {
    version: u8,
    behavior: &'static str,
    head_commit: &'a Option<String>,
    growth_sha256: String,
    modules: Option<Vec<Leads<'a>>>,
}

pub(super) fn artifact(
    input: &Files,
    report: &Report,
    decision: &Decision,
    summary: &mut String,
) -> Vec<u8> {
    let mut record = Evidence {
        version: 1,
        behavior: "unverified",
        head_commit: &report.head_commit,
        growth_sha256: alchemi_core::strengthen::digest(
            std::str::from_utf8(&decision.bytes).expect("serialized growth JSON"),
        ),
        modules: decision
            .focuses
            .as_deref()
            .and_then(|paths| collect(input, paths).ok()),
    };
    let mut buffer = Cursor::new(vec![0u8; 2 * 1024 * 1024].into_boxed_slice());
    summary.push_str("\n### Indirect Python test references\n");
    if record.modules.is_none() || serde_json::to_writer(&mut buffer, &record).is_err() {
        // Withhold the entire sample on incomplete input or excess output.
        record.modules = None;
        summary
            .push_str("\nTest reference search unavailable. Review growth.json independently.\n");
        return serde_json::to_vec(&record).expect("bounded unavailable marker");
    }
    let modules = record.modules.as_ref().unwrap();
    let matched = modules
        .iter()
        .filter(|m| m.inspection_count > 0 || m.embedded.total > 0);
    writeln!(summary,"\n{} of {} growing Python paths have leads. These are static references only. See growth-tests.json for locations.",matched.clone().count(),modules.len()).unwrap();
    for row in matched.take(5) {
        let file = utf8_percent_encode(row.file, PATH);
        if let Some(site) = row.inspections.first() {
            writeln!(
                summary,
                "\n- `{file}` · source inspection at `{}:{}`. Check behavior separately.",
                utf8_percent_encode(site.test, PATH),
                site.parse_line
            )
            .unwrap();
        }
        if let Some(site) = row.embedded.sites.first() {
            writeln!(
                summary,
                "\n- `{file}` · embedded import at `{}:{}`. Check the subprocess call on line {}.",
                utf8_percent_encode(site.test, PATH),
                site.import_line,
                site.call_line
            )
            .unwrap();
        }
    }
    buffer.get_ref()[..buffer.position() as usize].to_vec()
}
