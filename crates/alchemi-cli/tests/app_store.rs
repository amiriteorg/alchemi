#![cfg(any(target_os = "linux", target_os = "macos"))]

use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixtures() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new("/usr/bin/python3")
        .args([
            "-I",
            "-S",
            "-B",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/app-store/generate.py"
            ),
        ])
        .arg(dir.path().join("samples"))
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn check(root: &Path, file: &str, flags: &[&str], code: i32) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("app-store-check")
        .arg(root.join(file))
        .args(flags)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{file} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for raw in [&out.stdout, &out.stderr] {
        let data = String::from_utf8_lossy(raw);
        assert!(!data.contains("PRIVATE") && !data.contains(root.to_str().unwrap()));
    }
    if code == 2 {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

fn rules(report: &Value) -> Vec<&str> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert_eq!(f["platform"], "apple");
            assert!(f.get("patch").is_none());
            f["ruleId"]
                .as_str()
                .unwrap()
                .strip_prefix("alchemi.app-store.")
                .unwrap()
        })
        .collect()
}

#[test]
fn app_and_archive_agree_and_never_claim_signature_validity() {
    let dir = fixtures();
    let root = dir.path().join("samples");
    let missing = check(&root, "Missing.app", &[], 1);
    assert_eq!(missing, check(&root, "Missing.ipa", &[], 1));
    assert_eq!(missing["signature"], "unsigned");
    assert_eq!(missing["detectedUsage"][0], "camera");
    assert_eq!(missing["detectedApis"][0], "user-defaults");
    assert_eq!(
        rules(&missing),
        ["missing-manifest", "unsigned", "usage-camera"]
    );
    let control = check(&root, "Control.ipa", &[], 0);
    assert_eq!(control, check(&root, "Control.app", &[], 0));
    assert_eq!(control["signatureVerified"], false);
    assert_eq!(control["signature"], "embedded");
    assert!(rules(&control).is_empty());
    let seeded = check(&root, "Seeded.ipa", &[], 1);
    assert_eq!(
        rules(&seeded),
        [
            "arbitrary-loads",
            "debug",
            "identifier",
            "usage-camera",
            "api-user-defaults",
            "missing-reasons",
            "tracking-domains"
        ]
    );
    let sarif = check(&root, "Seeded.app", &["--format", "sarif"], 1);
    let run = &sarif["runs"][0];
    assert_eq!(run["properties"]["snapshotId"], seeded["snapshotId"]);
    assert_eq!(run["results"].as_array().unwrap().len(), 7);
    assert_eq!(
        run["results"][0]["partialFingerprints"]["alchemi/v1"],
        seeded["findings"][0]["id"]
    );
    assert!(run.get("artifacts").is_none());
}

#[test]
fn operator_policy_is_additive_and_bound_to_the_snapshot() {
    let dir = fixtures();
    let root = dir.path().join("samples");
    let control = check(&root, "Control.app", &[], 0);
    let report = check(
        &root,
        "Control.app",
        &[
            "--require-usage",
            "location-always",
            "--require-api",
            "disk-space",
            "--require-api",
            "user-defaults",
        ],
        1,
    );
    assert_ne!(control["snapshotId"], report["snapshotId"]);
    assert_eq!(
        rules(&report),
        ["usage-location", "usage-location-always", "api-disk-space"]
    );
    assert_eq!(
        report,
        check(
            &root,
            "Control.ipa",
            &[
                "--require-api",
                "user-defaults",
                "--require-api",
                "disk-space",
                "--require-usage",
                "location-always"
            ],
            1
        )
    );
    assert_ne!(
        control["snapshotId"],
        check(&root, "Control.app", &["--require-manifest"], 0)["snapshotId"]
    );
}

#[test]
fn rejects_partial_inputs_and_does_not_extract_or_follow_links() {
    let dir = fixtures();
    let root = dir.path().join("samples");
    for name in [
        "Duplicate.ipa",
        "Ambiguous.ipa",
        "Traversal.ipa",
        "Escaped.app",
        "Simulator.app",
        "Truncated.app",
    ] {
        check(&root, name, &[], 2);
    }
    assert!(!dir.path().join("escape").exists());
    let info = root.join("Control.app/Info.plist");
    fs::write(
        &info,
        b"<plist><dict><key>PRIVATE</key><true/><key>PRIVATE</key><true/></dict></plist>",
    )
    .unwrap();
    check(&root, "Control.app", &[], 2);
    fs::remove_file(&info).unwrap();
    std::os::unix::fs::symlink(root.join("Missing.app/Info.plist"), info).unwrap();
    check(&root, "Control.app", &[], 2);
}

#[test]
fn more_capabilities_are_checked_independently() {
    let dir = fixtures();
    let root = dir.path().join("samples");
    let report = check(&root, "More.app", &[], 1);
    assert_eq!(report["detectedApis"].as_array().unwrap().len(), 5);
    assert_eq!(report["detectedUsage"].as_array().unwrap().len(), 5);
    assert_eq!(
        rules(&report),
        [
            "unsigned",
            "usage-camera",
            "usage-location",
            "usage-location-always",
            "usage-tracking",
            "api-active-keyboards",
            "api-disk-space",
            "api-file-timestamp",
            "api-system-boot-time"
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a trusted local iPhoneOS SDK with Clang"]
fn compiled_device_markers_match_the_packaged_metadata() {
    // Only compile this fixed source. Never execute, install or sign the result.
    let dir = fixtures();
    let root = dir.path().join("samples");
    let source = dir.path().join("Probe.m");
    fs::write(&source, r#"
#import <AVFoundation/AVFoundation.h>
int main(void) {
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {}];
    [[NSUserDefaults standardUserDefaults] setBool:YES forKey:@"PRIVATE_KEY"];
    return 0;
}
"#).unwrap();
    let binary = root.join("Missing.app/Probe");
    fs::remove_file(&binary).unwrap();
    let status = Command::new("/usr/bin/xcrun")
        .current_dir(dir.path())
        .args([
            "--sdk",
            "iphoneos",
            "clang",
            "-arch",
            "arm64",
            "-miphoneos-version-min=17.0",
            "-fobjc-arc",
            "-framework",
            "AVFoundation",
            "-framework",
            "Foundation",
            "-o",
        ])
        .arg(&binary)
        .arg(source)
        .status()
        .unwrap();
    assert!(status.success());
    fs::copy(&binary, root.join("Control.app/Probe")).unwrap();
    assert_eq!(
        rules(&check(&root, "Missing.app", &[], 1)),
        ["missing-manifest", "unsigned", "usage-camera"]
    );
    assert_eq!(rules(&check(&root, "Control.app", &[], 1)), ["unsigned"]);
}
