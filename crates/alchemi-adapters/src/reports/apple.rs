//! Map bounded Apple worker signals to host-owned findings. Never trust worker prose.
pub mod bundle;
use super::{Match, Reports, decode};
use alchemi_core::{Category, Severity};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub fn supported(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap();
    name == "Info.plist"
        || [".swift", ".entitlements", ".xcprivacy"]
            .iter()
            .any(|ext| name.len() > ext.len() && name.ends_with(ext))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    file: String,
    findings: Vec<Signal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signal {
    kind: String,
    line: usize,
}

struct Rule {
    suffix: &'static str,
    category: Category,
    severity: Severity,
    title: &'static str,
    evidence: &'static str,
    impact: &'static str,
}

fn rule(name: &str) -> Result<Rule> {
    use Category::{Privacy, Quality, Security};
    use Severity::{High, Medium};
    Ok(match name {
        "empty-catch" => Rule {
            suffix: ".swift",
            category: Quality,
            severity: Medium,
            title: "Empty Swift catch block",
            evidence: "The catch body has no executable statements.",
            impact: "Handle the error, propagate it or make intentional recovery explicit.",
        },
        "legacy-tls" => Rule {
            suffix: ".swift",
            category: Security,
            severity: High,
            title: "Legacy minimum TLS version",
            evidence: "A local URLSessionConfiguration assigns TLS 1.0 or 1.1 as its minimum.",
            impact: "Use the platform default or a supported minimum and retest connectivity.",
        },
        "sensitive-default" => Rule {
            suffix: ".swift",
            category: Privacy,
            severity: Medium,
            title: "Review sensitive storage in UserDefaults",
            evidence: "A standard defaults write uses a credential-like literal key.",
            impact: "If the value is sensitive, move it to Keychain storage.",
        },
        "arbitrary-loads" => Rule {
            suffix: "Info.plist",
            category: Security,
            severity: High,
            title: "Broad App Transport Security exception",
            evidence: "NSAllowsArbitraryLoads is true without a narrower override key.",
            impact: "Check the built configuration and scope any necessary exceptions to specific domains.",
        },
        "camera-description" => Rule {
            suffix: "Info.plist",
            category: Privacy,
            severity: Medium,
            title: "Check the camera usage description",
            evidence: "The description is blank or a sibling Swift file requests video access without a description in this app plist.",
            impact: "Verify the target membership and supply a clear NSCameraUsageDescription in the built app.",
        },
        "library-validation" => Rule {
            suffix: ".entitlements",
            category: Security,
            severity: Medium,
            title: "Library validation exception requested",
            evidence: "The entitlement to disable library validation is true.",
            impact: "Confirm the signed target requires this exception before granting it.",
        },
        "collection-details" => Rule {
            suffix: ".xcprivacy",
            category: Privacy,
            severity: Medium,
            title: "Incomplete collected data declaration",
            evidence: "A collected data entry lacks a type, purpose, linkage flag or tracking flag.",
            impact: "Complete each data declaration using the purposes that apply to this target.",
        },
        "tracking-domains" => Rule {
            suffix: ".xcprivacy",
            category: Privacy,
            severity: High,
            title: "Missing tracking domains",
            evidence: "NSPrivacyTracking is true without a nonempty tracking domain.",
            impact: "Check the tracking declaration and list the domains the target contacts for tracking.",
        },
        "missing-reasons" => Rule {
            suffix: ".xcprivacy",
            category: Privacy,
            severity: High,
            title: "Missing required API reasons",
            evidence: "A declared accessed API category has no nonempty reason.",
            impact: "Supply an approved reason matching the actual API use.",
        },
        "defaults-declaration" => Rule {
            suffix: ".xcprivacy",
            category: Privacy,
            severity: Medium,
            title: "Review the UserDefaults declaration",
            evidence: "A sibling Swift file writes to standard defaults and the manifest omits the corresponding API category.",
            impact: "Confirm the target and declare the applicable UserDefaults access reason.",
        },
        _ => anyhow::bail!("unknown Apple signal"),
    })
}

impl Reports {
    pub fn apple(&mut self, data: &str, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
        let mut remaining: BTreeSet<_> = files.keys().filter(|f| supported(f)).collect();
        ensure!(!remaining.is_empty(), "empty Apple selection");
        for file in decode::<Vec<File>>(data)? {
            ensure!(
                remaining.remove(&file.file),
                "unexpected or repeated Apple file"
            );
            let lines = if file.file.ends_with(".swift") {
                std::str::from_utf8(&files[&file.file])
                    .context("invalid Swift source")?
                    .lines()
                    .count()
            } else {
                1
            };
            for signal in file.findings {
                let rule = rule(&signal.kind)?;
                ensure!(
                    file.file.ends_with(rule.suffix) && (1..=lines).contains(&signal.line),
                    "invalid Apple signal location"
                );
                self.add(
                    Match {
                        dependency: None,
                        path: file.file.clone(),
                        start: signal.line,
                        end: signal.line,
                        rule: format!("alchemi.apple.{}", signal.kind),
                        category: rule.category,
                        severity: rule.severity,
                        title: rule.title,
                        evidence: rule.evidence.to_owned(),
                        impact: rule.impact,
                    },
                    &|file| Ok(file.to_owned()),
                )?;
            }
        }
        ensure!(remaining.is_empty(), "incomplete Apple file coverage");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn require_exact_coverage_and_scoped_signals_including_clean_files() {
        let files = BTreeMap::from([
            ("A.swift".to_owned(), b"let a = 1".to_vec()),
            ("Info.plist".into(), vec![]),
        ]);
        let source = json!({"file":"A.swift","findings":[]});
        let plist = json!({"file":"Info.plist","findings":[]});
        let check = |data: serde_json::Value| Reports::default().apple(&data.to_string(), &files);
        check(json!([source, plist])).unwrap();
        for bad in [
            json!([]),
            json!([source]),
            json!([source, source, plist]),
            json!([source,plist,{"file":"../A.swift","findings":[]}]),
        ] {
            assert!(check(bad).is_err());
        }
        for signal in [
            json!({"line":0,"kind":"empty-catch"}),
            json!({"line":2,"kind":"empty-catch"}),
            json!({"line":1,"kind":"arbitrary-loads"}),
            json!({"line":1,"kind":"unrecognized"}),
            json!({"line":1,"kind":"empty-catch","text":"PRIVATE_RAW"}),
        ] {
            assert!(check(json!([{"file":"A.swift","findings":[signal]},plist])).is_err());
        }
    }
}
