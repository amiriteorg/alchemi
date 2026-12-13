use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

const IMPORTS: &[&str] = &[
    "--swiftlint-report",
    "Reports/swiftlint.json",
    "--osv-report",
    "Reports/osv.json",
];
fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/swift-sample")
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

#[test]
fn swift_diagnostics_are_precise_and_omit_free_text() {
    let dir = sample();
    let report = run(
        &dir,
        "scan",
        &[IMPORTS, &["--report-version", "2"]].concat(),
        1,
    );
    let rows = report["findings"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (row, (rule, line, severity)) in rows.iter().zip([
        ("osv.TEST-SWIFT-1", 1, "medium"),
        ("swiftlint.force_cast", 2, "high"),
        ("swiftlint.force_unwrapping", 6, "medium"),
        ("swiftlint.force_try", 10, "high"),
    ]) {
        assert_eq!(row["platform"], "apple");
        assert_eq!(row["ruleId"], rule);
        assert_eq!(row["location"]["startLine"], line);
        assert_eq!(row["severity"], severity);
        assert!(row.get("patch").is_none());
    }
    let sarif = run(
        &dir,
        "scan",
        &[IMPORTS, &["--format", "sarif", "--report-version", "2"]].concat(),
        1,
    );
    assert_eq!(
        sarif["runs"][0]["results"][1]["partialFingerprints"]["alchemi/v1"],
        rows[1]["id"]
    );
    let audit = run(&dir, "audit", &[IMPORTS, &["--format", "json"]].concat(), 1);
    assert_eq!(audit["externalAnalyzers"], json!(["swiftlint", "osv"]));
    assert_eq!(audit["issues"].as_array().unwrap().len(), 4);
    run(
        &dir,
        "scan",
        &[IMPORTS, &["--format", "sarif", "--include-source-hashes"]].concat(),
        2,
    );
}

#[test]
fn lint_requires_real_swift_locations_and_stable_ids() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let args = &["--swiftlint-report", "lint.json"];
    let file = root.join("App.swift");
    fs::write(&file, "value!\n").unwrap();
    let lint = root.join("lint.json");
    let valid = json!({"file":"App.swift","line":1,"character":6,"rule_id":"force_unwrapping","severity":"Warning"});
    fs::write(&lint, json!([valid]).to_string()).unwrap();
    let first = run(root, "scan", args, 1);
    for (key, bad) in [
        ("file", json!("../App.swift")),
        ("file", json!("lint.json")),
        ("file", json!("missing.swift")),
        ("line", json!(0)),
        ("line", json!(2)),
        ("character", json!(0)),
        ("character", json!(90)),
        ("severity", json!("PRIVATE_UNKNOWN")),
        ("rule_id", json!("bad PRIVATE_VALUE")),
    ] {
        let mut row = valid.clone();
        row[key] = bad;
        fs::write(&lint, json!([valid, row]).to_string()).unwrap();
        run(root, "scan", args, 2);
    }
    fs::write(&file, "// shifted\nvalue!\n").unwrap();
    let mut shifted = valid.clone();
    shifted["line"] = json!(2);
    shifted["file"] = json!(file.canonicalize().unwrap());
    fs::write(&lint, json!([shifted]).to_string()).unwrap();
    assert_eq!(run(root, "scan", args, 1)[0]["id"], first[0]["id"]);
    fs::write(&lint, "[]").unwrap();
    assert_eq!(run(root, "scan", args, 0), json!([]));
}

#[test]
fn swift_osv_must_match_local_pins_even_for_a_clean_package() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("Package.resolved");
    let original = fs::read_to_string(sample().join("Package.resolved")).unwrap();
    let mut input: Value =
        serde_json::from_str(&fs::read_to_string(sample().join("Reports/osv.json")).unwrap())
            .unwrap();
    let args = &["--osv-report", "osv.json"];
    for code in [1, 0] {
        if code == 0 {
            input["results"][0]["packages"][0]["vulnerabilities"] = json!([]);
        }
        fs::write(root.join("osv.json"), input.to_string()).unwrap();
        for version in [2, 3] {
            let mut lock: Value = serde_json::from_str(&original).unwrap();
            lock["version"] = json!(version);
            fs::write(&manifest, lock.to_string()).unwrap();
            run(root, "scan", args, code);
        }
        for invalid in [
            original.replace("1.0.0", "1.0.1"),
            original.replace("example/sample", "example/other"),
            original.replace("remoteSourceControl", "localSourceControl"),
            "{}".into(),
        ] {
            fs::write(&manifest, invalid).unwrap();
            run(root, "scan", args, 2);
        }
        fs::remove_file(&manifest).unwrap();
        run(root, "scan", args, 2);
    }
}

#[test]
#[ignore = "requires local Swift fixture image"]
fn real_swiftlint_and_osv_match_the_imports_and_pass_clean_controls() {
    let image = env::var("ALCHEMI_SWIFT_IMAGE").unwrap();
    let socket = env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let setup = &[
        "--analyzer-image",
        &image,
        "--analyzer-socket",
        &socket,
        "--run-analyzer",
        "swiftlint",
    ];
    let live = [setup.as_slice(), &["--run-analyzer", "osv"]].concat();
    let dir = sample();
    for (mode, extra) in [
        ("scan", ["--report-version", "2"]),
        ("audit", ["--format", "json"]),
    ] {
        assert_eq!(
            run(&dir, mode, &[&live[..], &extra].concat(), 1),
            run(&dir, mode, &[IMPORTS, &extra].concat(), 1)
        );
    }
    assert_eq!(run(&dir.join("Controls"), "scan", setup, 0), json!([]));
    run(&dir, "scan", &[setup.as_slice(), IMPORTS].concat(), 2);
    let empty = tempdir().unwrap();
    run(empty.path(), "scan", setup, 2);
    fs::write(
        empty.path().join(".swiftlint.yml"),
        "disabled_rules: [force_cast]",
    )
    .unwrap();
    fs::write(
        empty.path().join("App.swift"),
        "let text = input as! String\n",
    )
    .unwrap();
    assert_eq!(
        run(empty.path(), "scan", setup, 1)[0]["ruleId"],
        "swiftlint.force_cast"
    );
    fs::write(
        empty.path().join("App.swift"),
        "// swiftlint:disable force_cast\nlet text = input as! String\n",
    )
    .unwrap();
    run(empty.path(), "scan", setup, 2);
    fs::write(
        empty.path().join("App.swift"),
        "let text = input as? String\n",
    )
    .unwrap();
    let lock = fs::read_to_string(dir.join("Package.resolved")).unwrap();
    fs::write(
        empty.path().join("Package.resolved"),
        lock.replace("1.0.0", "1.1.0"),
    )
    .unwrap();
    assert_eq!(run(empty.path(), "scan", &live, 0), json!([]));
    let mixed = lock.replace("example/sample.git", "Example/Sample.git");
    let path = empty.path().join("Package.resolved");
    fs::write(&path, &mixed).unwrap();
    let matches = run(empty.path(), "scan", &live, 1);
    assert_eq!(matches[0]["ruleId"], "osv.TEST-SWIFT-1");
    assert_eq!(fs::read_to_string(path).unwrap(), mixed);
    fs::write(empty.path().join("Podfile.lock"), "PODS: []").unwrap();
    run(empty.path(), "scan", &live, 2);
}

#[test]
fn rejects_partial_invalid_and_ambiguous_pin_records() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let original: Value =
        serde_json::from_str(&fs::read_to_string(sample().join("Package.resolved")).unwrap())
            .unwrap();
    let input: Value =
        serde_json::from_str(&fs::read_to_string(sample().join("Reports/osv.json")).unwrap())
            .unwrap();
    let args = &["--osv-report", "osv.json"];
    fs::write(root.join("Package.resolved"), original.to_string()).unwrap();
    for invalid in [
        json!([]),
        json!([
            input["results"][0]["packages"][0],
            input["results"][0]["packages"][0]
        ]),
        json!([{"package":{"name":"github.com/example/sample","version":"1.0.0","ecosystem":"npm"}}]),
    ] {
        let mut bad = input.clone();
        bad["results"][0]["packages"] = invalid;
        fs::write(root.join("osv.json"), bad.to_string()).unwrap();
        run(root, "scan", args, 2);
    }
    fs::write(root.join("osv.json"), input.to_string()).unwrap();
    let mut duplicate = original.clone();
    duplicate["pins"] = json!([original["pins"][0], original["pins"][0]]);
    fs::write(root.join("Package.resolved"), duplicate.to_string()).unwrap();
    run(root, "scan", args, 2);
}
