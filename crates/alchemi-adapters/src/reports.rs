//! Translate existing tool output without retaining snippets, messages or matched secrets.
pub mod apple;
mod imports;
mod snyk;
mod suggestions;
mod swift;
mod swift_build;
use alchemi_core::{Category, Finding, Layer, Location, Severity, fingerprint};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};
pub use suggestions::Proposal;

fn decode<T: DeserializeOwned>(data: &str) -> Result<T> {
    // Serde's full error can quote attacker-controlled input.
    serde_json::from_str(data)
        .map_err(|e| anyhow::anyhow!("invalid report at line {}, column {}", e.line(), e.column()))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

// Fail closed even when a producer emits a partial or empty result list.
#[derive(Deserialize)]
struct Failures {
    error: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    errors: Vec<serde::de::IgnoredAny>,
}

impl Failures {
    fn check(&self) -> Result<()> {
        ensure!(
            self.error.is_none() && self.errors.is_empty(),
            "report includes an error"
        );
        Ok(())
    }
}

#[derive(Default)]
pub struct Reports {
    // Consume every declared target during inventory, including files with no hits.
    semgrep_targets: BTreeSet<String>,
    swift: swift::Checks,
    by_file: BTreeMap<String, Vec<Finding>>,
    total: usize,
    pub suggestions: Option<Vec<Proposal>>,
}

struct Match {
    dependency: Option<alchemi_core::dependency::Dependency>,
    path: String,
    start: usize,
    end: usize,
    rule: String,
    category: Category,
    severity: Severity,
    title: &'static str,
    evidence: String,
    impact: &'static str,
}

impl Reports {
    // Paths are normalized by the CLI. This module never opens a reported path.
    fn add(&mut self, hit: Match, normalize: &impl Fn(&str) -> Result<String>) -> Result<()> {
        ensure!(
            hit.start > 0 && hit.end >= hit.start && hit.end <= i32::MAX as usize,
            "invalid report location"
        );
        ensure!(
            self.total < 10_000,
            "too many external diagnostics (limit 10000)"
        );
        let file = normalize(&hit.path)?;
        self.total += 1;
        let rows = self.by_file.entry(file.clone()).or_default();
        rows.push(Finding {
            dependency: hit.dependency,
            id: String::new(),
            rule_id: hit.rule,
            layer: Layer::Deterministic,
            category: hit.category,
            severity: hit.severity,
            confidence: 1.0,
            location: Location {
                file,
                start_line: hit.start,
                end_line: hit.end,
                symbol: None,
                route: None,
            },
            title: hit.title,
            evidence: hit.evidence,
            impact: hit.impact,
            patch: None,
            promotable_to_rule: None,
        });
        Ok(())
    }

    pub fn contains(&self, file: &str) -> bool {
        self.by_file.contains_key(file)
    }
    pub fn is_empty(&self) -> bool {
        self.by_file.is_empty() && self.semgrep_targets.is_empty()
    }

    pub fn take(&mut self, file: &str) -> Vec<Finding> {
        self.semgrep_targets.remove(file);
        let mut rows = self.by_file.remove(file).unwrap_or_default();
        rows.sort_by(|a, b| {
            (
                a.location.start_line,
                a.location.end_line,
                &a.rule_id,
                &a.evidence,
            )
                .cmp(&(
                    b.location.start_line,
                    b.location.end_line,
                    &b.rule_id,
                    &b.evidence,
                ))
        });
        let mut counts = BTreeMap::<String, usize>::new();
        for row in &mut rows {
            let key = fingerprint([file, &row.rule_id, &row.evidence]);
            let n = counts.entry(key.clone()).or_default();
            row.id = fingerprint([key.as_str(), &n.to_string()]);
            *n += 1;
        }
        rows
    }

    pub fn gitleaks(
        &mut self,
        data: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Leak {
            #[serde(rename = "RuleID")]
            rule_id: String,
            file: String,
            start_line: usize,
            end_line: usize,
        }
        for item in decode::<Vec<Leak>>(data)? {
            ensure!(valid_id(&item.rule_id), "invalid Gitleaks rule ID");
            self.add(
                Match {
                    dependency: None,
                    path: item.file,
                    start: item.start_line,
                    end: item.end_line,
                    rule: format!("gitleaks.{}", item.rule_id),
                    category: Category::Security,
                    severity: Severity::High,
                    title: "Review a possible exposed credential",
                    evidence: format!(
                        "Gitleaks matched {}. Matched content is omitted.",
                        item.rule_id
                    ),
                    impact: "A real credential in source requires rotation and removal.",
                },
                &normalize,
            )?;
        }
        Ok(())
    }

    pub fn semgrep(
        &mut self,
        data: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Report {
            results: Vec<Hit>,
            errors: Vec<serde::de::IgnoredAny>,
            error: Option<serde::de::IgnoredAny>,
            #[serde(default)]
            skipped_rules: Vec<serde::de::IgnoredAny>,
            // Minimal historical exports omit paths. An explicit null is invalid.
            #[serde(default, deserialize_with = "paths")]
            paths: Option<Paths>,
        }
        #[derive(Deserialize)]
        struct Paths {
            scanned: Vec<String>,
            #[serde(flatten)]
            failures: Failures,
        }
        fn paths<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Paths>, D::Error> {
            Paths::deserialize(d).map(Some)
        }
        #[derive(Deserialize)]
        struct Hit {
            check_id: String,
            path: String,
            start: Position,
            end: Position,
            extra: Details,
        }
        #[derive(Deserialize)]
        struct Position {
            line: usize,
        }
        #[derive(Deserialize)]
        struct Details {
            severity: String,
            #[serde(default)]
            metadata: Metadata,
        }
        #[derive(Deserialize, Default)]
        struct Metadata {
            category: Option<String>,
        }
        // Serde also accepts positional arrays for ordinary structs.
        ensure!(
            data.trim_start().starts_with('{'),
            "expected a Semgrep object"
        );
        let report: Report = decode(data)?;
        ensure!(
            report.errors.is_empty() && report.error.is_none() && report.skipped_rules.is_empty(),
            "Semgrep reported errors or skipped rules, refusing partial results"
        );
        let mut targets = BTreeSet::new();
        if let Some(paths) = report.paths {
            paths.failures.check()?;
            ensure!(!paths.scanned.is_empty(), "Semgrep scanned no targets");
            for path in paths.scanned {
                ensure!(
                    targets.insert(normalize(&path)?),
                    "duplicate Semgrep target"
                );
            }
        }
        let checked = |raw: &str| {
            let path = normalize(raw)?;
            ensure!(
                targets.is_empty() || targets.contains(&path),
                "Semgrep finding outside declared targets"
            );
            Ok(path)
        };
        for item in report.results {
            ensure!(valid_id(&item.check_id), "invalid Semgrep check ID");
            let severity = match item.extra.severity.as_str() {
                "CRITICAL" => Severity::Critical,
                "ERROR" | "HIGH" => Severity::High,
                "WARNING" | "MEDIUM" => Severity::Medium,
                "INFO" | "LOW" => Severity::Low,
                _ => bail!("unsupported Semgrep severity"),
            };
            let category = match item.extra.metadata.category.as_deref() {
                Some("security") => Category::Security,
                Some("performance") => Category::Efficiency,
                _ => Category::Quality,
            };
            self.add(
                Match {
                    dependency: None,
                    path: item.path,
                    start: item.start.line,
                    end: item.end.line,
                    rule: format!("semgrep.{}", item.check_id),
                    category,
                    severity,
                    title: "Review a Semgrep match",
                    evidence: format!("Semgrep reported {}.", item.check_id),
                    impact: "Check the original rule for its impact on this project.",
                },
                &checked,
            )?;
        }
        self.semgrep_targets.extend(targets);
        Ok(())
    }

    pub fn osv(&mut self, data: &str, normalize: impl Fn(&str) -> Result<String>) -> Result<()> {
        #[derive(Deserialize)]
        struct Report {
            #[serde(flatten)]
            failures: Failures,
            results: Vec<SourceResult>,
        }
        #[derive(Deserialize)]
        struct SourceResult {
            #[serde(flatten)]
            failures: Failures,
            source: Source,
            packages: Vec<PackageResult>,
        }
        #[derive(Deserialize)]
        struct Source {
            path: String,
        }
        #[derive(Deserialize)]
        struct PackageResult {
            #[serde(flatten)]
            failures: Failures,
            package: Package,
            #[serde(default)]
            vulnerabilities: Vec<Advisory>,
        }
        #[derive(Deserialize)]
        struct Package {
            name: String,
            version: String,
            ecosystem: Option<String>,
        }
        #[derive(Deserialize)]
        struct Advisory {
            id: String,
        }
        let report = decode::<Report>(data)?;
        report.failures.check()?;
        for source in report.results {
            source.failures.check()?;
            // This path is repeated for every advisory. Bound it before cloning.
            ensure!(
                source.source.path.len() <= 4096,
                "OSV source path is too long"
            );
            let is_lock = source
                .source
                .path
                .rsplit('/')
                .find(|s| !matches!(*s, "" | "."))
                == Some("Package.resolved");
            if is_lock
                || source
                    .packages
                    .iter()
                    .any(|r| r.package.ecosystem.as_deref() == Some("SwiftURL"))
            {
                let file = normalize(&source.source.path)?;
                ensure!(
                    file.rsplit('/').next() == Some("Package.resolved"),
                    "expected Package.resolved for SwiftURL"
                );
                let mut packages = std::collections::BTreeSet::new();
                for result in &source.packages {
                    let p = &result.package;
                    ensure!(
                        p.ecosystem.as_deref() == Some("SwiftURL")
                            && packages.insert((swift::package_key(&p.name), p.version.clone())),
                        "expected unique SwiftURL packages"
                    );
                }
                self.swift_lock(file, packages)?;
            }
            for result in source.packages {
                result.failures.check()?;
                let package = result.package;
                for advisory in result.vulnerabilities {
                    ensure!(valid_id(&advisory.id), "invalid advisory ID");
                    for part in [&package.name, &package.version] {
                        ensure!(
                            !part.is_empty()
                                && part.len() <= 256
                                && part
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"@./_:+~-".contains(&c)),
                            "unsupported package name or version"
                        );
                    }
                    self.add(
                        Match {
                            dependency: None,
                            path: source.source.path.clone(),
                            start: 1,
                            end: 1,
                            rule: format!("osv.{}", advisory.id),
                            category: Category::Security,
                            severity: Severity::Medium,
                            title: "Review a dependency advisory",
                            evidence: format!(
                                "OSV-Scanner reported {} for {} {}. Location is file-level.",
                                advisory.id, package.name, package.version
                            ),
                            impact: "Check whether this advisory affects your use of the package.",
                        },
                        &normalize,
                    )?;
                }
            }
        }
        Ok(())
    }

    pub fn typescript(
        &mut self,
        data: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Diagnostic {
            file: String,
            line: usize,
            column: usize,
            end: usize,
            code: u32,
        }
        for d in decode::<Vec<Diagnostic>>(data)? {
            ensure!(d.code > 0 && d.column > 0, "invalid TypeScript diagnostic");
            let title = match d.code {
                2322 => "Assigned value has an incompatible type",
                2345 => "Argument has an incompatible type",
                2339 => "Property does not exist on this type",
                2304 => "TypeScript cannot resolve a name",
                2307 => "TypeScript cannot resolve a module",
                6133 | 6192 | 6196 => "Declaration is unused",
                _ => "Resolve a TypeScript compiler error",
            };
            self.add(
                Match {
                    dependency: None,
                    path: d.file,
                    start: d.line,
                    end: d.end,
                    rule: format!("typescript.TS{}", d.code),
                    category: Category::Quality,
                    severity: Severity::High,
                    title,
                    evidence: format!("TypeScript reported TS{} at column {}.", d.code, d.column),
                    impact: "The project does not pass its TypeScript compiler checks.",
                },
                &normalize,
            )?;
        }
        Ok(())
    }
}
