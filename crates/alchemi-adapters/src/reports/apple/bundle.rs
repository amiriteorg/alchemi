//! Translate a bounded main-app inspection into findings without exposing plist values.
use super::{Match, Reports, Rule, decode, rule};
use alchemi_core::{
    Category::{Privacy, Security},
    Finding,
    Severity::{High, Medium},
    app_store::Signature,
};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeSet;

pub const USAGE: [&str; 8] = [
    "camera",
    "contacts",
    "location",
    "location-always",
    "microphone",
    "photos",
    "photos-add",
    "tracking",
];
pub const APIS: [&str; 5] = [
    "active-keyboards",
    "disk-space",
    "file-timestamp",
    "system-boot-time",
    "user-defaults",
];
const INFO: &str = "Info.plist";
const MANIFEST: &str = "PrivacyInfo.xcprivacy";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    version: u8,
    pub digest: String,
    pub signature: Signature,
    pub manifest: bool,
    pub references: Vec<String>,
    pub declared: Vec<String>,
    pub detected: Vec<String>,
    pub described: Vec<String>,
    blank: Vec<String>,
    signals: Vec<String>,
}

fn usage_rule(name: &str) -> Result<Rule> {
    let impact = match name {
        "camera" => "Review camera access and supply NSCameraUsageDescription.",
        "microphone" => "Review recording access and supply NSMicrophoneUsageDescription.",
        "location" => "Review location access and supply NSLocationWhenInUseUsageDescription.",
        "location-always" => {
            "Review background location and supply NSLocationAlwaysAndWhenInUseUsageDescription."
        }
        "photos" => "Review photo access and supply NSPhotoLibraryUsageDescription.",
        "photos-add" => "Review photo exports and supply NSPhotoLibraryAddUsageDescription.",
        "contacts" => "Review contact access and supply NSContactsUsageDescription.",
        "tracking" => "Review tracking and supply NSUserTrackingUsageDescription.",
        _ => bail!("unknown usage check"),
    };
    Ok(Rule {
        suffix: INFO,
        category: Privacy,
        severity: Medium,
        title: "Review the packaged purpose string",
        evidence: "A requested, inferred or blank usage description has no resolved value in the main Info.plist.",
        impact,
    })
}

fn bundle_rule(signal: &str) -> Result<Rule> {
    Ok(match signal {
        "unsigned" | "ad-hoc" => Rule {
            suffix: INFO,
            category: Security,
            severity: High,
            title: "Check distribution signing",
            evidence: "The main executable is unsigned or marked ad hoc.",
            impact: "Check the selected archive and distribution signing configuration.",
        },
        "identifier" => Rule {
            suffix: INFO,
            category: Security,
            severity: High,
            title: "Review the application identifier",
            evidence: "The embedded XML entitlements lack an application identifier matching the bundle ID.",
            impact: "Compare the signed entitlements and bundle identifier with the distribution profile.",
        },
        "debug" => Rule {
            suffix: INFO,
            category: Security,
            severity: High,
            title: "Debugger entitlement enabled",
            evidence: "The main executable's XML entitlements enable get-task-allow.",
            impact: "Check that the submitted archive uses a distribution profile.",
        },
        "missing-manifest" => Rule {
            suffix: INFO,
            category: Privacy,
            severity: High,
            title: "Missing main app privacy manifest",
            evidence: "An operator requirement or API marker calls for a manifest and the root manifest is absent.",
            impact: "Check required-reason API use and include PrivacyInfo.xcprivacy in the app target.",
        },
        "arbitrary-loads" | "missing-reasons" | "collection-details" | "tracking-domains" => {
            rule(signal)?
        }
        _ => bail!("unknown packaged app signal"),
    })
}

pub fn inspect(
    data: &str,
    required: &[String],
    required_apis: &[String],
    require_manifest: bool,
) -> Result<(Evidence, Vec<Finding>)> {
    let evidence: Evidence = decode(data)?;
    ensure!(
        evidence.version == 1
            && evidence.digest.len() == 64
            && evidence
                .digest
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')),
        "invalid app evidence"
    );
    for names in [
        required,
        &evidence.detected,
        &evidence.described,
        &evidence.blank,
    ] {
        ensure!(
            names.windows(2).all(|p| p[0] < p[1])
                && names.iter().all(|n| USAGE.contains(&n.as_str())),
            "invalid usage checks"
        );
    }
    ensure!(
        !evidence
            .blank
            .iter()
            .any(|key| evidence.described.contains(key))
            && evidence.signals.windows(2).all(|p| p[0] < p[1]),
        "conflicting app evidence"
    );
    for names in [required_apis, &evidence.references, &evidence.declared] {
        ensure!(
            names.windows(2).all(|p| p[0] < p[1])
                && names.iter().all(|n| APIS.contains(&n.as_str())),
            "invalid API checks"
        );
    }
    ensure!(
        evidence.manifest || evidence.declared.is_empty(),
        "unexpected API declarations"
    );
    let mut reports = Reports::default();
    let mut add = |name: &str, check: Rule| {
        let path = if check.suffix == ".xcprivacy" {
            MANIFEST
        } else {
            INFO
        };
        ensure!(
            path == INFO || evidence.manifest,
            "finding references absent manifest"
        );
        reports.add(
            Match {
                dependency: None,
                path: path.into(),
                start: 1,
                end: 1,
                rule: format!("alchemi.app-store.{name}"),
                category: check.category,
                severity: check.severity,
                title: check.title,
                evidence: check.evidence.into(),
                impact: check.impact,
            },
            &|path| Ok(path.to_owned()),
        )
    };
    for signal in &evidence.signals {
        ensure!(
            match signal.as_str() {
                "debug" => evidence.signature != Signature::Unsigned,
                "identifier" => evidence.signature == Signature::Embedded,
                "unsigned" | "ad-hoc" | "missing-manifest" => false,
                _ => true,
            },
            "inconsistent app signal"
        );
        add(signal, bundle_rule(signal)?)?;
    }
    let sign = match evidence.signature {
        Signature::Unsigned => Some("unsigned"),
        Signature::AdHoc => Some("ad-hoc"),
        Signature::Embedded => None,
    };
    if let Some(name) = sign {
        add(name, bundle_rule(name)?)?;
    }
    let apis: BTreeSet<_> = required_apis.iter().chain(&evidence.references).collect();
    if evidence.manifest {
        for api in apis {
            if !evidence.declared.contains(api) {
                let impact = match api.as_str() {
                    "user-defaults" => {
                        "Review UserDefaults access and declare the appropriate reason."
                    }
                    "active-keyboards" => {
                        "Review active keyboard checks and declare the appropriate reason."
                    }
                    "file-timestamp" => {
                        "Review file timestamp access and declare the appropriate reason."
                    }
                    "disk-space" => "Review disk space queries and declare the appropriate reason.",
                    "system-boot-time" => {
                        "Review system uptime queries and declare the appropriate reason."
                    }
                    _ => bail!("unknown API category"),
                };
                add(
                    &format!("api-{api}"),
                    Rule {
                        suffix: ".xcprivacy",
                        category: Privacy,
                        severity: Medium,
                        title: "Review a missing API category",
                        evidence: "The app manifest omits a category required by the operator or suggested by executable markers.",
                        impact,
                    },
                )?;
            }
        }
    } else if require_manifest || !apis.is_empty() {
        add("missing-manifest", bundle_rule("missing-manifest")?)?;
    }
    let mut expected: BTreeSet<&str> = required
        .iter()
        .chain(&evidence.detected)
        .chain(&evidence.blank)
        .map(String::as_str)
        .collect();
    if expected.contains("location-always") {
        expected.insert("location");
    }
    for usage in expected {
        if !evidence.described.iter().any(|v| v == usage) {
            add(&format!("usage-{usage}"), usage_rule(usage)?)?;
        }
    }
    let mut findings = reports.take(INFO);
    findings.extend(reports.take(MANIFEST));
    Ok((evidence, findings))
}
