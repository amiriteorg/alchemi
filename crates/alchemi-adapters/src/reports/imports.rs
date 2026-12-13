//! File-backed SARIF 2.1.0 results and current GitHub review comments.
//! Do not deserialize free-form messages, suggestions, source snippets or patches.
use super::{Category, Match, Reports, Severity, decode};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Sarif {
    version: String,
    runs: Vec<Run>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    tool: Tool,
    results: Vec<Hit>,
    #[serde(default)]
    invocations: Vec<Invocation>,
    external_property_file_references: Option<serde::de::IgnoredAny>,
    original_uri_base_ids: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Invocation {
    execution_successful: bool,
    #[serde(default)]
    tool_execution_notifications: Vec<Level>,
    #[serde(default)]
    tool_configuration_notifications: Vec<Level>,
}

#[derive(Deserialize)]
struct Tool {
    driver: Driver,
}

#[derive(Deserialize)]
struct Driver {
    name: String,
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rule {
    id: String,
    default_configuration: Option<Level>,
    #[serde(default)]
    properties: Properties,
}
#[derive(Deserialize)]
struct Level {
    level: Option<String>,
}

#[derive(Default, Deserialize)]
struct Properties {
    #[serde(rename = "security-severity")]
    score: Option<Score>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Score {
    Text(String),
    Number(f64),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    rule_id: Option<String>,
    rule_index: Option<i64>,
    level: Option<String>,
    kind: Option<String>,
    baseline_state: Option<String>,
    #[serde(default)]
    suppressions: Vec<serde::de::IgnoredAny>,
    locations: Vec<Site>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Site {
    physical_location: Physical,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Physical {
    artifact_location: Artifact,
    region: Region,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artifact {
    uri: String,
    uri_base_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Region {
    start_line: usize,
    end_line: Option<usize>,
}

fn priority(level: &str, score: Option<&Score>) -> Result<(Severity, String)> {
    let ordinary = match level {
        "error" => Severity::High,
        "warning" => Severity::Medium,
        "note" | "none" => Severity::Low,
        _ => bail!("unsupported SARIF level"),
    };
    let Some(score) = score else {
        return Ok((ordinary, level.into()));
    };
    let score = match score {
        Score::Text(s) => s.parse::<f64>().context("invalid SARIF security score")?,
        Score::Number(n) => *n,
    };
    ensure!(
        (0.0..=10.0).contains(&score),
        "invalid SARIF security score"
    );
    let severity = if score >= 9.0 {
        Severity::Critical
    } else if score >= 7.0 || level == "error" {
        Severity::High
    } else if score >= 4.0 {
        Severity::Medium
    } else {
        ordinary
    };
    Ok((severity, format!("{level}, security score {score}/10")))
}

impl Reports {
    pub fn imported_targets(&self) -> impl Iterator<Item = (&str, usize, bool)> {
        self.by_file.iter().filter_map(|(file, rows)| {
            let end = rows
                .iter()
                .filter(|row| {
                    row.rule_id.starts_with("sarif.") || row.rule_id.starts_with("github.")
                })
                .map(|row| row.location.end_line)
                .max()?;
            Some((
                file.as_str(),
                end,
                rows.iter().any(|row| row.rule_id.starts_with("github.")),
            ))
        })
    }

    pub fn sarif(
        &mut self,
        data: &str,
        normalize_uri: impl Fn(&str) -> Result<String>,
    ) -> Result<usize> {
        let log: Sarif = decode(data)?;
        ensure!(
            log.version == "2.1.0" && !log.runs.is_empty(),
            "expected SARIF 2.1.0 with runs"
        );
        let before = self.total;
        for run in log.runs {
            ensure!(
                run.external_property_file_references.is_none()
                    && run.original_uri_base_ids.is_none(),
                "SARIF external properties and custom URI bases are unsupported"
            );
            for inv in run.invocations {
                ensure!(
                    inv.execution_successful
                        && inv
                            .tool_execution_notifications
                            .iter()
                            .chain(&inv.tool_configuration_notifications)
                            .all(|n| n.level.as_deref() != Some("error")),
                    "SARIF invocation reported errors"
                );
            }
            let driver = run.tool.driver;
            let name = &driver.name;
            ensure!(
                !name.trim().is_empty()
                    && name.len() <= 80
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b)),
                "invalid SARIF driver name"
            );
            let key = name.replace('.', "%2E").replace(' ', "%20");
            let mut rules = BTreeMap::new();
            for rule in &driver.rules {
                ensure!(
                    rules.insert(&rule.id, rule).is_none(),
                    "duplicate SARIF rule"
                );
            }
            for result in run.results {
                ensure!(
                    result.suppressions.is_empty()
                        && result.baseline_state.as_deref() != Some("absent")
                        && matches!(result.kind.as_deref(), None | Some("fail" | "review")),
                    "expected active SARIF findings"
                );
                // SARIF uses -1 when no rule table index is supplied.
                let rule = if let Some(index) = result.rule_index.filter(|&i| i != -1) {
                    let i = usize::try_from(index).context("invalid SARIF rule index")?;
                    let rule = driver.rules.get(i).context("invalid SARIF rule index")?;
                    ensure!(
                        result.rule_id.as_ref().is_none_or(|id| id == &rule.id),
                        "inconsistent SARIF rule"
                    );
                    Some(rule)
                } else {
                    result
                        .rule_id
                        .as_ref()
                        .and_then(|id| rules.get(id).copied())
                };
                let id = result
                    .rule_id
                    .as_ref()
                    .or_else(|| rule.map(|r| &r.id))
                    .context("missing SARIF rule ID")?;
                ensure!(
                    (1..=256).contains(&id.len())
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@%".contains(&b)),
                    "invalid SARIF rule ID"
                );
                let level = result
                    .level
                    .as_deref()
                    .or_else(|| rule?.default_configuration.as_ref()?.level.as_deref())
                    .unwrap_or("warning");
                let score = rule.and_then(|r| r.properties.score.as_ref());
                ensure!(
                    !result.locations.is_empty(),
                    "SARIF finding requires a file and line"
                );
                for location in result.locations {
                    let loc = location.physical_location;
                    ensure!(
                        matches!(
                            loc.artifact_location.uri_base_id.as_deref(),
                            None | Some("%SRCROOT%")
                        ),
                        "unsupported SARIF URI base"
                    );
                    let (severity, detail) = priority(level, score)?;
                    self.add(
                        Match {
                            path: loc.artifact_location.uri,
                            start: loc.region.start_line,
                            end: loc.region.end_line.unwrap_or(loc.region.start_line),
                            rule: format!("sarif.{key}.{id}"),
                            category: if score.is_some() { Category::Security } else { Category::Quality },
                            severity,
                            title: "Review an imported SARIF finding",
                            evidence: format!("{name} reported {id} ({detail})."),
                            impact: "Reproduce the finding on this revision. SARIF freshness is unverified.",
                        },
                        &normalize_uri,
                    )?;
                }
            }
        }
        Ok(self.total - before)
    }

    pub fn github(
        &mut self,
        data: &str,
        head: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<usize> {
        #[derive(Deserialize)]
        struct Comment {
            id: u64,
            user: Author,
            commit_id: String,
            path: String,
            line: usize,
            side: String,
            start_line: Option<usize>,
            start_side: Option<String>,
            in_reply_to_id: Option<u64>,
            subject_type: Option<String>,
        }
        #[derive(Deserialize)]
        struct Author {
            login: String,
        }
        let mut ids = BTreeSet::new();
        for c in decode::<Vec<Comment>>(data)? {
            ensure!(
                c.id > 0 && ids.insert(c.id),
                "invalid or duplicate review comment ID"
            );
            ensure!(c.commit_id == head, "review comment does not match HEAD");
            ensure!(
                c.side == "RIGHT"
                    && c.start_side.as_deref().is_none_or(|s| s == "RIGHT")
                    && c.subject_type.as_deref().is_none_or(|s| s == "line")
                    && c.in_reply_to_id.is_none(),
                "expected top-level right-side line comments"
            );
            let (source, name) = match c.user.login.to_ascii_lowercase().as_str() {
                "coderabbitai[bot]" => ("coderabbit", "CodeRabbit"),
                "greptile-apps[bot]" | "greptile[bot]" => ("greptile", "Greptile"),
                _ => ("other", "GitHub"),
            };
            let start = c.start_line.unwrap_or(c.line);
            let id = c.id;
            let end = c.line;
            self.add(
                Match {
                    path: c.path,
                    start,
                    end,
                    rule: format!("github.{source}"),
                    category: Category::Quality,
                    severity: Severity::Medium,
                    title: "Check an inline pull request comment",
                    evidence: if start==end {
                        format!("{name} comment #{id} on line {start}.")
                    } else {
                        format!("{name} comment #{id} on lines {start}–{end}.")
                    },
                    impact: "Read the original thread and reproduce the claim before changing behavior.",
                },
                &normalize,
            )?;
        }
        Ok(ids.len())
    }
}
