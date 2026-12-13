use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
const POLICY: &str = include_str!("../../../fixtures/arena/project.toml");
const SEED: &str = include_str!("../../../fixtures/arena/policy.ts.txt");
const SAFE: &str = include_str!("../../../fixtures/arena/control.tsx.txt");

fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_"));
    }
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if code == 2 && args[0] == "scan" {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn syntax_policies_cover_pairs_across_scan_sarif_and_audit() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".alchemi.toml"), POLICY).unwrap();
    fs::write(root.join("control.tsx"), SAFE).unwrap();
    assert_eq!(run(root, &["scan"], 0), json!([]));
    fs::write(root.join("policy.ts"), SEED).unwrap();
    let v2 = run(root, &["scan", "--report-version", "2"], 1);
    let rows = v2["findings"].as_array().unwrap();
    let expected = [
        "dynamic-html",
        "dynamic-code",
        "credential-literal",
        "legacy-digest",
        "route-guard",
    ];
    assert_eq!(rows.len(), 10);
    for (i, f) in rows.iter().enumerate() {
        assert_eq!(f["ruleId"], format!("alchemi.security.{}", expected[i / 2]));
        assert_eq!(f["location"]["startLine"], i + 2);
        assert_eq!(f["location"]["file"], "policy.ts");
        assert_eq!(f["category"], "security");
        assert_eq!(f["platform"], "web");
        assert!(f.get("patch").is_none());
    }
    let sarif = run(root, &["scan", "--format", "sarif"], 1);
    let audit = run(root, &["audit", "--format", "json"], 2);
    assert_eq!(audit["verdict"], "incomplete");
    fs::write(
        root.join(".alchemi.toml"),
        POLICY.replace("authorize", "allow"),
    )
    .unwrap();
    let changed = run(root, &["audit", "--format", "json"], 2);
    assert_ne!(audit["snapshotId"], changed["snapshotId"]);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(
            sarif["runs"][0]["results"][i]["partialFingerprints"]["alchemi/v1"],
            row["id"]
        );
        assert!(
            audit["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["rule"] == row["ruleId"] && issue["line"] == i + 2)
        );
    }
}

#[test]
fn credential_fingerprints_omit_values_and_rules_can_be_disabled() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("settings.js");
    fs::write(&file, "const password = 'PRIVATE_ONE';").unwrap();
    let a = run(dir.path(), &["scan"], 1);
    fs::write(&file, "// moved\nconst password = 'PRIVATE_TWO';").unwrap();
    let b = run(dir.path(), &["scan"], 1);
    assert_eq!(a[0]["id"], b[0]["id"]);
    fs::write(
        dir.path().join(".alchemi.toml"),
        "disabled_rules = ['alchemi.security.credential-literal']",
    )
    .unwrap();
    assert_eq!(run(dir.path(), &["scan"], 0), json!([]));
}

#[test]
fn guard_is_opt_in_and_must_precede_the_handler() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("routes.js"),
        r#"
        router.get("/a", authorize);
        router.post("/b", /* authorize */ other, handler);
        app.put("/c", authorize, handler);
        app.get("setting");
    "#,
    )
    .unwrap();
    assert_eq!(run(root, &["scan"], 0), json!([]));
    let config = root.join(".alchemi.toml");
    for guard in ["", "auth()", "a b", "a.b", "0name"] {
        fs::write(&config, POLICY.replace("authorize", guard)).unwrap();
        run(root, &["scan"], 2);
    }
    fs::write(&config, POLICY).unwrap();
    let rows = run(root, &["scan"], 1);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["location"]["startLine"], 2);
    assert_eq!(rows[1]["location"]["startLine"], 3);
}

#[test]
fn literal_templates_and_interpolation_are_distinct() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("module.mjs"),
        r#"
        const options = {"client-secret": `PRIVATE_DEMO`};
        const apiKey = `${loadSetting()}`;
        panel.innerHTML = `<b>fixed</b>`;
        panel.innerHTML = `<b>${label}</b>`;
        crypto.createHash("SHA1");
        crypto.createHash("sha512");
        Function();
        Function(source);
    "#,
    )
    .unwrap();
    let findings = run(root, &["scan"], 1);
    let lines: Vec<_> = findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["location"]["startLine"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 5, 6, 9]);
}
