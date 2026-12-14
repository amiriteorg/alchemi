use alchemi_core::strengthen::digest;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd.current_dir(root).args(args).output().unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(root: &Path) -> String {
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn setup() -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    for (path, text) in [
        ("test_example.py", "def test_sum(): assert 1+1==2"),
        ("private[0].txt", "original"),
        ("private0.txt", "untouched"),
        ("other.json", "{}"),
        ("helper.sh", "echo original"),
        ("build.sh", "#!/bin/sh\nexit 0\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["update-index", "--chmod=+x", "build.sh"]);
    let base = commit(root);
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("test-plan")
        .arg(root)
        .args(["--head", &base, "--focus", "test_example.py"])
        .output()
        .unwrap();
    let plan: Value = serde_json::from_slice(&out.stdout).unwrap();
    let report = json!({
        "version":1,"backend":"docker","image":format!("sha256:{}","1".repeat(64)),
        "diagnose":true,"snapshotId":plan["snapshotId"],"headCommit":base,
        "selectionId":"2".repeat(64),"status":"unverified","minTests":1,"framework":"pytest",
        "tests":[{
            "test":"test_example.py","status":"unverified","first":null,"second":null,
            "diagnostics":{"state":"incomplete","failures":{},"next":[]}
        }],
        "pythonPaths":["test_example.py"],
        "fixtures":{"private[0].txt":digest("original"),"other.json":digest("{}")},
        "shellSources":{"helper.sh":digest("echo original")},
        "imageTools":{"build.sh":digest("#!/bin/sh\nexit 0\n")}
    });
    (dir, report)
}

fn review(
    root: &Path,
    head: &str,
    raw: &str,
    sha: &str,
    private: bool,
    inside: bool,
    code: i32,
) -> Value {
    let file = tempfile::NamedTempFile::new_in(if inside { root } else { root.parent().unwrap() })
        .unwrap();
    fs::write(file.path(), raw).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("test-input-review")
        .arg(root)
        .args(["--head", head, "--report"])
        .arg(file.path())
        .args(["--report-sha256", sha]);
    if private {
        cmd.arg("--show-paths");
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if code == 2 {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("SECRET") && !text.contains(&digest("SECRET")));
    if !private {
        assert!(!text.contains("private") && !text.contains(".sh") && !text.contains("paths"));
    }
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["behavior"], "unverified");
    assert_eq!(value["verifiedPatch"], false);
    assert_eq!(value["matches"], code == 0);
    assert_eq!(value["reportSha256"], sha);
    assert_eq!(value["headCommit"], head);
    value
}

#[test]
fn compares_exact_committed_inputs_and_only_discloses_paths_on_request() {
    let (dir, report) = setup();
    let root = dir.path();
    let base = report["headCommit"].as_str().unwrap();
    let raw = report.to_string();
    let run =
        |head: &str, private, code| review(root, head, &raw, &digest(&raw), private, false, code);
    fs::write(root.join("private[0].txt"), "SECRET").unwrap();
    fs::remove_file(root.join("other.json")).unwrap();
    fs::write(root.join("helper.sh"), b"\x00bad").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["update-index", "--chmod=-x", "build.sh"]);
    let head = commit(root);
    fs::write(root.join("private[0].txt"), "original").unwrap();
    assert_eq!(run(base, false, 0)["imageTools"]["matched"], 1);
    let r = run(&head, false, 1);
    assert_eq!(r["baseCommit"], base);
    assert_eq!(
        r["fixtures"],
        json!({"matched":0,"missing":1,"changed":1,"invalid":0})
    );
    assert_eq!(r["shellSources"]["invalid"], 1);
    assert_eq!(r["imageTools"]["invalid"], 1);
    let details = run(&head, true, 1);
    let paths = details["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 4);
    assert!(
        paths.contains(&json!({"group":"fixtures","path":"private[0].txt","change":"changed"}))
    );
}

#[test]
fn rejects_stale_tampered_ambiguous_and_empty_pins() {
    let (dir, mut r) = setup();
    let base = r["headCommit"].as_str().unwrap().to_string();
    let root = dir.path();
    let raw = r.to_string();
    review(root, &base, &raw, &digest("different"), false, false, 2);
    review(root, &base, &raw, &digest(&raw), false, true, 2);
    review(root, "HEAD", &raw, &digest(&raw), false, false, 2);
    let reject = |text: &str| {
        review(root, &base, text, &digest(text), false, false, 2);
    };
    reject(&raw.replace("\"version\":1", "\"version\":1,\"version\":1"));
    for (key, bad) in [
        ("snapshotId", json!("3".repeat(64))),
        ("headCommit", json!("HEAD")),
        ("tests", json!([{"test":"test_missing.py"}])),
        ("fixtureProbe", json!({})),
        ("testReplay", json!({})),
        ("fixtures", json!({"other.json":digest("changed")})),
        (
            "shellSources",
            json!({"build.sh":digest("#!/bin/sh\nexit 0\n")}),
        ),
    ] {
        let mut invalid = r.clone();
        invalid[key] = bad;
        reject(&invalid.to_string());
    }
    for key in ["shellSources", "imageTools", "pythonPaths"] {
        r.as_object_mut().unwrap().remove(key);
    }
    let legacy = r.to_string();
    assert_eq!(
        review(root, &base, &legacy, &digest(&legacy), false, false, 0)["fixtures"]["matched"],
        2
    );
    r["fixtures"] = json!({});
    reject(&r.to_string());
}

#[cfg(unix)]
#[test]
fn rejects_links_and_invalid_scripts_even_with_executable_mode() {
    let (dir, r) = setup();
    let root = dir.path();
    fs::remove_file(root.join("helper.sh")).unwrap();
    std::os::unix::fs::symlink("other.json", root.join("helper.sh")).unwrap();
    fs::write(root.join("build.sh"), "not a shell script").unwrap();
    git(root, &["add", "."]);
    git(root, &["update-index", "--chmod=+x", "build.sh"]);
    let head = commit(root);
    let raw = r.to_string();
    let out = review(root, &head, &raw, &digest(&raw), false, false, 1);
    assert_eq!(out["shellSources"]["invalid"], 1);
    assert_eq!(out["imageTools"]["invalid"], 1);
}

#[test]
fn ignores_unselected_changes_and_refuses_partial_results_on_oversize_blobs() {
    let (dir, r) = setup();
    let root = dir.path();
    let raw = r.to_string();
    fs::write(root.join("private0.txt"), "unselected").unwrap();
    git(root, &["add", "private0.txt"]);
    git(root, &["update-index", "--chmod=+x", "helper.sh"]);
    let head = commit(root);
    let output = review(root, &head, &raw, &digest(&raw), true, false, 0);
    assert_eq!(output["paths"], json!([]));
    fs::write(root.join("other.json"), vec![b'a'; 2 * 1024 * 1024 + 1]).unwrap();
    git(root, &["add", "other.json"]);
    review(root, &commit(root), &raw, &digest(&raw), false, false, 2);
}
