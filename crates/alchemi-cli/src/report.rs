use alchemi_core::{Finding, Severity};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'.')
    .remove(b'_')
    .remove(b'-')
    .remove(b'~');

pub fn sarif(findings: &[Finding]) -> Value {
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
        results.push(json!({
            "ruleId":f.rule_id,"level":level,
            "message":{"text":format!("{}. {}",f.title,f.evidence)},
            "partialFingerprints":{"alchemi/v1":f.id},
            "locations":[{"physicalLocation":{
                "artifactLocation":{"uri":utf8_percent_encode(&loc.file,PATH).to_string()},
                "region":{"startLine":loc.start_line,"endLine":loc.end_line}
            }}]
        }));
    }
    json!({
        "$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0",
        "runs":[{"tool":{"driver":{
            "name":"Alchemi","version":env!("CARGO_PKG_VERSION"),
            "informationUri":env!("CARGO_PKG_REPOSITORY"),
            "rules":rules.into_values().collect::<Vec<_>>()
        }},"results":results}]
    })
}
