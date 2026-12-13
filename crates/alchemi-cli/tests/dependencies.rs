use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{TempDir, tempdir};

fn fixture(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(file)
}
fn data(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn export() -> Value {
    data(&fixture("reports/snyk-npm.json"))
}
fn clean() -> Value {
    json!({"ok":true,"packageManager":"npm","targetFile":"package-lock.json","dependencyCount":3,"vulnerabilities":[]})
}
fn copy(root: &Path) {
    fs::create_dir_all(root).unwrap();
    for file in ["package.json", "package-lock.json"] {
        fs::copy(fixture(&format!("dependency-demo/{file}")), root.join(file)).unwrap();
    }
}
fn project() -> TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    copy(root);
    for file in ["src/receipt.mjs", "alchemi.audit.json"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::copy(fixture(&format!("dependency-demo/{file}")), root.join(file)).unwrap();
    }
    dir
}

fn run(root: &Path, op: &str, report: &Value, flags: &[&str], code: i32) -> Value {
    let temp = tempdir().unwrap();
    let file = temp.path().join("export.json");
    fs::write(&file, report.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op)
        .arg(root)
        .arg(if report.get("results").is_some() {
            "--osv-report"
        } else {
            "--snyk-report"
        })
        .arg(file)
        .args(flags);
    if !flags.contains(&"--format") {
        cmd.args(["--format", "json"]);
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    if !err.is_empty() && code == 2 {
        assert!(text.is_empty(), "{text}");
        return Value::Null;
    }
    serde_json::from_str(&text).unwrap()
}

#[test]
fn groups_paths_once_preserves_introducers_and_exports_file_level_sarif() {
    let root = fixture("dependency-demo");
    let mut input = export();
    let paths = input["vulnerabilities"].as_array_mut().unwrap();
    paths.push(paths[0].clone());
    let scan = run(&root, "scan", &input, &[], 1);
    assert_eq!(scan, run(&root, "scan", &export(), &[], 1));
    assert_eq!(scan.as_array().unwrap().len(), 2);
    assert_eq!(
        scan[1]["dependency"],
        json!({"package":"@demo/round","version":"1.0.0","severity":"high","paths":2,"via":["@demo/cart@2.1.0","@demo/printer@3.0.0"],"fixedIn":["1.0.1"]})
    );
    let sarif = run(&root, "scan", &input, &["--format", "sarif"], 1);
    let issue = &sarif["runs"][0]["results"][1];
    assert_eq!(issue["ruleId"], "snyk.TEST-NPM-ROUND-01");
    assert_eq!(
        issue["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "package-lock.json"
    );
    assert!(issue["message"]["text"].as_str().unwrap().contains("1.0.1"));
    let audit = run(&root, "audit", &input, &[], 1);
    assert_eq!(audit["summary"]["unverified"], 1);
    assert_eq!(audit["summary"]["blockers"], 1);
    assert_eq!(
        audit["snykInputs"]["projects"][0],
        json!({"advisories":2,"paths":3,"lockfile":"package-lock.json","reportedDependencies":3})
    );
    assert!(audit.get("reviewInputs").is_none());
}

#[test]
fn requires_nearest_copy_declared_edge_and_consistent_manifest() {
    let dir = project();
    let root = dir.path();
    let file = root.join("package-lock.json");
    let original = data(&file);
    let mut lock = original.clone();
    lock["lockfileVersion"] = json!(2);
    let shadow = "node_modules/@demo/cart/node_modules/@demo/round";
    lock["packages"][shadow] = json!({"version":"2.0.0"});
    fs::write(&file, lock.to_string()).unwrap();
    assert!(run(root, "scan", &export(), &[], 2).is_null());
    let mut split = export();
    split["vulnerabilities"][0]["from"][2] = json!("@demo/round@2.0.0");
    split["vulnerabilities"][0]["version"] = json!("2.0.0");
    assert!(run(root, "scan", &split, &[], 2).is_null());
    lock["packages"]["node_modules/@demo/cart"]["dependencies"]["@demo/round"] = json!("2.0.0");
    fs::write(&file, lock.to_string()).unwrap();
    assert_eq!(
        run(root, "scan", &split, &[], 1).as_array().unwrap().len(),
        3
    );
    for (field, value) in [
        ("node_modules/@demo/cart", json!({"version":"2.1.0"})),
        (
            "node_modules/@demo/round",
            json!({"version":"1.0.0","link":true}),
        ),
        ("", json!({})),
    ] {
        let mut lock = original.clone();
        lock["packages"][field] = value;
        fs::write(&file, lock.to_string()).unwrap();
        assert!(run(root, "scan", &export(), &[], 2).is_null());
    }
    assert!(run(root, "scan", &clean(), &[], 2).is_null());
    fs::write(
        &file,
        original
            .to_string()
            .replacen("\"packages\":", "\"packages\":{},\"packages\":", 1),
    )
    .unwrap();
    assert!(run(root, "scan", &clean(), &[], 2).is_null());
}

#[test]
fn incomplete_or_inconsistent_reports_never_publish_partial_results() {
    let root = fixture("dependency-demo");
    for (pointer, value) in [
        ("/uniqueCount", json!(0)),
        ("/ok", json!(true)),
        ("/packageManager", json!("yarn")),
        ("/vulnerabilities/0/from/0", json!("wrong@1.0.0")),
        ("/vulnerabilities/0/severity", json!("low")),
        ("/vulnerabilities/2/packageName", json!("other")),
        ("/vulnerabilities/2/fixedIn", json!(["PRIVATE_TEXT"])),
        ("/targetFile", json!("../PRIVATE_PATH/package.json")),
    ] {
        let mut bad = export();
        *bad.pointer_mut(pointer).unwrap() = value;
        assert!(run(&root, "audit", &bad, &[], 2).is_null());
    }
    for (key, value) in [
        ("error", json!("PRIVATE_ERROR")),
        ("errors", json!([{}])),
        ("severityThreshold", json!("high")),
        ("dependencyCount", json!(0)),
    ] {
        let mut bad = clean();
        bad[key] = value;
        assert!(run(&root, "scan", &bad, &[], 2).is_null());
    }
    for bad in [
        json!([]),
        json!([export(), clean()]),
        json!({"results":[],"error":"PRIVATE_ERROR"}),
        json!({"results":[{"source":{"path":"package.json"},"errors":["PRIVATE_ERROR"],"packages":[]}]}),
        json!({"results":[{"source":{"path":"package.json"},"packages":[{"package":{"name":"x","version":"0.0.0"},"error":{}}]}]}),
    ] {
        assert!(run(&root, "scan", &bad, &[], 2).is_null());
    }
}

#[test]
fn clean_imports_check_inventory_and_pin_exact_bytes_separately_from_behavior() {
    let dir = project();
    let root = dir.path();
    copy(&root.join("other"));
    let preview = run(root, "audit", &clean(), &[], 2);
    assert_eq!(preview["verdict"], "incomplete");
    assert_eq!(preview["snykInputs"]["lockfiles"], 2);
    assert_eq!(
        preview["snykInputs"]["unlisted"],
        json!(["other/package-lock.json"])
    );
    assert_eq!(preview["snykInputs"]["projects"][0]["paths"], 0);
    assert!(run(root, "audit", &clean(), &["--snyk-scope", "all"], 2).is_null());
    let mut nested = clean();
    nested["targetFile"] = json!("other/package.json");
    let both = json!([clean(), nested]);
    let all = run(root, "audit", &both, &["--snyk-scope", "all"], 2);
    assert_eq!(all["snykInputs"]["projects"].as_array().unwrap().len(), 2);
    let id = all["snykInputs"]["id"].as_str().unwrap();
    let pin = ["--snyk-scope", "all", "--snyk-id", id];
    assert_eq!(run(root, "scan", &both, &pin, 0), json!([]));
    assert!(run(root, "scan", &both, &["--snyk-id", id], 2).is_null());
    let mut changed = both.clone();
    changed[0]["summary"] = json!("PRIVATE_UPDATE");
    assert!(run(root, "scan", &changed, &pin, 2).is_null());
    let lock = root.join("other/package-lock.json");
    fs::write(&lock, format!("{}\n", fs::read_to_string(&lock).unwrap())).unwrap();
    assert!(run(root, "audit", &both, &pin, 2).is_null());
    let after = run(root, "audit", &both, &["--snyk-scope", "all"], 2);
    assert_ne!(after["snykInputs"]["id"], id);
    assert_eq!(after["snapshotId"], all["snapshotId"]);
    fs::write(root.join(".gitignore"), "other/\n").unwrap();
    assert!(run(root, "scan", &both, &[], 2).is_null());
    #[cfg(unix)]
    {
        fs::remove_file(root.join(".gitignore")).unwrap();
        fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(root.join("package-lock.json"), &lock).unwrap();
        assert!(run(root, "scan", &both, &[], 2).is_null());
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn behavior_passes_independently_of_dependency_priority() {
    let root = fixture("dependency-demo");
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    for (severity, code) in [("critical", 1), ("high", 1), ("medium", 0), ("low", 0)] {
        let mut report = export();
        for row in &mut report["vulnerabilities"].as_array_mut().unwrap()[..2] {
            row["severity"] = json!(severity);
        }
        let a = run(
            &root,
            "audit",
            &report,
            &["--sandbox-image", &image, "--docker-socket", &socket],
            code,
        );
        assert_eq!(a["summary"]["passed"], 1);
        assert_eq!(a["summary"]["blockers"], code);
    }
}
