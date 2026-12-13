//! One local MCP operation per process. Never send source or raw errors over the bridge.
use crate::{patch, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::{Config, Finding, fingerprint};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Check {
        paths: Vec<String>,
    },
    Preview {
        file: String,
        snapshot: String,
        finding_id: String,
        unified_diff: String,
    },
}

fn valid_path(path: &str) -> bool {
    path.len() <= 4096
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn snapshot(file: &str, text: &str, config: &Config) -> String {
    fingerprint(
        [file, text]
            .into_iter()
            .chain(config.disabled_rules.iter().map(String::as_str)),
    )
}

fn preview(
    file: &str,
    source: &str,
    before: &[Finding],
    id: &str,
    diff: &str,
    config: &Config,
) -> Result<Value> {
    let target = before
        .iter()
        .find(|f| f.id == id)
        .ok_or("Finding is stale. Run alchemi_check_diff again.")?;
    let candidate = patch::apply(file, source, diff)
        .map_err(|_| "Expected an exact unified diff for this one file with matching context.")?;
    let after = WebSyntax::default()
        .analyze(file, &candidate.text, config)
        .map_err(|_| "The proposed source did not parse.")?;
    let prior: std::collections::HashSet<_> = before.iter().map(|f| &f.id).collect();
    let new = after.iter().filter(|f| !prior.contains(&f.id)).count();
    // An edited but still failing expression can have a different fingerprint.
    let count_rule = |findings: &[Finding]| {
        findings
            .iter()
            .filter(|f| f.rule_id == target.rule_id)
            .count()
    };
    // Removing an earlier duplicate renumbers later IDs even when their lines were untouched.
    let span = target.location.start_line..=target.location.end_line;
    let resolved = candidate
        .removed_lines
        .iter()
        .any(|line| span.contains(line))
        && !after.iter().any(|f| f.id == id)
        && count_rule(&after) < count_rule(before);
    Ok(json!({
        "findingId":id,"file":file,"scope":"single-file-static",
        "applies":true,"syntaxPassed":true,"findingResolved":resolved,
        "newFindingsIntroduced":new,"remainingFindings":after.len(),
        "verified":false,"buildPassed":null,"testsPassed":null,
        "limitations":"In-memory syntax and built-in rules only. No build or tests ran. The working tree was not edited."
    }))
}

fn handle(root: &Path, request: Request) -> Result<Value> {
    let root = root
        .canonicalize()
        .map_err(|_| "Cannot open the configured Git root.")?;
    let paths = match &request {
        Request::Check { paths } => paths.as_slice(),
        Request::Preview { file, .. } => std::slice::from_ref(file),
    };
    if paths.len() > 100 || !paths.iter().all(|p| valid_path(p)) {
        return Err("Supply up to 100 repository-relative file paths.");
    }
    let config = sources::config(&root).map_err(|_| "Cannot load .alchemi.toml.")?;
    let mut adapter = WebSyntax::default();
    let files = sources::files(&root, Some("HEAD"), &adapter, Default::default())
        .map_err(|_| "Cannot select changes. Check the Git root, HEAD commit and ignore files.")?;
    let mut findings = Vec::new();
    let mut snapshots = serde_json::Map::new();
    let mut scanned = 0;
    for (file, _) in files {
        if !paths.is_empty() && !paths.contains(&file) {
            continue;
        }
        if !valid_path(&file) {
            return Err("Unsupported filename in the selected changes.");
        }
        let source = sources::read(&root.join(&file))
            .map_err(|_| "Cannot read a changed source file. Check encoding and size.")?;
        let rows = adapter.analyze(&file, &source, &config).map_err(
            |_| "Changed source did not parse. Run alchemi scan --diff HEAD locally for details.",
        )?;
        scanned += 1;
        if let Request::Preview {
            snapshot: expected,
            finding_id,
            unified_diff,
            ..
        } = &request
        {
            if snapshot(&file, &source, &config) != *expected {
                return Err("Source or policy changed. Run alchemi_check_diff again.");
            }
            return preview(&file, &source, &rows, finding_id, unified_diff, &config);
        }
        if findings.len() + rows.len() > 200 {
            return Err("More than 200 findings. Narrow the request with paths.");
        }
        if !rows.is_empty() {
            snapshots.insert(
                file.clone(),
                Value::String(snapshot(&file, &source, &config)),
            );
        }
        findings.extend(rows);
    }
    if matches!(request, Request::Preview { .. }) {
        return Err("File no longer selected. Run alchemi_check_diff again.");
    }
    Ok(json!({"filesScanned":scanned,"findings":findings,"snapshots":snapshots}))
}

pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    const LIMIT: u64 = 512 * 1024;
    let mut bytes = Vec::new();
    io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    let result = if bytes.len() as u64 > LIMIT {
        Err("Request is too large.")
    } else {
        serde_json::from_slice(&bytes)
            .map_err(|_| "Invalid MCP bridge request.")
            .and_then(|r| handle(root, r))
    };
    let value = result.unwrap_or_else(|message| json!({"error":message}));
    serde_json::to_writer(io::stdout().lock(), &value)?;
    Ok(ExitCode::SUCCESS)
}
