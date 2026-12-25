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
        ("versions.env", "APP_VERSION=1.2.3"),
        ("helper.sh", "echo original"),
        ("build.sh", "#!/bin/sh\nexit 0\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    fs::create_dir(root.join(".claude-plugin")).unwrap();
    fs::write(root.join(".claude-plugin/plugin.json"), "{}").unwrap();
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

fn impact(
    root: &Path,
    head: &str,
    snapshot: &str,
    report: &str,
    input: &str,
    extra: &[&str],
) -> std::process::Output {
    let file = tempfile::NamedTempFile::new_in(root.parent().unwrap()).unwrap();
    fs::write(file.path(), report).unwrap();
    let data: Value = serde_json::from_str(report).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("test-input-impact")
        .arg(root)
        .args(["--head", head, "--snapshot-id", snapshot, "--report"])
        .arg(file.path())
        .args([
            "--report-sha256",
            &digest(report),
            "--input",
            input,
            "--sandbox-image",
            data["image"].as_str().unwrap(),
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap_or_else(|_| "/absent".into()),
        ]);
    for test in extra {
        cmd.args(["--extra-test", test]);
    }
    let out = cmd.output().unwrap();
    assert_eq!(fs::read_to_string(file.path()).unwrap(), report);
    out
}

#[test]
fn impact_rejects_unreviewed_inputs_before_execution() {
    let (repo, report) = setup();
    let root = repo.path();
    let raw = report.to_string();
    let snapshot = report["snapshotId"].as_str().unwrap();
    let change = |name: &str| {
        fs::write(root.join(name), "replacement").unwrap();
        git(root, &["add", "--", name]);
        commit(root)
    };
    let head = change("helper.sh");
    let pin = format!("helper.sh={}", digest("replacement"));
    let bad = |head: &str, snapshot: &str, input: &str, msg: &str| {
        let out = impact(root, head, snapshot, &raw, input, &[]);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(msg), "{err}");
    };
    let mut helper_report = report.clone();
    helper_report["generatedHelpers"] = json!(true);
    let refused = impact(root, &head, snapshot, &helper_report.to_string(), &pin, &[]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("cannot authorize execution"));
    bad(&head, &"0".repeat(64), &pin, "snapshot changed");
    bad(
        &head,
        snapshot,
        &format!("helper.sh={}", digest("original")),
        "digest mismatch",
    );
    for path in [
        "build.sh",
        "nonexistent.json",
        "../file.txt",
        "test_example.py",
    ] {
        bad(
            &head,
            snapshot,
            &format!("{path}={}", digest("changed")),
            "fixture or shell",
        );
    }
    bad(
        &head,
        snapshot,
        &format!("other.json={}", digest("{}")),
        "unchanged",
    );
    let more = change("other.json");
    bad(&more, snapshot, &pin, "digest mismatch");
}

#[test]
#[ignore = "uses the approved local Docker images and socket"]
fn impact_preserves_the_candidate_suite_and_measures_one_input() {
    use std::{io::Write, process::Stdio};
    for (framework, image_var, pin) in [
        ("unittest", "ALCHEMI_PYTHON_IMAGE", "helper.sh"),
        ("pytest", "ALCHEMI_PYTEST_IMAGE", "settings.txt"),
    ] {
        let image = std::env::var(image_var).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-q"]);
        fs::create_dir(root.join("tests")).unwrap();
        let save = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        let file = "tests/test_settings.py";
        let extra = "tests/test_added.py";
        let script = format!(
            "import unittest\nfrom pathlib import Path\nvalue = Path('{pin}').read_text()\n"
        );
        save(
            file,
            &format!(
                "{script}class TestSettings(unittest.TestCase):\n    def test_base(self): self.assertEqual(value,'old')\n"
            ),
        );
        save(pin, "old");
        git(root, &["add", "."]);
        let base = commit(root);
        let plan = |id: &str| {
            let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
                .arg("test-plan")
                .arg(root)
                .args(["--head", id, "--focus", file])
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["snapshotId"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let mut manifest = json!({"version":1,"pythonPaths":["tests"],"fixtures":{}});
        manifest[if pin.ends_with(".sh") {
            "shellSources"
        } else {
            "fixtures"
        }][pin] = json!(digest("old"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("run-tests")
            .arg(root)
            .args([
                "--head",
                &base,
                "--snapshot-id",
                &plan(&base),
                "--framework",
                framework,
                "--test",
                file,
                "--input-manifest",
                "--diagnose",
                "--diagnose-inputs",
                "--failure-lines",
                "--sandbox-image",
                &image,
                "--docker-socket",
                &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(manifest.to_string().as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        let approved = String::from_utf8(result.stdout).unwrap();
        // Candidate tests trade one failure for another. Both arms must use these assertions.
        save(
            file,
            &format!(
                "{script}class TestSettings(unittest.TestCase):\n    def test_before(self): self.assertEqual(value,'old')\n    def test_after(self): self.assertEqual(value,'new')\n"
            ),
        );
        save(
            extra,
            &format!(
                "{script}class TestNew(unittest.TestCase):\n    def test_added(self): self.assertEqual(value,'new')\n"
            ),
        );
        save(pin, "new");
        git(root, &["add", "."]);
        let head = commit(root);
        save(pin, "DO NOT USE DIRTY INPUT");
        let replacement = format!("{pin}={}", digest("new"));
        let compare = |revision: &str, raw: &str| {
            impact(root, revision, &plan(revision), raw, &replacement, &[extra])
        };
        let out = compare(&head, &approved);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        for secret in [
            pin,
            file,
            extra,
            "test_before",
            "test_after",
            "DO NOT USE",
            &digest("new"),
        ] {
            assert!(!text.contains(secret), "{text}");
        }
        let doc: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["files"][0]["scope"], "approved");
        assert_eq!(
            doc["files"][0]["caseChange"],
            json!({"nowPassing":1,"nowFailing":1,"stillFailing":0})
        );
        assert_eq!(doc["files"][1]["scope"], "additional");
        assert_eq!(doc["files"][1]["caseChange"]["nowPassing"], 1);
        assert_eq!(doc["files"][1]["after"]["failed"], 0);
        assert_eq!(doc["files"][1]["after"]["executed"], 1);
        assert_eq!(doc["behavior"], "unverified");
        assert_eq!(doc["verifiedPatch"], false);
        assert_eq!(doc["baseCommit"], base);
        assert_eq!(doc["headCommit"], head);
        assert_ne!(doc["beforeSelectionId"], doc["afterSelectionId"]);
        let mut altered: Value = serde_json::from_str(&approved).unwrap();
        altered["selectionId"] = json!("a".repeat(64));
        let out = compare(&head, &altered.to_string());
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("did not reproduce"));
        save(
            extra,
            &format!(
                "{script}class TestNew(unittest.TestCase):\n    @unittest.skipIf(value=='old','private')\n    def test_added(self): pass\n"
            ),
        );
        git(root, &["add", extra]);
        let out = compare(&commit(root), &approved);
        assert_eq!(out.status.code(), Some(2));
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(doc["files"][1]["caseChange"].is_null());
        assert_eq!(doc["files"][0]["caseChange"]["nowFailing"], 1);
        assert_eq!(doc["status"], "unverified");
        save(
            extra,
            &format!(
                "{script}class TestNew(unittest.TestCase):\n    @unittest.skip('private')\n    def test_added(self): pass\n"
            ),
        );
        git(root, &["add", extra]);
        let out = compare(&commit(root), &approved);
        assert_eq!(out.status.code(), Some(2));
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["files"][1]["before"]["executed"], 0);
        assert!(doc["files"][1]["caseChange"].is_null());
    }
}

#[test]
fn version_changes_must_still_be_numeric_and_non_executable() {
    let (dir, mut report) = setup();
    let root = dir.path();
    report["fixtures"] = json!({"versions.env":digest("APP_VERSION=1.2.3")});
    let raw = report.to_string();
    for (text, mode, kind) in [
        ("APP_VERSION=1.2.4", "--chmod=-x", "changed"),
        ("SETTING=other", "--chmod=-x", "invalid"),
        ("APP_VERSION=1.2.3", "--chmod=+x", "invalid"),
    ] {
        fs::write(root.join("versions.env"), text).unwrap();
        git(root, &["add", mode, "versions.env"]);
        let head = commit(root);
        let r = review(root, &head, &raw, &digest(&raw), false, false, 1);
        assert_eq!(r["fixtures"][kind], 1);
    }
}

#[test]
fn package_changes_require_a_new_review_and_keep_paths_private() {
    let (dir, mut report) = setup();
    let root = dir.path();
    let file = ".claude-plugin/plugin.json";
    report["packageFiles"] = json!({file:digest("{}")});
    let raw = report.to_string();
    let compare =
        |head: &str, private, code| review(root, head, &raw, &digest(&raw), private, false, code);
    assert_eq!(
        compare(report["headCommit"].as_str().unwrap(), false, 0)["packageFiles"]["matched"],
        1
    );
    for (text, kind) in [
        (r#"{"name":"PRIVATE_PACKAGE"}"#, "changed"),
        ("[]", "invalid"),
    ] {
        fs::write(root.join(file), text).unwrap();
        git(root, &["add", file]);
        let head = commit(root);
        let counts = compare(&head, false, 1);
        assert_eq!(counts["packageFiles"][kind], 1);
        assert!(!counts.to_string().contains(file));
        let details = compare(&head, true, 1);
        assert_eq!(
            details["paths"][0],
            json!({"group":"packageFiles","path":file,"change":kind})
        );
        assert!(!details.to_string().contains("PRIVATE_PACKAGE"));
    }
}

fn prior(
    root: &Path,
    report: &Value,
    head: &str,
    source: &str,
    name: &str,
    text: &str,
    pins: &Value,
) -> std::process::Output {
    use std::{io::Write, process::Stdio};
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    let mut child = cmd
        .arg("run-tests")
        .arg(root)
        .args([
            "--head",
            head,
            "--snapshot-id",
            report["snapshotId"].as_str().unwrap(),
            "--test",
            "test_example.py",
            "--framework",
            "unittest",
            "--input-manifest",
            "--diagnose",
            "--failure-lines",
            "--prior-input",
            &format!("{name}={}", digest(text)),
            "--input-from",
            source,
            "--sandbox-image",
            report["image"].as_str().unwrap(),
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap_or_else(|_| "/absent".into()),
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // It can refuse its arguments before it reads this.
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(pins.to_string().as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn prior_input_requires_a_distinct_pinned_blob_in_the_same_role() {
    let (repo, report) = setup();
    let root = repo.path();
    let base = report["headCommit"].as_str().unwrap();
    fs::write(root.join("helper.sh"), "replacement").unwrap();
    git(root, &["add", "helper.sh"]);
    let head = commit(root);
    let mut manifest = json!({"version":1,"pythonPaths":["test_example.py"],"fixtures":{"other.json":digest("{}")},
        "shellSources":{"helper.sh":digest("replacement")},"imageTools":report["imageTools"]});
    let bad = |source: &str, name: &str, text: &str, pins: &Value, expected: &str| {
        let out = prior(root, &report, &head, source, name, text, pins);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "{err}");
    };
    bad(
        &head,
        "helper.sh",
        "echo original",
        &manifest,
        "different commit",
    );
    bad(
        "HEAD",
        "helper.sh",
        "echo original",
        &manifest,
        "full local commit",
    );
    bad(base, "helper.sh", "replacement", &manifest, "unchanged");
    bad(
        base,
        "helper.sh",
        "unreviewed",
        &manifest,
        "digest mismatch",
    );
    for name in ["test_example.py", "build.sh", "../private", "missing.txt"] {
        bad(base, name, "echo original", &manifest, "fixture or shell");
    }
    manifest["fixtures"]["other.json"] = json!(digest("stale"));
    bad(
        base,
        "helper.sh",
        "echo original",
        &manifest,
        "digest mismatch",
    );
}

#[test]
#[ignore = "uses the approved local Docker image and socket"]
fn prior_input_keeps_all_other_files_at_head_and_requires_matching_cases() {
    let (repo, mut report) = setup();
    let root = repo.path();
    let source = report["headCommit"].as_str().unwrap().to_owned();
    report["image"] = json!(std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap());
    // Neither the selected tests nor the current sibling fixture existed at source.
    let script = r#"from pathlib import Path
import unittest
current=Path("helper.sh").read_text()=="replacement"
class Check(unittest.TestCase):
    def test_sibling(self): self.assertEqual(Path("new.txt").read_text(),"current")
    def test_value(self): self.assertTrue(current)
"#;
    fs::write(root.join("helper.sh"), "replacement").unwrap();
    fs::write(root.join("new.txt"), "current").unwrap();
    let pins = json!({"version":1,"pythonPaths":["test_example.py"],"fixtures":{"new.txt":digest("current")},
        "shellSources":{"helper.sh":digest("replacement")}});
    let run = |text: &str| {
        fs::write(root.join("test_example.py"), text).unwrap();
        git(root, &["add", "."]);
        let head = commit(root);
        fs::write(root.join("helper.sh"), "DIRTY_PRIVATE").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("test-plan")
            .arg(root)
            .args(["--head", &head, "--focus", "test_example.py"])
            .output()
            .unwrap();
        let mut plan: Value = serde_json::from_slice(&out.stdout).unwrap();
        plan["image"] = report["image"].clone();
        let out = prior(
            root,
            &plan,
            &head,
            &source,
            "helper.sh",
            "echo original",
            &pins,
        );
        fs::write(root.join("helper.sh"), "replacement").unwrap();
        out
    };
    let out = run(script);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = String::from_utf8(out.stdout).unwrap();
    for secret in [
        "helper.sh",
        "new.txt",
        "DIRTY_PRIVATE",
        "echo original",
        &digest("replacement"),
        "missingInputs",
    ] {
        assert!(!raw.contains(secret));
    }
    let control: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(control["kind"], "inputControl");
    assert_eq!(control["inputRole"], "shell");
    assert_eq!(control["behavior"], "unverified");
    assert_eq!(control["verifiedPatch"], false);
    assert_eq!(control["sourceCommit"], source);
    let result = &control["result"];
    assert_eq!(result["first"], result["second"]);
    assert_eq!(result["first"]["collected"], 2);
    assert_eq!(result["first"]["failed"], 1);
    assert_eq!(result["diagnostics"]["failures"]["assertion"], 1);
    for (extra, msg) in [
        (
            "    if not current:\n        def test_more(self): pass\n",
            "collection",
        ),
        (
            "    def test_bad(self): self.fail()\n",
            "current test must pass",
        ),
    ] {
        let rejected = run(&format!("{script}{extra}"));
        assert_eq!(rejected.status.code(), Some(2));
        assert!(rejected.stdout.is_empty());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains(msg));
    }
}
