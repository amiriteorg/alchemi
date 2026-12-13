//! Only host-selected rule text reaches a report. Neither compiler prose nor
//! declaration names, USRs, replacement suggestions or build paths survive.
use super::{Failures, Match, Reports, decode};
use alchemi_core::{Category, Severity};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
struct Unused {
    #[serde(flatten)]
    failures: Failures,
    kind: String,
    hints: [String; 1],
    location: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Build {
    version: u8,
    digest: String,
    strict: bool,
    periphery: bool,
    indexed: Vec<String>,
    signals: Vec<Signal>,
}

#[derive(Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
struct Signal {
    file: String,
    line: usize,
    column: usize,
    kind: String,
}

fn hint(value: &str) -> Result<&'static str> {
    Ok(match value {
        "unused" => "unused",
        "assignOnlyProperty" => "write-only",
        "redundantProtocol" => "redundant-protocol",
        "redundantPublicAccessibility" => "redundant-public",
        "superfluousIgnoreCommand" => "stale-ignore",
        "redundantConformance" => "redundant-conformance",
        h if h.starts_with("redundantConformance(replace with: '") && h.ends_with("')") => {
            "redundant-conformance"
        }
        _ => bail!("unknown Periphery hint"),
    })
}

impl Reports {
    fn swift_signal(&mut self, signal: Signal, periphery: bool) -> Result<()> {
        let Signal {
            file,
            line,
            column,
            kind,
        } = signal;
        ensure!(
            file.ends_with(".swift") && line > 0 && column > 0,
            "invalid Swift diagnostic position"
        );
        let (rule, title, impact) = match kind.as_str() {
            "concurrency" => (
                "swift.concurrency",
                "Strict concurrency warning",
                "Check actor isolation and Sendable requirements before sharing this value.",
            ),
            "unused-result" => (
                "swift.unused-result",
                "Unused return value",
                "Check whether this result must be handled or explicitly discarded.",
            ),
            "unused-binding" => (
                "swift.unused-binding",
                "Unused local binding",
                "Use the value or remove the binding while preserving necessary side effects.",
            ),
            "deprecated" => (
                "swift.deprecated",
                "Deprecated Swift API",
                "Review the local compiler diagnostic for a supported replacement.",
            ),
            "warning" => (
                "swift.warning",
                "Swift compiler warning",
                "Review this line in the selected build configuration.",
            ),
            "unused" => (
                "periphery.unused",
                "Potentially unused Swift declaration",
                "Check unbuilt targets, runtime references and external clients before removal.",
            ),
            "write-only" => (
                "periphery.write-only",
                "Property assigned but never read",
                "Check whether the stored value should be used or removed.",
            ),
            "redundant-protocol" => (
                "periphery.redundant-protocol",
                "Potentially redundant protocol",
                "Check conformances and API compatibility before simplifying.",
            ),
            "redundant-conformance" => (
                "periphery.redundant-conformance",
                "Potentially redundant conformance",
                "Check inherited requirements before changing the conformance.",
            ),
            "redundant-public" => (
                "periphery.redundant-public",
                "Possibly unnecessary public access",
                "Check downstream source compatibility before narrowing access.",
            ),
            "stale-ignore" => (
                "periphery.stale-ignore",
                "Potentially stale Periphery suppression",
                "Check that all relevant targets were indexed before removing the suppression.",
            ),
            _ => bail!("unknown Swift signal"),
        };
        let from_index = rule.starts_with("periphery.");
        ensure!(!from_index || periphery, "unexpected Periphery result");
        self.swift
            .locations
            .entry(file.clone())
            .or_default()
            .push((line, Some(column)));
        let evidence = if from_index {
            "Periphery flagged this location in the indexed targets."
        } else {
            "The Swift compiler emitted a warning with complete concurrency checking enabled."
        };
        self.add(
            Match {
                path: file,
                start: line,
                end: line,
                rule: rule.into(),
                title,
                impact,
                category: if kind == "concurrency" {
                    Category::Concurrency
                } else {
                    Category::Quality
                },
                severity: Severity::Medium,
                dependency: None,
                evidence: evidence.into(),
            },
            &|p| Ok(p.to_owned()),
        )
    }

    pub fn periphery(
        &mut self,
        data: &str,
        normalize: impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        for row in decode::<Vec<Unused>>(data)? {
            row.failures.check()?;
            ensure!(!row.kind.is_empty(), "missing declaration kind");
            let mut fields = row.location.rsplitn(3, ':');
            let mut position = || {
                fields
                    .next()
                    .and_then(|n| n.parse::<usize>().ok())
                    .context("invalid Periphery location")
            };
            let column = position()?;
            let line = position()?;
            let file = normalize(fields.next().context("missing Periphery path")?)?;
            self.swift_signal(
                Signal {
                    file,
                    line,
                    column,
                    kind: hint(&row.hints[0])?.into(),
                },
                true,
            )?;
        }
        Ok(())
    }

    pub fn swift_build(
        &mut self,
        data: &str,
        digest: &str,
        selected: impl Fn(&str) -> bool,
        periphery: bool,
    ) -> Result<()> {
        let result = decode::<Build>(data)?;
        ensure!(
            result.version == 1
                && result.digest == digest
                && result.strict
                && result.periphery == periphery,
            "inconsistent Swift build evidence"
        );
        let mut indexed = BTreeSet::new();
        for path in result.indexed {
            ensure!(
                path.ends_with(".swift")
                    && path != "Package.swift"
                    && selected(&path)
                    && indexed.insert(path),
                "invalid index coverage"
            );
        }
        ensure!(!indexed.is_empty(), "no indexed Swift source");
        let mut seen = BTreeSet::new();
        for signal in result.signals {
            ensure!(
                signal.file != "Package.swift" && selected(&signal.file) && seen.insert(signal),
                "unexpected or repeated Swift diagnostic"
            );
        }
        for signal in seen {
            self.swift_signal(signal, periphery)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    #[test]
    fn only_complete_matching_worker_evidence_can_produce_findings() {
        let signal = json!({"file":"A.swift","line":1,"column":3,"kind":"concurrency"});
        let good = json!({"version":1,"digest":"expected","strict":true,"periphery":false,
          "indexed":["A.swift"],"signals":[signal]});
        let run = |value: &Value| -> Result<Reports> {
            let mut reports = Reports::default();
            reports.swift_build(
                &value.to_string(),
                "expected",
                |path| matches!(path, "A.swift" | "Package.swift"),
                false,
            )?;
            reports.check_swift(
                &BTreeMap::from([("A.swift".into(), b"struct A {}".to_vec())]),
                false,
            )?;
            Ok(reports)
        };
        let row = run(&good).unwrap().take("A.swift").pop().unwrap();
        assert_eq!(row.rule_id, "swift.concurrency");
        assert!(row.patch.is_none());
        for (k, v) in [
            ("version", json!(0)),
            ("strict", json!(false)),
            ("digest", json!("different")),
            ("periphery", json!(true)),
            ("raw", json!("PRIVATE_TEXT")),
            ("indexed", json!([])),
            ("indexed", json!(["Package.swift"])),
            ("indexed", json!(["Missing.swift"])),
            ("indexed", json!(["A.swift", "A.swift"])),
            ("signals", json!([signal, signal])),
        ] {
            let mut bad = good.clone();
            bad[k] = v;
            assert!(run(&bad).is_err(), "{k}");
        }
        for (k, v) in [
            ("file", json!("Missing.swift")),
            ("file", json!("Package.swift")),
            ("kind", json!("unused")),
            ("kind", json!("PRIVATE_TEXT")),
            ("raw", json!("PRIVATE_TEXT")),
            ("line", json!(0)),
            ("line", json!(2)),
            ("column", json!(0)),
            ("column", json!(100)),
        ] {
            let mut bad = good.clone();
            bad["signals"][0][k] = v;
            assert!(run(&bad).is_err(), "{k}");
        }
    }
}
