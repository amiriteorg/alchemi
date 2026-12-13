use crate::{ReportVersion, sources};
use alchemi_adapters::{AnalyzerAdapter, reports::Reports};
use alchemi_core::{Finding, Severity, source_sha256};
use anyhow::{Result, ensure};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) const PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'.')
    .remove(b'_')
    .remove(b'-')
    .remove(b'~');

pub fn sarif(findings: &[Finding], version: ReportVersion) -> Value {
    let mut rules = BTreeMap::new();
    let mut results = Vec::new();
    for f in findings {
        rules.entry(&f.rule_id).or_insert_with(|| {
            json!({
                "id":f.rule_id, "shortDescription":{"text":f.title}, "help":{"text":f.impact}
            })
        });
        let level = match f.severity {
            Severity::Critical | Severity::High => "error",
            Severity::Medium => "warning",
            Severity::Low => "note",
        };
        let loc = &f.location;
        let mut result = json!({
            "ruleId":f.rule_id,"level":level,
            "message":{"text":format!("{}. {}",f.title,f.evidence)},
            "partialFingerprints":{"alchemi/v1":f.id},
            "locations":[{"physicalLocation":{
                "artifactLocation":{"uri":utf8_percent_encode(&loc.file,PATH).to_string()},
                "region":{"startLine":loc.start_line,"endLine":loc.end_line}
            }}]
        });
        if matches!(version, ReportVersion::V2) {
            result["properties"] = json!({
                "platform": f.v2().platform, "category": f.category, "layer": f.layer
            });
        }
        results.push(result);
    }
    let mut output = json!({
        "$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0",
        "runs":[{"tool":{"driver":{
            "name":"Alchemi","version":env!("CARGO_PKG_VERSION"),
            "informationUri":env!("CARGO_PKG_REPOSITORY"),
            "rules":rules.into_values().collect::<Vec<_>>()
        }},"results":results}]
    });
    if matches!(version, ReportVersion::V2) {
        output["runs"][0]["properties"] = json!({"alchemiReportVersion": 2});
    }
    output
}

/// Hash the actual text passed to the syntax adapter, including clean files.
#[derive(Default)]
pub struct Artifacts {
    entries: Vec<(String, String)>,
    bytes: usize,
}

impl Artifacts {
    pub fn add(&mut self, file: &str, body: &str) -> Result<()> {
        self.bytes += body.len();
        ensure!(
            self.entries.len() < 4096 && self.bytes <= 64 * 1024 * 1024,
            "scan exceeds the 4096 file or 64 MiB hashed SARIF limit"
        );
        ensure!(
            sources::valid_relative_path(file),
            "invalid SARIF artifact path"
        );
        self.entries
            .push((file.to_owned(), source_sha256(body.as_bytes())));
        Ok(())
    }

    pub fn attach(
        self,
        output: &mut Value,
        root: &Path,
        diff: Option<&str>,
        adapter: &impl AnalyzerAdapter,
    ) -> Result<()> {
        ensure!(
            !self.entries.is_empty(),
            "hashed SARIF requires at least one selected source file"
        );
        let files = sources::files(root, diff, adapter, Reports::default())?;
        ensure!(
            files.len() == self.entries.len(),
            "selected sources changed during scan"
        );
        let mut artifacts = vec![];
        for ((file, hash), (current, _)) in self.entries.into_iter().zip(files) {
            ensure!(
                file == current && source_sha256(&sources::read_bytes(&root.join(&file))?) == hash,
                "source changed during scan"
            );
            artifacts.push(json!({"location":{"uri":utf8_percent_encode(&file,PATH).to_string()},"hashes":{"sha-256":hash}}));
        }
        output["runs"][0]["artifacts"] = Value::Array(artifacts);
        Ok(())
    }
}
