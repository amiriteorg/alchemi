use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn copy(name: &str) -> TempDir {
    fn copy_tree(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let src = entry.unwrap().path();
            let dst = dst.join(src.file_name().unwrap());
            if src.is_dir() {
                copy_tree(&src, &dst);
            } else {
                fs::copy(src, dst).unwrap();
            }
        }
    }
    let dir = tempdir().unwrap();
    copy_tree(&fixture(name), dir.path());
    dir
}

fn repair(root: &Path, image: &str, patch: Option<&str>, args: &[&str], exit: i32) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("repair")
        .arg(root)
        .args(["--sandbox-image", image, "--docker-socket"])
        .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap_or("/tmp/no-alchemi-engine.sock".into()))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if patch.is_some() {
        cmd.args(["--patch", "-"]);
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(text) = patch {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(exit),
        "{} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    out
}

fn json_report(out: Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

fn diff(file: &str, from: &str, to: &str) -> String {
    format!("--- a/{file}\n+++ b/{file}\n@@ -2 +2 @@\n-{from}\n+{to}\n")
}

const SOURCE: &str = "  return subtotal > 50 ? 0 : 5;";
const CORRECT: &str = "  return subtotal >= 50 ? 0 : 5;";
const MODULE: &str = "src/postage.mjs";

#[test]
fn stale_snapshots_and_forbidden_targets_are_rejected_before_execution() {
    let root = fixture("audit-store");
    let image = format!("sha256:{}", "a".repeat(64));
    let out = repair(&root, &image, None, &["--snapshot", &"0".repeat(64)], 2);
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("stale"));
    for file in [
        "../outside.js",
        "test/cart.test.mjs",
        "src/auth.spec.js",
        "alchemi.audit.json",
        "package.json",
        ".alchemi.toml",
        "missing.js",
    ] {
        let out = repair(
            &root,
            &image,
            Some(&diff(file, SOURCE, "PRIVATE_INPUT")),
            &["--format", "patch"],
            2,
        );
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("PRIVATE_INPUT"));
    }
}

#[test]
fn missing_runner_cannot_release_an_unverified_patch() {
    let root = fixture("audit-store");
    let image = format!("sha256:{}", "0".repeat(64));
    let out = repair(
        &root,
        &image,
        Some(&diff(MODULE, SOURCE, CORRECT)),
        &["--format", "patch"],
        2,
    );
    assert!(out.stdout.is_empty());
    let result = json_report(repair(&root, &image, None, &["--format", "json"], 2));
    assert_eq!(result["verified"], false);
    assert_eq!(result["verdict"], "incomplete");
}

fn verify_git_patch(root: &Path, patch: &[u8]) {
    let mut child = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .args(["apply", "--check", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(patch).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn automatically_repairs_transitive_boundary_and_outputs_an_applicable_diff() {
    let dir = copy("audit-store");
    let root = dir.path();
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let before = fs::read(root.join(MODULE)).unwrap();
    let patch = repair(root, &image, None, &["--format", "patch"], 0).stdout;
    verify_git_patch(root, &patch);
    let text = String::from_utf8(patch).unwrap();
    assert!(text.contains(CORRECT));
    let proof = json_report(repair(root, &image, Some(&text), &["--format", "json"], 0));
    assert_eq!(proof["verified"], true);
    assert_eq!(proof["baseline"]["verdict"], "failed");
    assert_eq!(proof["attempts"][0]["candidate"]["verdict"], "passed");
    assert_eq!(proof["attempts"][0]["confirmation"]["verdict"], "passed");
    assert!(!proof.to_string().contains("return subtotal"));
    assert_eq!(before, fs::read(root.join(MODULE)).unwrap());
}

#[test]
#[ignore = "uses real npm stages and independent cases"]
fn project_tests_can_stay_green_while_a_proposed_fix_regresses_another_case() {
    let dir = copy("audit-store");
    let root = dir.path();
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let patch = diff(MODULE, SOURCE, "  return subtotal >= 49 ? 0 : 5;");
    let result = json_report(repair(root, &image, Some(&patch), &["--format", "json"], 1));
    assert_eq!(result["verified"], false);
    let trial = &result["attempts"][0];
    assert_eq!(trial["candidate"]["checks"]["test"], "passed");
    assert_eq!(trial["regressions"], json!(["POST-1 case 1"]));
    assert_eq!(trial["resolved"], json!(["POST-2 case 1"]));
    assert!(!result.to_string().contains("return subtotal"));
    assert!(
        repair(root, &image, Some(&patch), &["--format", "patch"], 1)
            .stdout
            .is_empty()
    );
}

#[test]
#[ignore = "runs real browser journeys on both sides of a two-file repair"]
fn browser_repair_requires_both_behavior_and_layout_to_pass() {
    let dir = copy("audit-browser");
    let root = dir.path();
    let image = std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap();
    let original = fs::read(root.join("checkout.mjs")).unwrap();
    let patch = repair(root, &image, None, &["--format", "patch"], 0).stdout;
    verify_git_patch(root, &patch);
    let patch = String::from_utf8(patch).unwrap();
    assert!(patch.contains("quantity.value") && patch.contains("style.css"));
    assert_eq!(original, fs::read(root.join("checkout.mjs")).unwrap());
}

#[test]
#[ignore = "uses the pinned Python runtime"]
fn submitted_python_repair_and_already_passing_project() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let image = std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap();
    let source = "def double(n):\n    return n * 3\n";
    fs::write(root.join("app.py"), source).unwrap();
    fs::write(root.join("alchemi.audit.json"),r#"{"version":1,"runtime":"python","requirements":[{"id":"DOUBLE","title":"Double","cases":[{"module":"app.py","export":"double","args":[3],"expect":6}]}]}"#).unwrap();
    let patch = diff("app.py", "    return n * 3", "    return n * 2");
    let result = json_report(repair(root, &image, Some(&patch), &["--format", "json"], 0));
    assert_eq!(result["verified"], true);
    assert_eq!(
        result["submissionId"],
        alchemi_core::fingerprint([patch.as_str()])
    );
    assert_eq!(fs::read_to_string(root.join("app.py")).unwrap(), source);
    fs::write(root.join("app.py"), source.replace("* 3", "* 2")).unwrap();
    assert!(
        repair(root, &image, None, &["--format", "patch"], 1)
            .stdout
            .is_empty()
    );
}
