//! Shared report types and policy. This crate has no filesystem or process access.
pub mod api;
pub mod app_store;
pub mod audit;
pub mod bisect;
pub mod challenge;
pub mod command_test;
pub mod compare;
pub mod dependency;
pub mod explore;
pub mod gate;
pub mod heap;
pub mod invariant;
pub mod journey;
pub mod plan;
pub mod quality;
pub mod quarantine;
pub mod repair;
pub mod report;
pub mod review;
pub mod rust_check;
pub mod rust_test;
pub mod scaling;
pub mod strengthen;
pub mod table;
pub mod trace;
pub mod triage;
pub mod xcode;

use serde::Serialize;
use sha2::{Digest, Sha256};

mod config;
pub use config::{Config, Stack};

/// Does this name a file or folder inside of a project?
pub fn valid_relative_path(path: &str) -> bool {
    path.len() <= 4096
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Deterministic,
    GraphLlm,
    RuntimeUx,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Security,
    Efficiency,
    Quality,
    Ux,
    Accessibility,
    Privacy,
    Concurrency,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub file: String,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency: Option<crate::dependency::Dependency>,
    pub id: String,
    pub rule_id: String,
    pub layer: Layer,
    pub category: Category,
    pub severity: Severity,
    pub confidence: f32,
    pub location: Location,
    pub title: &'static str,
    pub evidence: String,
    pub impact: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<VerifiedPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub promotable_to_rule: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPatch {
    unified_diff: String,
    verification: Verification,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub sandbox_id: String,
    pub build_passed: bool,
    pub tests_passed: bool,
    pub finding_resolved: bool,
    pub new_findings_introduced: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_checks_passed: Option<bool>,
    pub duration_ms: u64,
}

impl VerifiedPatch {
    pub fn from_proof(unified_diff: String, verification: Verification) -> Option<Self> {
        if unified_diff.trim().is_empty()
            || verification.sandbox_id.trim().is_empty()
            || !verification.build_passed
            || !verification.tests_passed
            || !verification.finding_resolved
            || verification.new_findings_introduced != 0
            || verification.runtime_checks_passed == Some(false)
        {
            return None;
        }
        Some(Self {
            unified_diff,
            verification,
        })
    }
}

/// Standard raw-byte digest for SARIF artifact hashes.
pub fn source_sha256(source: &[u8]) -> String {
    format!("{:x}", Sha256::digest(source))
}

/// Length prefixes distinguish e.g. ["ab", "c"] from ["a", "bc"].
pub fn fingerprint<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_boundaries() {
        assert_ne!(fingerprint(["a", "bc"]), fingerprint(["ab", "c"]));
        assert_eq!(fingerprint(["test"]), fingerprint(["test"]));
    }

    #[test]
    fn rejects_incomplete_verification() {
        let proof = || Verification {
            sandbox_id: "isolated".into(),
            build_passed: true,
            tests_passed: true,
            finding_resolved: true,
            new_findings_introduced: 0,
            runtime_checks_passed: None,
            duration_ms: 50,
        };
        for bad in [
            Verification {
                tests_passed: false,
                ..proof()
            },
            Verification {
                new_findings_introduced: 1,
                ..proof()
            },
            Verification {
                finding_resolved: false,
                ..proof()
            },
            Verification {
                runtime_checks_passed: Some(false),
                ..proof()
            },
            Verification {
                build_passed: false,
                ..proof()
            },
        ] {
            assert!(VerifiedPatch::from_proof("diff".into(), bad).is_none());
        }
        let patch = VerifiedPatch::from_proof("diff".into(), proof()).unwrap();
        let data = serde_json::to_value(patch).unwrap();
        assert_eq!(data["verification"]["newFindingsIntroduced"], 0);
        assert!(data["verification"].get("runtimeChecksPassed").is_none());
    }
}

#[cfg(test)]
mod architecture {
    #[test]
    fn core_only_depends_on_data_and_hashing_libraries() {
        let manifest: toml::Table = include_str!("../Cargo.toml").parse().unwrap();
        for name in manifest["dependencies"].as_table().unwrap().keys() {
            assert!(
                matches!(name.as_str(), "serde" | "sha2" | "toml"),
                "unexpected core dependency: {name}"
            );
        }
    }
}
