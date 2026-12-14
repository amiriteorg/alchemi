//! Nightly only. Diagnose failed project scripts without changing the raw gate.
use super::{BTreeMap, Comparison, Status};
use serde_json::{Value, json};

const TOOLS: [&str; 8] = [
    "bun", "eslint", "jest", "pnpm", "tsc", "tsx", "vite", "vitest",
];

fn direct_tool(script: &str) -> Option<&'static str> {
    let first = script
        .trim_start_matches([' ', '\t'])
        .split([' ', '\t'])
        .next()?;
    TOOLS.into_iter().find(|&tool| tool == first)
}

pub(super) fn diagnose(
    manifest: &str,
    pair: &Comparison,
    mut control: impl FnMut(&str, &str) -> bool,
) -> BTreeMap<&'static str, &'static str> {
    let mut missing = BTreeMap::new();
    if pair.suite_changed
        || pair.baseline.snapshot_id != pair.current.snapshot_id
        || pair.baseline.checks != pair.current.checks
        || pair.baseline.outcomes != pair.current.outcomes
        || pair.behavior() != Status::Failed
    {
        return missing;
    }
    let Ok(package) = serde_json::from_str::<Value>(manifest) else {
        return missing;
    };
    for stage in ["build", "typecheck", "test"] {
        if pair.current.checks.get(stage) != Some(&Status::Failed) {
            continue;
        }
        let Some(tool) = package["scripts"][stage].as_str().and_then(direct_tool) else {
            continue;
        };
        // Only literals from TOOLS enter the synthetic script. The real script,
        // arguments and project files never enter these two fresh guests.
        let script = format!(
            "node --version >/dev/null && command -v node >/dev/null && ! command -v {tool} >/dev/null"
        );
        let probe = json!({"scripts":{(stage):script}});
        let data = json!({"package.json":probe.to_string()}).to_string();
        if control(stage, &data) && control(stage, &data) {
            missing.insert(stage, tool);
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::repair::Run;

    #[test]
    fn only_a_direct_known_command_can_select_a_control() {
        for script in [
            "env tsc",
            "tsc;foo",
            "npx vite",
            "./vitest",
            "tsc\nfalse",
            "node custom.js",
            "",
        ] {
            assert_eq!(direct_tool(script), None);
        }
        assert_eq!(direct_tool("  vitest run private"), Some("vitest"));
    }

    #[test]
    fn inconsistent_evidence_never_names_a_missing_tool() {
        let run = || Run {
            suite_id: None,
            skipped_tests: None,
            snapshot_id: "a".repeat(64),
            verdict: "failed",
            outcomes: BTreeMap::from([("CASE case 1".into(), Status::Passed)]),
            scaling: BTreeMap::new(),
            checks: BTreeMap::from([("test", Status::Failed)]),
            blockers: 0,
        };
        let mut pair = Comparison::new("image".into(), run(), run());
        let manifest = r#"{"scripts":{"test":"vitest run PRIVATE","build":"tsc"}}"#;
        let mut count = 0;
        assert!(
            diagnose(manifest, &pair, |stage, data| {
                count += 1;
                assert_eq!(stage, "test");
                assert!(!data.contains("PRIVATE"));
                count == 1
            })
            .is_empty()
        );
        assert_eq!(count, 2);
        pair.baseline.checks.insert("test", Status::Passed);
        assert!(diagnose(manifest, &pair, |_, _| panic!("unequal checks")).is_empty());
    }
}
