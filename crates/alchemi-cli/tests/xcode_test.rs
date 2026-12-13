use serde_json::Value;
use std::{path::Path, process::Command};

fn sample() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/xcode-test"
    ))
}

#[test]
fn no_host_fallback_or_implicit_simulator() {
    for flags in [
        &["--dark"][..],
        &["--large-text"],
        &["--min-tests", "0"],
        &["--max-test-ms", "300001"],
        &["--simulator", "phone"],
        &["--ios-runtime", "latest"],
        &["--simulator", "phone", "--ios-runtime", "latest"],
        &[],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("xcode-test")
            .arg(sample())
            .args([
                "--scheme",
                "Aurum",
                "--sandbox-endpoint",
                "/missing",
                "--sandbox-image",
                &format!("sha256:{}", "a".repeat(64)),
            ])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn companion_contract_and_repeated_destinations() {
    use serde_json::json;
    use std::{fs, os::unix::fs::PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let root = dir.join("sources");
    fs::create_dir_all(root.join("App.xcodeproj")).unwrap();
    for (name, data) in [
        ("App.xcodeproj/project.pbxproj", "sample"),
        ("File.swift", "let x = 1"),
        ("App.xctestplan", "{}"),
        (".env", "PRIVATE_TOKEN"),
        (".hidden.swift", "PRIVATE"),
    ] {
        fs::write(root.join(name), data).unwrap();
    }
    let cli = dir.join("alchemi");
    fs::copy(env!("CARGO_BIN_EXE_alchemi"), &cli).unwrap();
    let worker = dir.join("alchemi-macos-vm");
    // This companion consumes only JSON. Never invoke a compiler or project script.
    fs::write(
        &worker,
        r#"#!/bin/sh
set -eu
[ "$3" = xcode-test ] || exit 125
/bin/cat > "$1/request"
n=1
while [ -f "$1/request$n" ]; do n=$((n+1)); done
/bin/cp "$1/request" "$1/request$n"
hash=$(/usr/bin/shasum -a 256 "$1/request" | /usr/bin/cut -d ' ' -f 1)
if [ -f "$1/stale" ]; then hash=old; fi
if [ -f "$1/change" ]; then echo edit >> "$1/sources/File.swift"; fi
printf '{"version":1,"digest":"%s","tests":' "$hash"
/bin/cat "$1/tests$n"
printf '}'
"#,
    )
    .unwrap();
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |cases: &[Value], flags: &[&str], code: i32| {
        for i in 1..=6 {
            let _ = fs::remove_file(dir.join(format!("request{i}")));
        }
        for (i, tests) in cases.iter().enumerate() {
            fs::write(dir.join(format!("tests{}", i + 1)), tests.to_string()).unwrap();
        }
        let out = Command::new(&cli)
            .arg("xcode-test")
            .arg(&root)
            .args([
                "--scheme",
                "App",
                "--xcode-project",
                "App.xcodeproj",
                "--sandbox-endpoint",
                dir.to_str().unwrap(),
                "--sandbox-image",
                &format!("sha256:{}", "a".repeat(64)),
            ])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        for stream in [&out.stdout, &out.stderr] {
            let text = String::from_utf8_lossy(stream);
            assert!(!text.contains("PRIVATE") && !text.contains("let x"));
        }
        if out.stdout.is_empty() {
            assert_eq!(code, 2);
            return Value::Null;
        }
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let id = "a".repeat(64);
    let pass = json!([{"id":id,"ui":true,"durationMs":10,"status":"Passed"}]);
    let mut fail = pass.clone();
    fail[0]["status"] = json!("Failed");
    fail[0]["location"] = json!({"file":"File.swift","line":1});
    let mut other = pass.clone();
    other[0]["id"] = json!("b".repeat(64));
    let matrix = [
        "--simulator",
        "com.apple.CoreSimulator.SimDeviceType.iPhone-16",
        "--simulator",
        "com.apple.CoreSimulator.SimDeviceType.iPhone-16-Plus",
        "--ios-runtime",
        "com.apple.CoreSimulator.SimRuntime.iOS-18-0",
        "--dark",
        "--large-text",
        "--min-tests",
        "1",
        "--require-ui",
        "--max-test-ms",
        "10",
    ];
    let result = run(&vec![pass.clone(); 4], &matrix, 0);
    assert_eq!(result["verdict"], "passed");
    assert_eq!(result["destinations"].as_array().unwrap().len(), 2);
    for i in 1..=4 {
        let request: Value =
            serde_json::from_slice(&fs::read(dir.join(format!("request{i}"))).unwrap()).unwrap();
        assert_eq!(request.as_object().unwrap().len(), 5);
        assert_eq!(request["attempt"], 1 + (i - 1) % 2);
        assert_eq!(request["files"].as_object().unwrap().len(), 3);
        assert_eq!(request["files"]["App.xctestplan"], "7b7d");
        assert_eq!(
            request["simulator"]["device"],
            matrix[if i <= 2 { 1 } else { 3 }]
        );
        assert_eq!(request["simulator"]["appearance"], "dark");
        assert_eq!(
            request["simulator"]["contentSize"],
            "accessibility-extra-extra-extra-large"
        );
    }
    assert_eq!(
        run(
            &[pass.clone(), pass.clone(), other.clone(), other.clone()],
            &matrix,
            2
        )["differentSuites"],
        true
    );
    let pair = [pass.clone(), pass.clone()];
    let a = run(&pair, &[], 0);
    let slow = run(&pair, &["--max-test-ms", "9"], 1);
    assert_ne!(a["snapshotId"], slow["snapshotId"]);
    assert_eq!(slow["destinations"][0]["slow"], json!([id]));
    let broken = run(&[fail.clone(), pass.clone()], &[], 1);
    assert_eq!(broken["destinations"][0]["unstable"], json!([id]));
    assert_eq!(broken["verdict"], "failed");
    assert_eq!(
        run(&[pass.clone(), other], &[], 2)["destinations"][0]["suiteChanged"],
        true
    );
    assert_eq!(
        run(&pair, &["--min-tests", "2"], 2)["verdict"],
        "unverified"
    );
    for status in ["Skipped", "Expected Failure"] {
        let mut skip = pass.clone();
        skip[0]["status"] = json!(status);
        assert_eq!(run(&[skip, pass.clone()], &[], 2)["verdict"], "unverified");
    }
    let mut unit = pass.clone();
    unit[0]["ui"] = json!(false);
    assert_eq!(
        run(&[unit.clone(), unit], &["--require-ui"], 2)["verdict"],
        "unverified"
    );
    let mut unexpected = pass.clone();
    unexpected[0]["raw"] = json!("PRIVATE");
    fail[0]["location"]["line"] = json!(2);
    for invalid in [json!([]), json!([pass[0], pass[0]]), fail, unexpected] {
        assert!(run(&[pass.clone(), invalid], &[], 2).is_null());
    }
    fs::write(dir.join("stale"), "").unwrap();
    assert!(run(&pair, &[], 2).is_null());
    fs::remove_file(dir.join("stale")).unwrap();
    fs::write(dir.join("change"), "").unwrap();
    assert!(run(&pair, &[], 2).is_null());
}

#[test]
#[ignore = "requires installed macOS VM companion and pinned Xcode guest"]
fn live_xcode_test() {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("xcode-test")
        .arg(sample())
        .args([
            "--scheme",
            "Aurum",
            "--sandbox-endpoint",
            &std::env::var("ALCHEMI_MACOS_BUNDLE").unwrap(),
            "--sandbox-image",
            &std::env::var("ALCHEMI_MACOS_IMAGE").unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE"));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let destination = &report["destinations"][0];
    assert_eq!(destination["suiteChanged"], false);
    assert_eq!(destination["unstable"], serde_json::json!([]));
    let attempts = destination["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    for attempt in attempts {
        let rows = attempt.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|t| t["status"] == "Passed"));
        assert!(rows.iter().any(|t| t["status"] == "Skipped"));
        assert!(
            rows.iter()
                .any(|t| t["status"] == "Failed" && t["location"]["line"] == 6)
        );
    }
}
