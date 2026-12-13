use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/swift-build")
}

fn invoke(root: &Path, mode: &str, options: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg(mode)
        .arg(root)
        .args(options)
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
    if output.stdout.is_empty() {
        assert_eq!(code, 2);
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn periphery_import_validates_locations_and_redacts_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("periphery.json");
    let file = path.to_str().unwrap();
    let row = json!({"name":"PRIVATE_DECL","ids":["PRIVATE_ID"],"kind":"class","hints":["unused"],"location":"Sources/Aurum/Gold.swift:1:13"});
    fs::write(&path, json!([row]).to_string()).unwrap();
    let result = invoke(
        &sample(),
        "scan",
        &["--periphery-report", file, "--report-version", "2"],
        1,
    );
    let issue = &result["findings"][0];
    assert_eq!(issue["platform"], "apple");
    assert_eq!(issue["ruleId"], "periphery.unused");
    assert_eq!(issue["location"]["startLine"], 1);
    assert!(issue.get("patch").is_none());
    let sarif = invoke(
        &sample(),
        "scan",
        &["--periphery-report", file, "--format", "sarif"],
        1,
    );
    assert_eq!(
        sarif["runs"][0]["results"][0]["partialFingerprints"]["alchemi/v1"],
        issue["id"]
    );
    let audit = invoke(
        &sample(),
        "audit",
        &["--format", "json", "--periphery-report", file],
        2,
    );
    assert_eq!(audit["externalAnalyzers"], json!(["periphery"]));
    assert_ne!(audit["verdict"], "passed");
    for (field, wrong) in [
        ("location", json!("../private.swift:1:1")),
        ("location", json!("Sources/Aurum/Gold.swift:0:1")),
        ("location", json!("Sources/Aurum/Gold.swift:1:999")),
        ("location", json!("Sources/Aurum/Gold.swift:9:0")),
        ("location", json!("Sources/Aurum/Gold.swift:150:1")),
        ("location", json!("Missing.swift:1:1")),
        ("hints", json!(["PRIVATE_UNKNOWN"])),
        ("hints", json!(["unused", "unused"])),
        ("errors", json!(["PRIVATE_BAD"])),
    ] {
        let mut bad = row.clone();
        bad[field] = wrong;
        fs::write(&path, json!([row, bad]).to_string()).unwrap();
        assert_eq!(
            invoke(&sample(), "scan", &["--periphery-report", file], 2),
            Value::Null
        );
    }
    fs::write(&path, "[]").unwrap();
    assert_eq!(
        invoke(&sample(), "scan", &["--periphery-report", file], 0),
        json!([])
    );
}

#[test]
fn never_launch_a_project_build_on_the_host() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("Package.swift"),
        "import Foundation\nFileManager.default.createFile(atPath: \"ran\",contents:nil)",
    )
    .unwrap();
    fs::write(root.join("Main.swift"), "struct Value {}").unwrap();
    let pin = format!("sha256:{}", "1".repeat(64));
    let flags = [
        "--run-analyzer",
        "swift-build",
        "--analyzer-image",
        &pin,
        "--analyzer-endpoint",
        "/unavailable",
    ];
    for opts in [
        vec![],
        vec!["--analyzer-backend", "rootless"],
        vec!["--analyzer-backend", "macos-vm"],
        vec!["--analyzer-backend", "microvm"],
    ] {
        assert_eq!(
            invoke(root, "scan", &[&flags[..], &opts].concat(), 2),
            Value::Null
        );
    }
    assert_eq!(invoke(root, "scan", &["--with-periphery"], 2), Value::Null);
    assert!(!root.join("ran").exists());
    assert!(!root.join(".build").exists());
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn mac_transport_scopes_requests_and_rechecks_sources() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let bundle = temp.path();
    let root = bundle.join("project");
    fs::create_dir_all(root.join("App.xcodeproj")).unwrap();
    fs::create_dir_all(root.join(".build")).unwrap();
    fs::write(root.join(".build/Other.swift"), "PRIVATE_OTHER").unwrap();
    fs::write(root.join(".env"), "PRIVATE_TOKEN").unwrap();
    fs::write(root.join("App.xcodeproj/project.pbxproj"), "test").unwrap();
    fs::write(root.join("File.swift"), "struct A {}").unwrap();
    let worker = bundle.join("alchemi-macos-vm");
    let cli = bundle.join("alchemi");
    fs::copy(env!("CARGO_BIN_EXE_alchemi"), &cli).unwrap();
    // Read the wire request as data. Never execute it.
    fs::write(&worker,r#"#!/bin/sh
set -eu
[ "$3" = swift-build ] || exit 125
/bin/cat > "$1/request"
hash=$(/usr/bin/shasum -a 256 "$1/request" | /usr/bin/cut -d ' ' -f 1)
if [ -f "$1/change" ]; then echo edit >> "$1/project/File.swift"; fi
printf '{"version":1,"digest":"%s","strict":true,"periphery":true,"indexed":["File.swift"],"signals":[{"file":"File.swift","line":1,"column":8,"kind":"unused"},{"file":"File.swift","line":1,"column":1,"kind":"warning"}]}' "$hash"
"#).unwrap();
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |scheme: &str| {
        Command::new(&cli)
            .arg("scan")
            .arg(&root)
            .args([
                "--report-version",
                "2",
                "--run-analyzer",
                "swift-build",
                "--with-periphery",
                "--analyzer-backend",
                "macos-vm",
                "--analyzer-endpoint",
                bundle.to_str().unwrap(),
                "--analyzer-image",
                &format!("sha256:{}", "a".repeat(64)),
                "--xcode-project",
                "App.xcodeproj",
                "--xcode-scheme",
                scheme,
                "--ios-simulator",
            ])
            .output()
            .unwrap()
    };
    for invalid in ["--help", "A/B", "  "] {
        assert_eq!(run(invalid).status.code(), Some(2));
        assert!(!bundle.join("request").exists());
    }
    let out = run("App");
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&fs::read(bundle.join("request")).unwrap()).unwrap();
    assert_eq!(payload["files"].as_object().unwrap().len(), 2);
    assert_eq!(payload["files"]["File.swift"], "7374727563742041207b7d");
    assert_eq!(payload["project"], "App.xcodeproj");
    assert_eq!(payload["scheme"], "App");
    assert_eq!(payload["simulator"], true);
    assert_eq!(payload["periphery"], true);
    let response: Value = serde_json::from_slice(&out.stdout).unwrap();
    let findings = response["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    for rule in ["swift.warning", "periphery.unused"] {
        assert!(
            findings
                .iter()
                .any(|f| f["ruleId"] == rule && f["platform"] == "apple")
        );
    }
    fs::write(bundle.join("change"), "").unwrap();
    let stale = run("App");
    assert_eq!(stale.status.code(), Some(2));
    assert!(stale.stdout.is_empty());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("inputs changed"));
}

#[test]
#[ignore = "requires installed macOS VM companion and pinned Swift + Periphery guest"]
fn live_mac_worker_returns_six_source_bound_signals() {
    let report = invoke(
        &sample(),
        "scan",
        &[
            "--report-version",
            "2",
            "--run-analyzer",
            "swift-build",
            "--with-periphery",
            "--analyzer-backend",
            "macos-vm",
            "--analyzer-endpoint",
            &std::env::var("ALCHEMI_MACOS_BUNDLE").unwrap(),
            "--analyzer-image",
            &std::env::var("ALCHEMI_MACOS_IMAGE").unwrap(),
        ],
        1,
    );
    let mut actual: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert_eq!(f["platform"], "apple");
            (
                f["location"]["startLine"].as_u64().unwrap(),
                f["ruleId"].as_str().unwrap(),
            )
        })
        .collect();
    actual.sort_unstable();
    assert_eq!(
        actual,
        [
            (1, "periphery.unused"),
            (2, "swift.concurrency"),
            (5, "periphery.unused"),
            (6, "periphery.unused"),
            (7, "swift.unused-binding"),
            (8, "swift.unused-result")
        ]
    );
}
