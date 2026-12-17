//! One local MCP operation per process. Never send source or raw errors over the bridge.
use crate::{patch, rules, sandbox::Runner, sources};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_compiler::Scanner;
use alchemi_core::{Config, Finding, Verification, VerifiedPatch, fingerprint};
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

fn snapshot(file: &str, text: &str, config: &Config, policy: Option<&str>) -> String {
    fingerprint(
        [file, text]
            .into_iter()
            .chain(config.disabled_rules.iter().map(String::as_str))
            .chain(config.guard_identity().as_deref())
            .chain(config.jest_identity().as_deref())
            .chain(policy),
    )
}

struct Preview<'a> {
    root: &'a Path,
    adapter: &'a mut Scanner,
    runner: Option<&'a Runner>,
    config: &'a Config,
}

fn preview(
    context: Preview<'_>,
    file: &str,
    source: &str,
    before: &[Finding],
    id: &str,
    diff: &str,
) -> Result<Value> {
    let Preview {
        root,
        adapter,
        runner,
        config,
    } = context;
    let target = before
        .iter()
        .find(|f| f.id == id)
        .ok_or("Finding is stale. Run alchemi_check_diff again.")?;
    let candidate = patch::apply(file, source, diff)
        .map_err(|_| "Expected an exact unified diff for this one file with matching context.")?;
    let after = adapter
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
    let mut response = json!({
        "findingId":id,"file":file,"scope":"single-file-static",
        "applies":true,"syntaxPassed":true,"findingResolved":resolved,
        "newFindingsIntroduced":new,"remainingFindings":after.len(),
        "verified":false,"buildPassed":null,"testsPassed":null,
        "limitations":"In-memory syntax and active local rules only. No build or tests ran. The working tree was not edited."
    });
    let Some(runner) = runner.filter(|_| WebSyntax::default().supports(file)) else {
        return Ok(response);
    };
    if !resolved || new > 0 {
        response["limitations"] =
            json!("The static gate rejected this change. No project scripts ran.");
        return Ok(response);
    }
    let outcome = runner
        .verify(root, file, source, &candidate.text, config)
        .map_err(|error| error.message())?;
    // Re-run the triggering rules over the exact bytes that were sent to each container.
    let mut current = rules::scanner(root).map_err(|_| "Cannot load local rules.")?;
    if current.policy != adapter.policy {
        return Err("Local rules changed. Run alchemi_check_diff again.");
    }
    let rechecked = current
        .analyze(file, &candidate.text, config)
        .map_err(|_| "Final re-scan failed.")?;
    if !rechecked
        .iter()
        .map(|f| &f.id)
        .eq(after.iter().map(|f| &f.id))
    {
        return Err("The final static re-scan changed.");
    }
    let proof = Verification {
        sandbox_id: outcome.sandbox_id.clone(),
        build_passed: outcome.build,
        tests_passed: outcome.tests == Some(true),
        finding_resolved: resolved,
        new_findings_introduced: new,
        runtime_checks_passed: None,
        duration_ms: outcome.duration_ms,
    };
    let verified = outcome.typecheck != Some(false)
        && VerifiedPatch::from_proof(diff.to_owned(), proof).is_some();
    response["scope"] = json!(runner.scope);
    response["buildPassed"] = json!(outcome.build);
    response["typecheckPassed"] = json!(outcome.typecheck);
    response["testsPassed"] = json!(outcome.tests);
    response["sandboxId"] = json!(outcome.sandbox_id);
    response["snapshotId"] = json!(match &adapter.policy {
        Some(id) => fingerprint([outcome.snapshot_id.as_str(), id.as_str()]),
        None => outcome.snapshot_id,
    });
    response["imageId"] = json!(runner.image);
    response["diffId"] = json!(fingerprint([diff]));
    response["durationMs"] = json!(outcome.duration_ms);
    response["verified"] = json!(verified);
    response["limitations"] = json!(
        "Checks cover the selected npm scripts and active local rules on the captured source snapshot. No edit was applied."
    );
    Ok(response)
}

fn handle(root: &Path, request: Request, runner: Option<&Runner>) -> Result<Value> {
    let root = root
        .canonicalize()
        .map_err(|_| "Cannot open the configured Git root.")?;
    let paths = match &request {
        Request::Check { paths } => paths.as_slice(),
        Request::Preview { file, .. } => std::slice::from_ref(file),
    };
    if paths.len() > 100 || !paths.iter().all(|p| sources::valid_relative_path(p)) {
        return Err("Supply up to 100 repository-relative file paths.");
    }
    let config = sources::config(&root).map_err(|_| "Cannot load .alchemi.toml.")?;
    let mut adapter = rules::scanner(&root).map_err(|_| "Cannot load local rules.")?;
    let files = sources::files(&root, Some("HEAD"), &adapter, Default::default())
        .map_err(|_| "Cannot select changes. Check the Git root, HEAD commit and ignore files.")?;
    let mut findings = Vec::new();
    let mut snapshots = serde_json::Map::new();
    let mut scanned = 0;
    for (file, _) in files {
        if !paths.is_empty() && !paths.contains(&file) {
            continue;
        }
        if !sources::valid_relative_path(&file) {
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
            if snapshot(&file, &source, &config, adapter.policy.as_deref()) != *expected {
                return Err("Source or policy changed. Run alchemi_check_diff again.");
            }
            return preview(
                Preview {
                    root: &root,
                    adapter: &mut adapter,
                    runner,
                    config: &config,
                },
                &file,
                &source,
                &rows,
                finding_id,
                unified_diff,
            );
        }
        if findings.len() + rows.len() > 200 {
            return Err("More than 200 findings. Narrow the request with paths.");
        }
        if !rows.is_empty() {
            snapshots.insert(
                file.clone(),
                Value::String(snapshot(&file, &source, &config, adapter.policy.as_deref())),
            );
        }
        findings.extend(rows);
    }
    if matches!(request, Request::Preview { .. }) {
        return Err("File no longer selected. Run alchemi_check_diff again.");
    }
    Ok(json!({"filesScanned":scanned,"findings":findings,"snapshots":snapshots}))
}

pub fn run(root: &Path, runner: Option<&Runner>) -> anyhow::Result<ExitCode> {
    const LIMIT: u64 = 512 * 1024;
    let mut bytes = Vec::new();
    io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    let result = if bytes.len() as u64 > LIMIT {
        Err("Request is too large.")
    } else {
        serde_json::from_slice(&bytes)
            .map_err(|_| "Invalid MCP bridge request.")
            .and_then(|r| handle(root, r, runner))
    };
    let value = result.unwrap_or_else(|message| json!({"error":message}));
    serde_json::to_writer(io::stdout().lock(), &value)?;
    Ok(ExitCode::SUCCESS)
}
