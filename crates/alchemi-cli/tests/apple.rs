use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/apple")
        .join(name)
}

fn run(root: &Path, mode: &str, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .arg(mode)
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
    if code == 2 {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

fn live(root: &Path, mode: &str, args: &[&str], code: i32) -> Value {
    let image = env::var("ALCHEMI_SWIFT_IMAGE").unwrap();
    let socket = env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    run(
        root,
        mode,
        &[
            &[
                "--analyzer-image",
                &image,
                "--analyzer-socket",
                &socket,
                "--run-analyzer",
                "apple",
            ][..],
            args,
        ]
        .concat(),
        code,
    )
}

#[test]
fn apple_is_explicit_and_needs_a_local_image() {
    let root = sample("Seeded");
    assert_eq!(run(&root, "scan", &[], 0), json!([]));
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(["scan", "--run-analyzer", "apple"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("--analyzer-image")
    );
}

#[test]
#[ignore = "requires local Apple image"]
fn seed_matches_exact_rules_and_safe_controls_stay_clean() {
    let root = sample("");
    let results = live(&root, "scan", &["--report-version", "2"], 1);
    let rows = results["findings"].as_array().unwrap();
    let expected = [
        ("App.entitlements", 1, "library-validation", "security"),
        ("Info.plist", 1, "arbitrary-loads", "security"),
        ("Info.plist", 1, "camera-description", "privacy"),
        ("PrivacyInfo.xcprivacy", 1, "missing-reasons", "privacy"),
        ("PrivacyInfo.xcprivacy", 1, "tracking-domains", "privacy"),
        ("Session.swift", 6, "legacy-tls", "security"),
        ("Session.swift", 7, "sensitive-default", "privacy"),
        ("Session.swift", 10, "empty-catch", "quality"),
    ];
    assert_eq!(rows.len(), expected.len(), "{results}");
    for (row, (file, line, rule, category)) in rows.iter().zip(expected) {
        assert_eq!(row["location"]["file"], format!("Seeded/{file}"));
        assert_eq!(row["location"]["startLine"], line);
        assert_eq!(row["ruleId"], format!("alchemi.apple.{rule}"));
        assert_eq!(row["category"], category);
        assert_eq!(row["layer"], "deterministic");
        assert_eq!(row["platform"], "apple");
        assert!(row.get("patch").is_none());
    }
    let sarif = live(
        &root,
        "scan",
        &["--report-version", "2", "--format", "sarif"],
        1,
    );
    assert_eq!(
        sarif["runs"][0]["results"][0]["partialFingerprints"]["alchemi/v1"],
        rows[0]["id"]
    );
    let audit = live(&root, "audit", &["--format", "json"], 1);
    assert_eq!(audit["externalAnalyzers"], json!(["apple"]));
    assert_eq!(audit["issues"].as_array().unwrap().len(), 8);
    assert_eq!(live(&sample("Safe"), "scan", &[], 0), json!([]));
}

#[test]
#[ignore = "requires local Apple image"]
fn cross_file_evidence_is_local_private_and_stable() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let source = root.join("App.swift");
    let body = "UserDefaults.standard.set(PRIVATE_VALUE, forKey: \"access_token\")\n";
    fs::write(&source, body).unwrap();
    fs::write(root.join("PrivacyInfo.xcprivacy"), "<plist><dict/></plist>").unwrap();
    let result = live(root, "scan", &[], 1);
    assert_eq!(result[1]["ruleId"], "alchemi.apple.defaults-declaration");
    assert_eq!(result.as_array().unwrap().len(), 2);
    fs::write(&source, format!("// comment\n{body}")).unwrap();
    let moved = live(root, "scan", &[], 1);
    assert_eq!(moved[0]["id"], result[0]["id"]);
    assert_eq!(moved[0]["location"]["startLine"], 2);
    assert_eq!(
        fs::read_to_string(source).unwrap(),
        format!("// comment\n{body}")
    );
}

#[test]
#[ignore = "requires local Apple image"]
fn malformed_inputs_never_publish_partial_results() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    live(root, "scan", &[], 2);
    fs::write(root.join("App.swift"), "do { try load() } catch {}").unwrap();
    let info = root.join("Info.plist");
    for bad in [
        "PRIVATE_BROKEN",
        "<plist><array/></plist>",
        "<plist><dict/><dict/></plist>",
        "<plist><dict>text</dict></plist>",
        "<plist><dict><key>a</key><true>no</true></dict></plist>",
        "<!DOCTYPE plist [<!ENTITY x 'PRIVATE_TEXT'>]><plist><dict/></plist>",
        "<plist><dict><key>NSAppTransportSecurity</key><true/></dict></plist>",
        "<plist><dict><key>a</key><true/><key>a</key><false/></dict></plist>",
        "<plist><dict><unknown/></dict></plist>",
    ] {
        fs::write(&info, bad).unwrap();
        live(root, "scan", &[], 2);
    }
    fs::write(&info, b"bplist00PRIVATE_TRUNCATED").unwrap();
    live(root, "scan", &[], 2);
    fs::remove_file(info).unwrap();
    fs::write(root.join("Bad.swift"), "func broken( { PRIVATE_BROKEN").unwrap();
    live(root, "scan", &[], 2);
}

#[test]
#[ignore = "requires local Apple image"]
fn binary_plists_and_privacy_collection_fields() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let info = root.join("Info.plist");
    fs::write(
        &info,
        include_bytes!("../../../fixtures/apple-binary/Info.plist"),
    )
    .unwrap();
    assert_eq!(
        live(root, "scan", &[], 1)[0]["ruleId"],
        "alchemi.apple.arbitrary-loads"
    );
    fs::remove_file(info).unwrap();
    let manifest = root.join("PrivacyInfo.xcprivacy");
    let complete = r#"<plist><dict>
    <key>NSPrivacyCollectedDataTypes</key><array><dict>
    <key>NSPrivacyCollectedDataType</key><string>NSPrivacyCollectedDataTypeName</string>
    <key>NSPrivacyCollectedDataTypeLinked</key><false/>
    <key>NSPrivacyCollectedDataTypeTracking</key><false/>
    <key>NSPrivacyCollectedDataTypePurposes</key><array><string>NSPrivacyCollectedDataTypePurposeAppFunctionality</string></array>
    </dict></array></dict></plist>"#;
    fs::write(
        &manifest,
        complete
            .replace(
                "<string>NSPrivacyCollectedDataTypeName</string>",
                "<string/>",
            )
            .replace(
                "<array><string>NSPrivacyCollectedDataTypePurposeAppFunctionality</string></array>",
                "<false/>",
            ),
    )
    .unwrap();
    live(root, "scan", &[], 2);
    fs::write(&manifest, complete).unwrap();
    assert_eq!(live(root, "scan", &[], 0), json!([]));
    fs::write(
        &manifest,
        complete.replace("<key>NSPrivacyCollectedDataTypeLinked</key><false/>", ""),
    )
    .unwrap();
    assert_eq!(
        live(root, "scan", &[], 1)[0]["ruleId"],
        "alchemi.apple.collection-details"
    );
}
