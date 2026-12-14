//! Compile external identifiers into bounded, fixed XCUITest methods in memory.
use crate::sources;
use alchemi_core::{
    source_sha256,
    xcode::{Audit, UiProbe},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fmt::Write,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    version: u8,
    source: String,
    target: String,
    journeys: Vec<Journey>,
    #[serde(default)]
    audits: Vec<Audit>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Journey {
    #[serde(default)]
    via: Vec<String>,
    tap: String,
    appears: String,
}

pub(super) struct Plan {
    path: PathBuf,
    digest: String,
    pub source: String,
    pub swift: String,
    pub probes: Vec<(String, UiProbe)>,
}

fn identifier(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

impl Plan {
    pub fn load(
        path: &Path,
        root: &Path,
        project: &str,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Self> {
        ensure!(
            path.is_absolute() && !path.canonicalize()?.starts_with(root),
            "journey contract must be an absolute path outside the project"
        );
        let bytes = sources::read_bytes(path)?;
        ensure!(bytes.len() <= 16384, "journey contract exceeds 16 KiB");
        let spec: Contract = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid iOS journey contract"))?;
        let name = Path::new(project)
            .file_stem()
            .and_then(|s| s.to_str())
            .context("invalid project")?;
        ensure!(
            spec.version == 1
                && identifier(name)
                && identifier(&spec.target)
                && (1..=5).contains(&spec.journeys.len())
                && spec.audits.len() <= 5,
            "expected one to five journeys, a supported project and UI test target"
        );
        ensure!(
            spec.source.ends_with(".swift")
                && files.get(&spec.source).is_some_and(
                    |s| s == b"// alchemi:journeys:v1\n" || s == b"// alchemi:journeys:v1"
                ),
            "expected a dedicated Swift journey placeholder"
        );
        let digest = source_sha256(&bytes);
        let mut methods = String::new();
        let mut probes = vec![];
        let mut add = |probe, body: String| -> Result<()> {
            let method = format!("testProbe{}_{}", probes.len(), digest);
            let url = format!(
                "test://com.apple.xcode/{name}/{}/AlchemiJourney/{method}",
                spec.target
            );
            probes.push((source_sha256(url.as_bytes()), probe));
            writeln!(methods, "  @MainActor func {method}() throws {{ {body} }}")?;
            Ok(())
        };
        for (index, item) in spec.journeys.iter().enumerate() {
            ensure!(
                item.via.len() <= 4
                    && item.via.iter().all(|s| identifier(s))
                    && identifier(&item.tap)
                    && identifier(&item.appears)
                    && item.tap != item.appears
                    && !spec.journeys[..index].contains(item),
                "invalid or repeated iOS journey"
            );
            let journey = index + 1;
            // All interpolated identifiers are restricted to ASCII letters, digits, dot, dash
            // and underscore. No Swift escapes, substitutions or expressions are accepted.
            let via = serde_json::to_string(&item.via)?;
            for (probe, control) in [
                (UiProbe::NoTap { journey }, true),
                (UiProbe::Tap { journey }, false),
            ] {
                add(
                    probe,
                    format!(
                        "try observe({via}, \"{}\", \"{}\", control: {control})",
                        item.tap, item.appears
                    ),
                )?;
            }
        }
        for (i, &audit) in spec.audits.iter().enumerate() {
            ensure!(!spec.audits[..i].contains(&audit), "duplicate iOS audit");
            let kind = match audit {
                Audit::TextClipped => "textClipped",
                Audit::DynamicType => "dynamicType",
                Audit::Contrast => "contrast",
                Audit::HitRegion => "hitRegion",
                Audit::SufficientElementDescription => "sufficientElementDescription",
            };
            add(
                UiProbe::Accessibility { audit },
                format!("try launch().performAccessibilityAudit(for: .{kind})"),
            )?;
        }
        let swift = include_str!("Journey.swift.in")
            .replace("  // Generated test methods follow.", &methods);
        Ok(Self {
            path: path.to_owned(),
            digest,
            source: spec.source,
            swift,
            probes,
        })
    }

    pub fn recheck(&self, root: &Path) -> Result<()> {
        ensure!(
            !self.path.canonicalize()?.starts_with(root)
                && source_sha256(&sources::read_bytes(&self.path)?) == self.digest,
            "iOS journey contract changed during verification"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn accept_only_a_dedicated_slot_and_a_bounded_external_contract() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("repo");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let path = dir.path().join("contract.json");
        let files = BTreeMap::from([(
            "Slot.swift".to_owned(),
            b"// alchemi:journeys:v1\n".to_vec(),
        )]);
        let valid = json!({"version":1,"target":"Checks","source":"Slot.swift",
            "journeys":[{"via":["start"],"tap":"button.pay","appears":"success"}],
            "audits":["textClipped","hitRegion","dynamicType","contrast","sufficientElementDescription"]});
        fs::write(&path, valid.to_string())?;
        let load = || Plan::load(&path, &root, "Aurum.xcodeproj", &files);
        let plan = load()?;
        assert_eq!(plan.probes.len(), 7);
        assert!(
            plan.swift
                .contains("try observe([\"start\"], \"button.pay\", \"success\", control: true)")
        );
        assert_eq!(plan.swift.matches("func testProbe").count(), 7);
        assert_eq!(plan.swift.matches("performAccessibilityAudit").count(), 5);
        let mut occupied = files.clone();
        occupied.insert("Slot.swift".to_owned(), b"existing tests".to_vec());
        assert!(Plan::load(&path, &root, "Aurum.xcodeproj", &occupied).is_err());
        let local = root.join("in.json");
        fs::copy(&path, &local)?;
        assert!(Plan::load(&local, &root, "Aurum.xcodeproj", &files).is_err());
        for (field, bad) in [
            ("version", json!(2)),
            ("journeys", json!([])),
            ("journeys", json!([{"tap":"a","appears":"a"}])),
            (
                "journeys",
                json!([{"tap":"a","appears":"b","via":["a","b","c","d","e"]}]),
            ),
            (
                "journeys",
                json!([{"tap":"a","appears":"b","via":["PRIVATE\n"]}]),
            ),
            ("journeys", json!([{"tap":"a","appears":"b","extra":1}])),
            (
                "journeys",
                json!([{"tap":"a","appears":"b"},{"tap":"a","appears":"b"}]),
            ),
            ("journeys", json!([{"tap":"PRIVATE\"","appears":"x"}])),
            ("target", json!("PRIVATE/other")),
            ("source", json!("../Slot.swift")),
            ("audits", json!(["textClipped", "textClipped"])),
            ("audits", json!(["PRIVATE"])),
            ("PRIVATE", json!(true)),
        ] {
            let mut input = valid.clone();
            input[field] = bad;
            fs::write(&path, input.to_string())?;
            let err = load().err().context("accepted bad contract")?;
            assert!(!format!("{err:#}").contains("PRIVATE"));
            assert!(plan.recheck(&root).is_err());
        }
        Ok(())
    }
}
