use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn run(root: &Path, op: &str, image: &str, args: &[&str], code: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg(op)
        .arg(root)
        .arg("--sandbox-image")
        .arg(std::env::var(image).unwrap())
        .arg("--docker-socket")
        .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap())
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    text
}

const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const REPORT: &str = include_str!("../../../fixtures/reports/price.sarif");

#[test]
#[ignore = "uses the pinned Node image"]
fn a_review_reaches_the_missed_boundary_and_verified_patch_closes_the_gap() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for file in ["src/price.mjs", "test/price.test.mjs", "alchemi.audit.json"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::copy(fixture("review-pricing").join(file), root.join(file)).unwrap();
    }
    let report = fixture("reports/price.sarif");
    let inputs = ["--sarif-report", report.to_str().unwrap()];
    let audit: Value = serde_json::from_str(&run(
        root,
        "audit",
        NODE,
        &[&inputs[..], &["--format", "json"]].concat(),
        0,
    ))
    .unwrap();
    let args = [
        &inputs[..],
        &[
            "--limit",
            "1",
            "--review-id",
            audit["reviewInputs"]["id"].as_str().unwrap(),
            "--snapshot",
            audit["snapshotId"].as_str().unwrap(),
        ],
    ]
    .concat();
    let ordinary: Value = serde_json::from_str(&run(
        root,
        "challenge",
        NODE,
        &["--limit", "1", "--format", "json"],
        0,
    ))
    .unwrap();
    assert_eq!(ordinary["trials"][0]["line"], 2);
    assert!(ordinary.get("review").is_none());
    let r: Value = serde_json::from_str(&run(
        root,
        "challenge",
        NODE,
        &[&args[..], &["--format", "json"]].concat(),
        1,
    ))
    .unwrap();
    assert_eq!(r["trials"][0]["line"], 4);
    assert_eq!(r["trials"][0]["witnesses"], json!(["BULK case 1"]));
    assert_eq!(r["review"]["targets"][0]["trials"], json!([0]));
    let patch = run(
        root,
        "strengthen",
        NODE,
        &[&args[..], &["--format", "patch"]].concat(),
        0,
    );
    assert!(patch.starts_with("diff --git a/alchemi_"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    fs::write(root.join("test.patch"), patch).unwrap();
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(["apply", "test.patch"])
            .status()
            .unwrap()
            .success()
    );
    let replay: Value = serde_json::from_str(&run(
        root,
        "challenge",
        NODE,
        &[&inputs[..], &["--limit", "1", "--format", "json"]].concat(),
        0,
    ))
    .unwrap();
    assert_eq!(replay["review"], r["review"]);
    assert_eq!(replay["trials"][0]["id"], r["trials"][0]["id"]);
    assert_eq!(replay["summary"]["detected"], 1);
    assert_ne!(r["snapshotId"], replay["snapshotId"]);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn untested_ranges_cannot_disappear_or_release_a_patch() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input.sarif");
    let root = fixture("review-pricing");
    let args = ["--limit", "1", "--sarif-report", path.to_str().unwrap()];
    let mut report: Value = serde_json::from_str(REPORT).unwrap();
    let mut extra = report["runs"][0]["results"][0].clone();
    extra["message"]["text"] = json!("PRIVATE_NOTE");
    extra["locations"][0]["physicalLocation"]["region"]["startLine"] = json!(2);
    report["runs"][0]["results"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    fs::write(&path, report.to_string()).unwrap();
    let challenge = || -> Value {
        serde_json::from_str(&run(
            &root,
            "challenge",
            NODE,
            &[&args[..], &["--format", "json"]].concat(),
            2,
        ))
        .unwrap()
    };
    let r = challenge();
    assert_eq!(r["summary"]["detected"], 1);
    assert_eq!(r["review"]["targets"][1]["available"], 1);
    assert_eq!(r["review"]["targets"][1]["trials"], json!([]));
    report["runs"][0]["results"][1]["locations"][0]["physicalLocation"]["region"]["startLine"] =
        json!(1);
    fs::write(&path, report.to_string()).unwrap();
    let r = challenge();
    assert_eq!(r["summary"]["confirmedGaps"], 1);
    assert_eq!(r["review"]["targets"][0]["available"], 0);
    assert_eq!(r["verdict"], "incomplete");
    assert!(
        run(
            &root,
            "strengthen",
            NODE,
            &[&args[..], &["--format", "patch"]].concat(),
            2
        )
        .is_empty()
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn python_tests_retain_their_identity_on_reviewed_dependency_lines() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input.sarif");
    fs::write(
        &path,
        REPORT
            .replace("src/price.mjs", "library/rates.py")
            .replace("\"startLine\": 4", "\"startLine\": 1, \"endLine\": 2"),
    )
    .unwrap();
    let r: Value = serde_json::from_str(&run(
        &fixture("python-library"),
        "challenge",
        "ALCHEMI_PYTHON_IMAGE",
        &["--sarif-report", path.to_str().unwrap(), "--format", "json"],
        1,
    ))
    .unwrap();
    assert_eq!(r["review"]["targets"][0]["endLine"], 2);
    assert_eq!(r["trials"][0]["line"], 2);
    assert_eq!(r["trials"][0]["witnesses"], json!(["LOAN case 1"]));
    assert_eq!(
        r["baseline"][0]["suiteId"],
        r["trials"][0]["runs"][1]["suiteId"]
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn changes_outside_review_locations_prevent_strict_trials_and_patch_output() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for file in ["src/price.mjs", "test/price.test.mjs", "alchemi.audit.json"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::copy(fixture("review-pricing").join(file), root.join(file)).unwrap();
    }
    let report = fixture("reports/price-hashed.sarif");
    let inputs = [
        "--sarif-report",
        report.to_str().unwrap(),
        "--sarif-integrity",
        "web",
        "--limit",
        "1",
        "--format",
    ];
    let file = root.join("test/price.test.mjs");
    let mut original = fs::read(&file).unwrap();
    original.push(b'\n');
    fs::write(file, original).unwrap();
    for (op, format) in [("challenge", "json"), ("strengthen", "patch")] {
        assert!(run(root, op, NODE, &[&inputs[..], &[format]].concat(), 2).is_empty());
    }
}
