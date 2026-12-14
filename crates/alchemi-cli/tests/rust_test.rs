use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn clean(exe: &str) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

fn git(root: &Path, args: &[&str]) -> String {
    let result = clean("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout).unwrap().trim().into()
}

fn fixture(code: &str) -> (TempDir, String) {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("tests")).unwrap();
    fs::create_dir(root.join(".cargo")).unwrap();
    for (file, text) in [
        (
            "Cargo.toml",
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'",
        ),
        (
            "Cargo.lock",
            "version=4\n[[package]]\nname='fixture'\nversion='0.1.0'",
        ),
        ("src/lib.rs", code),
        (
            "tests/public.rs",
            "#[test] fn private_case(){assert_eq!(2+2,4);}",
        ),
        (".cargo/config.toml", "[build]\nrustc='PRIVATE_TRAP'"),
        ("PRIVATE_DATA.txt", "PRIVATE_DATA"),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    (dir, head)
}

fn invoke(root: &Path, head: &str, args: &[&str], live: bool, code: i32) -> Value {
    let mut cmd = clean(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("rust-test")
        .arg(root)
        .args(["--head", head])
        .args(args);
    if live {
        cmd.arg("--sandbox-image")
            .arg(std::env::var("ALCHEMI_RUST_IMAGE").unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    } else {
        cmd.args([
            "--plan",
            "--sandbox-image",
            &format!("sha256:{}", "b".repeat(64)),
        ]);
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for raw in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(raw);
        assert!(!text.contains("PRIVATE_") && !text.contains("private_case"));
    }
    if !live && code == 2 {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

const UNIT: &[&str] = &["--standalone", "src/lib.rs"];
const PACKAGE: &[&str] = &["--package", "fixture"];

#[test]
fn rust_test_plan_uses_only_regular_committed_sources_and_binds_the_policy() {
    let (dir, head) = fixture("compile_error!(\"PRIVATE_DATA\");");
    let root = dir.path();
    let plan = |args: &[&str]| invoke(root, &head, args, false, 0);
    let single = plan(UNIT);
    assert_eq!(single["behavior"], "unverified");
    assert_eq!(single["inputs"], serde_json::json!(["src/lib.rs"]));
    assert_eq!(single["attempts"], serde_json::json!([]));
    let full = plan(PACKAGE);
    assert_eq!(
        full["inputs"],
        serde_json::json!(["Cargo.lock", "Cargo.toml", "src/lib.rs", "tests/public.rs"])
    );
    assert_ne!(single["snapshotId"], full["snapshotId"]);
    assert_ne!(
        single["snapshotId"],
        plan(&["--standalone", "src/lib.rs", "--min-tests", "2"])["snapshotId"]
    );
    fs::write(root.join("src/lib.rs"), "different").unwrap();
    fs::remove_file(root.join("Cargo.lock")).unwrap();
    assert_eq!(full, plan(PACKAGE));
    for bad in [
        &["--standalone", "../bad.rs"][..],
        &["--standalone", ".hidden.rs"],
        &["--standalone", "missing.rs"],
        &["--package", "*"],
        &["--package", "fixture", "--min-tests", "0"],
        &["--standalone", "src/lib.rs", "--package", "fixture"],
        &["--package", "fixture", "--snapshot", "wrong"],
    ] {
        invoke(root, &head, bad, false, 2);
    }
    invoke(root, "HEAD", UNIT, false, 2);
    git(root, &["add", "-u"]);
    git(root, &["commit", "-qm", "no lock"]);
    invoke(root, &git(root, &["rev-parse", "HEAD"]), PACKAGE, false, 2);
}

#[cfg(unix)]
#[test]
fn rust_test_rejects_linked_inputs_in_both_modes() {
    let (dir, _) = fixture("");
    let root = dir.path();
    fs::remove_file(root.join("src/lib.rs")).unwrap();
    std::os::unix::fs::symlink("../tests/public.rs", root.join("src/lib.rs")).unwrap();
    git(root, &["add", "-u"]);
    git(root, &["commit", "-qm", "linked"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    for flags in [UNIT, PACKAGE] {
        invoke(root, &head, flags, false, 2);
    }
}

#[test]
#[ignore = "runs offline Rust compiler and test harnesses in Docker"]
fn rust_test_runs_standalone_and_locked_package_twice_without_leaking_prose() {
    let (dir, head) =
        fixture("#[test] #[should_panic] fn private_case(){panic!(\"PRIVATE_DATA\")}");
    let root = dir.path();
    fs::write(root.join("src/lib.rs"), "broken").unwrap();
    for (args, count) in [(UNIT, 1), (PACKAGE, 2)] {
        let r = invoke(root, &head, args, true, 0);
        assert_eq!(r["behavior"], "passed");
        let attempts = r["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0], attempts[1]);
        assert_eq!(attempts[0]["passed"], count);
    }
    let low = invoke(
        root,
        &head,
        &["--package", "fixture", "--min-tests", "3"],
        true,
        2,
    );
    assert_eq!(low["reason"], "insufficientTests");
    assert!(!root.join("target").exists());
    let (broken, sha) = fixture("#[test] fn private_case(){assert_eq!(2,3)}");
    let report = invoke(broken.path(), &sha, PACKAGE, true, 1);
    assert_eq!(report["reason"], "testFailure");
    assert_eq!(report["attempts"][0]["passed"], 1);
    assert_eq!(report["attempts"][0]["failed"], 1);
    assert!(report["attempts"][0].get("signature").is_none());
}

#[test]
#[ignore = "runs negative controls in Docker"]
fn rust_test_refuses_ignored_empty_unbuildable_and_falsely_successful_suites() {
    for (code, exit, reason) in [
        (
            "#[test] fn private_case(){panic!(\"PRIVATE_FAILURE\")}",
            1,
            "testFailure",
        ),
        ("#[test] #[ignore] fn private_case(){}", 2, "ignoredTests"),
        ("fn unrelated(){}", 2, "insufficientTests"),
        ("compile_error!(\"PRIVATE_ERROR\");", 2, "buildUnavailable"),
        (
            "#[test] fn private_case(){ std::process::exit(0); }",
            2,
            "executionUnavailable",
        ),
    ] {
        let (dir, head) = fixture(code);
        let r = invoke(dir.path(), &head, UNIT, true, exit);
        assert_eq!(r["reason"], reason);
        assert_eq!(r["attempts"].as_array().unwrap().len(), 2);
    }
}
