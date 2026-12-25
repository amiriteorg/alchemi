use alchemi_core::strengthen::digest;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn git(root: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    assert!(cmd.current_dir(root).args(args).status().unwrap().success());
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("src2")).unwrap();
    fs::write(root.join("src/amount.py"), "value = 7").unwrap();
    fs::write(root.join("src2/other.py"), "value = 0").unwrap();
    fs::write(
        root.join("test_price.py"),
        r#"import unittest
from pathlib import Path
from amount import value

class TestPrice(unittest.TestCase):
    def test_assets(self):
        self.assertEqual(value, 7)
        self.assertEqual(Path("settings.yaml").read_text(), "mode: test")
        self.assertFalse(Path("src2/other.py").exists())
        self.assertEqual(Path("large.json").read_text(), " " * 300000 + "{}")
        self.assertEqual(Path("icons/0.svg").read_text(), "<svg>PRIVATE_data</svg>")
        self.assertEqual(len(list(Path("icons").glob("*.svg"))), 40)
"#,
    )
    .unwrap();
    fs::create_dir(root.join("icons")).unwrap();
    for i in 0..40 {
        fs::write(
            root.join(format!("icons/{i}.svg")),
            "<svg>PRIVATE_data</svg>",
        )
        .unwrap();
    }
    fs::write(root.join("settings.yaml"), "mode: test").unwrap();
    fs::write(root.join("large.json"), " ".repeat(300000) + "{}").unwrap();
    commit(root);
    dir
}

fn commit(root: &Path) {
    git(root, &["add", "."]);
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
}

fn plan_details(root: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("test-plan")
        .arg(root)
        .args(["--head", "HEAD", "--focus", "test_price.py"])
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

fn plan(root: &Path) -> String {
    plan_details(root)["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn run(root: &Path, snapshot: &str, manifest: &str, live: bool, code: i32) -> (Value, String) {
    run_with(root, snapshot, manifest, live, code, &[])
}

fn run_with(
    root: &Path,
    snapshot: &str,
    manifest: &str,
    live: bool,
    code: i32,
    extra: &[&str],
) -> (Value, String) {
    run_at(root, snapshot, manifest, live, code, extra, "HEAD")
}

fn run_at(
    root: &Path,
    snapshot: &str,
    manifest: &str,
    live: bool,
    code: i32,
    extra: &[&str],
    head: &str,
) -> (Value, String) {
    let (image, socket) = if live {
        (
            std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    } else {
        (
            format!("sha256:{}", "a".repeat(64)),
            root.join("no-socket").display().to_string(),
        )
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("run-tests")
        .arg(root)
        .args([
            "--snapshot-id",
            snapshot,
            "--head",
            head,
            "--test",
            "test_price.py",
            "--framework",
            "unittest",
            "--python-root",
            "src",
            "--sandbox-image",
            &image,
            "--docker-socket",
            &socket,
            "--input-manifest",
        ])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It can refuse its arguments before it reads this.
    let _ = child.stdin.take().unwrap().write_all(manifest.as_bytes());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!err.contains("PRIVATE_") && !text.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err}");
    (
        if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap()
        },
        err,
    )
}

#[test]
fn rejects_partial_or_ambiguous_manifests_before_execution() {
    let dir = project();
    let root = dir.path();
    let id = plan(root);
    for input in [
        r#"{"version":1,"pythonPaths":["src"],"fixtures":{}}"#,
        r#"{"version":1,"pythonPaths":["src","test_price.py","src/amount.py"],"fixtures":{}}"#,
        r#"{"version":1,"pythonPaths":["src","test_price.py","stray"],"fixtures":{}}"#,
        r#"{"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{"large.json":"PRIVATE_wrong"}}"#,
        r#"{"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{},"fixtures":{}}"#,
        r#"{"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{},"extra":false}"#,
    ] {
        let (report, err) = run(root, &id, input, false, 2);
        assert!(report.is_null());
        assert!(
            err.contains("manifest") || err.contains("test files") || err.contains("fixture pin"),
            "{err}"
        );
        assert!(!err.contains("unexpected argument"));
    }
}

#[test]
fn manifest_preserves_file_and_combined_limits() {
    let dir = project();
    let root = dir.path();
    let body = "x".repeat(2 * 1024 * 1024);
    let hash = digest(&body);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}});
    for n in 0..4 {
        let path = format!("{n}.txt");
        fs::write(root.join(&path), &body).unwrap();
        m["fixtures"][path] = json!(hash);
    }
    fs::write(root.join("huge.txt"), format!("{body}!")).unwrap();
    commit(root);
    let id = plan(root);
    let reject = |m: &Value, expected: &str| {
        let (report, err) = run(root, &id, &m.to_string(), false, 2);
        assert!(report.is_null() && err.contains(expected), "{err}");
    };
    reject(&m, "sandbox limit exceeded");
    m["fixtures"] = json!({"huge.txt":hash});
    reject(&m, "2097152 byte limit");
    m["fixtures"] = json!({"src/amount.py":hash});
    reject(&m, "fixture pin");
    m["fixtures"] = json!({"icons/0.svg":hash});
    reject(&m, "digest mismatch");
}

#[test]
#[ignore = "uses the pinned Python image"]
fn selected_inputs_are_explicit_and_committed() {
    let dir = project();
    let root = dir.path();
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["test_price.py","src"],"fixtures":{"large.json":digest(&(" ".repeat(300000)+"{}"))}});
    for i in 0..40 {
        m["fixtures"][format!("icons/{i}.svg")] = json!(digest("<svg>PRIVATE_data</svg>"));
    }
    m["fixtures"]["settings.yaml"] = json!(digest("mode: test"));
    fs::write(root.join("icons/0.svg"), "PRIVATE_dirty").unwrap();
    let check = |m: &Value, code| run(root, &id, &m.to_string(), true, code).0;
    let r = check(&m, 0);
    assert_eq!(r["fixtures"], m["fixtures"]);
    assert_eq!(r["pythonPaths"], json!(["src", "test_price.py"]));
    assert_eq!(r["tests"][0]["first"], r["tests"][0]["second"]);
    m["pythonPaths"] = json!(["src", "test_price.py", "src2"]);
    let extra = check(&m, 1);
    assert_ne!(extra["selectionId"], r["selectionId"]);
    assert_eq!(extra["snapshotId"], r["snapshotId"]);
    m["pythonPaths"] = r["pythonPaths"].clone();
    m["fixtures"].as_object_mut().unwrap().remove("icons/1.svg");
    assert_eq!(check(&m, 1)["status"], "failed");
    m["fixtures"]["icons/1.svg"] = json!(digest("PRIVATE_dirty"));
    assert!(check(&m, 2).is_null());
}

// The executable bit on committed shell sources must never be copied.
#[test]
#[ignore = "uses the pinned Python image"]
fn selected_helpers_are_pinned_text_and_only_visible_by_request() {
    let dir = project();
    let root = dir.path();
    let docs = "Example text";
    let config = "limit = 2";
    let script = "#!/bin/sh\necho PRIVATE_body\n";
    fs::write(root.join("README.md"), docs).unwrap();
    fs::write(root.join("limits.toml"), config).unwrap();
    fs::write(root.join("settings.conf"), config).unwrap();
    fs::write(root.join("ops.sh"), script).unwrap();
    fs::write(
        root.join("test_price.py"),
        r#"import unittest
from pathlib import Path
class Check(unittest.TestCase):
    def test_helpers(self):
        self.assertEqual(Path("README.md").read_text(), "Example text")
        self.assertEqual(Path("limits.toml").read_text(), "limit = 2")
        self.assertEqual(Path("settings.conf").read_text(), "limit = 2")
        helper = Path("ops.sh")
        self.assertIn("PRIVATE_body", helper.read_text())
        self.assertEqual(helper.stat().st_mode & 0o111, 0)
"#,
    )
    .unwrap();
    commit(root);
    git(root, &["update-index", "--chmod=+x", "ops.sh"]);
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
            "mode",
        ],
    );
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],
        "fixtures":{"README.md":digest(docs),"limits.toml":digest(config),"settings.conf":digest(config)}});
    let control = run(root, &id, &m.to_string(), true, 1).0;
    assert!(control.get("shellSources").is_none());
    m["shellSources"] = json!({});
    assert_eq!(control, run(root, &id, &m.to_string(), true, 1).0);
    m["shellSources"] = json!({"ops.sh":digest(script)});
    fs::write(root.join("ops.sh"), "PRIVATE_dirty").unwrap();
    let report = run(root, &id, &m.to_string(), true, 0).0;
    assert_eq!(report["tests"][0]["first"], report["tests"][0]["second"]);
    assert_eq!(report["fixtures"], m["fixtures"]);
    assert_eq!(report["shellSources"], m["shellSources"]);
    assert_ne!(report["selectionId"], control["selectionId"]);
    assert_eq!(report["snapshotId"], control["snapshotId"]);
    assert_eq!(
        report["tests"][0]["first"]["suiteId"],
        control["tests"][0]["first"]["suiteId"]
    );
    fs::write(root.join("ops.sh"), "PRIVATE_changed").unwrap();
    commit(root);
    let (result, err) = run(root, &plan(root), &m.to_string(), true, 2);
    assert!(result.is_null() && err.contains("digest mismatch"), "{err}");
}

#[test]
fn helper_sources_reject_unsafe_paths_and_ambiguous_pins() {
    let dir = project();
    let root = dir.path();
    let pin = digest("text");
    fs::write(root.join("ok.sh"), "text").unwrap();
    fs::write(root.join("bad.sh"), "PRIVATE_body\0").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("ok.sh", root.join("link.sh")).unwrap();
    commit(root);
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}});
    let reject = |m: &Value, part: &str| {
        let (report, err) = run(root, &id, &m.to_string(), false, 2);
        assert!(report.is_null() && err.contains(part), "{err}");
    };
    for name in ["pyproject.toml", "Cargo.toml", "ok.sh"] {
        m["fixtures"] = json!({name:pin});
        reject(&m, "fixture pin");
    }
    m["fixtures"] = json!({});
    for name in [
        "../ok.sh",
        "dist/ok.sh",
        ".git/ok.sh",
        "ops.py",
        "start",
        "src",
        "settings.env",
    ] {
        m["shellSources"] = json!({name:pin});
        reject(&m, "shell source");
    }
    m["shellSources"] = json!({"bad.sh":digest("PRIVATE_body\0")});
    reject(&m, "digest mismatch");
    #[cfg(unix)]
    {
        m["shellSources"] = json!({"link.sh":pin});
        reject(&m, "regular");
    }
    m["shellSources"] = json!({"ok.sh":pin});
    m["fixtures"] = json!({"ok.sh":pin});
    reject(&m, "fixture pin");
    m["fixtures"] = json!({});
    for n in 0..32 {
        m["shellSources"][format!("more{n}.sh")] = json!(pin);
    }
    reject(&m, "limits");
}

#[test]
#[ignore = "uses the pinned Python image"]
fn fixture_probe_compares_identities_and_cannot_turn_a_failure_green() {
    let dir = project();
    let root = dir.path();
    let manifest =
        json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let pin = format!("settings.yaml={}", digest("mode: test"));
    let check = |cases: &str, code| {
        fs::write(root.join("test_price.py"),format!("import unittest\nfrom pathlib import Path\nflag=Path('settings.yaml').is_file()\nclass Case(unittest.TestCase):\n{cases}\n")).unwrap();
        commit(root);
        let id = plan(root);
        let report = run_with(
            root,
            &id,
            &manifest,
            true,
            code,
            &[
                "--diagnose",
                "--failure-lines",
                "--diagnose-inputs",
                "--probe-fixture",
                &pin,
            ],
        )
        .0;
        assert!(report["fixtures"].as_object().unwrap().is_empty());
        assert_eq!(
            report["fixtureProbe"]["fixtures"]["settings.yaml"],
            digest("mode: test")
        );
        let text = report.to_string();
        assert!(!text.contains("slots") && !text.contains("skippedId"));
        report
    };
    let recovered = check("    def test_PRIVATE_price(self): self.assertTrue(flag)", 1);
    assert_eq!(recovered["status"], "failed");
    assert_eq!(recovered["fixtureProbe"]["tests"][0]["status"], "passed");
    assert_eq!(
        recovered["fixtureProbe"]["changes"][0],
        json!({"nowPassing":1,"nowFailing":0,"stillFailing":0})
    );
    let swapped = check(
        "    def test_left(self): self.assertTrue(flag)\n    def test_right(self): self.assertFalse(flag)\n    def test_both(self): self.fail('PRIVATE_reason')",
        1,
    );
    assert_eq!(
        swapped["fixtureProbe"]["changes"][0],
        json!({"nowPassing":1,"nowFailing":1,"stillFailing":1})
    );
    let introduced = check("    def test_new(self): self.assertFalse(flag)", 1);
    assert_eq!(introduced["tests"][0]["status"], "passed");
    assert_eq!(introduced["fixtureProbe"]["changes"][0]["nowFailing"], 1);
    let stable = check(
        "    @unittest.skip('PRIVATE_skip')\n    def test_skip(self): pass\n    def test_case(self): self.assertTrue(flag)",
        2,
    );
    assert_eq!(stable["fixtureProbe"]["changes"][0]["nowPassing"], 1);
    for changed in [
        "    if flag:\n        def test_new(self): pass\n    def test_old(self): pass",
        "    @unittest.skipIf(flag,'PRIVATE_skip')\n    def test_a(self): pass\n    @unittest.skipUnless(flag,'PRIVATE_skip')\n    def test_b(self): pass",
    ] {
        let report = check(changed, 2);
        assert_eq!(report["status"], "unverified");
        assert_eq!(report["fixtureProbe"]["changes"], json!([null]));
    }
}

#[test]
fn fixture_probe_rejects_unapproved_overlapping_or_stale_inputs() {
    let dir = project();
    let root = dir.path();
    let id = plan(root);
    let hash = digest("mode: test");
    let manifest=json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{"settings.yaml":hash}}).to_string();
    for path in [
        "settings.yaml",
        "test_price.py",
        "new.sh",
        "config.env",
        "../settings.yaml",
        "large.json",
    ] {
        let pin = format!("{path}={hash}");
        let (r, err) = run_with(
            root,
            &id,
            &manifest,
            false,
            2,
            &["--diagnose", "--probe-fixture", &pin],
        );
        assert!(
            r.is_null() && (err.contains("probe") || err.contains("digest mismatch")),
            "{err}"
        );
        assert!(!err.contains("unexpected argument"));
    }
}

fn tool_project() -> (tempfile::TempDir, Value) {
    let dir = project();
    let root = dir.path();
    let source = "#!/bin/sh\necho PRIVATE_TOOL\n";
    fs::create_dir(root.join("bin")).unwrap();
    fs::write(root.join("bin/run"), source).unwrap();
    fs::write(root.join("also.sh"), source).unwrap();
    fs::write(root.join("bin/plain"), "PRIVATE_no_header").unwrap();
    fs::write(
        root.join("test_price.py"),
        "import unittest\nclass Test(unittest.TestCase):\n    def test_control(self): pass\n",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("run", root.join("bin/link")).unwrap();
    commit(root);
    let pin = digest(source);
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{},"imageTools":{"bin/run":pin}});
    assert!(run(root, &plan(root), &m.to_string(), false, 2).0.is_null());
    git(
        root,
        &[
            "update-index",
            "--chmod=+x",
            "bin/run",
            "also.sh",
            "bin/plain",
        ],
    );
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
            "mode",
        ],
    );
    (dir, m)
}

#[test]
#[ignore = "uses the pinned Python image without tools"]
fn image_tools_need_both_git_and_image_approval() {
    let (dir, m) = tool_project();
    let root = dir.path();
    let id = plan(root);
    // Even a test that never calls the missing tool cannot pass.
    let report = run(root, &id, &m.to_string(), true, 2).0;
    assert_eq!(report["status"], "unverified");
    assert_eq!(report["imageTools"], m["imageTools"]);
    assert!(report["tests"][0]["first"].is_null());
    assert!(report["tests"][0]["second"].is_null());
    assert!(report["fixtures"].as_object().unwrap().is_empty());
}

#[test]
fn image_tools_reject_unsafe_paths_modes_and_pins() {
    let (dir, mut m) = tool_project();
    let root = dir.path();
    let id = plan(root);
    let pin = m["imageTools"]["bin/run"].clone();
    let invalid = |m: &Value| assert!(run(root, &id, &m.to_string(), false, 2).0.is_null());
    let backend = run_with(
        root,
        &id,
        &m.to_string(),
        false,
        2,
        &["--sandbox-backend", "macos-vm"],
    );
    assert!(backend.0.is_null() && backend.1.contains("require Docker"));
    m["imageTools"] = json!({"bin/link":pin});
    invalid(&m);
    for name in [
        "other",
        "src/amount.py",
        "bin/../run",
        "bin/.hidden",
        "bin/run",
    ] {
        m["imageTools"] = json!({name:digest("stale")});
        invalid(&m);
    }
    m["imageTools"] = json!({"bin/plain":digest("PRIVATE_no_header")});
    invalid(&m);
    m["imageTools"] = json!({"also.sh":pin});
    m["shellSources"] = m["imageTools"].clone();
    invalid(&m);
}

#[test]
#[ignore = "uses the pinned Python image"]
fn packaged_inputs_are_pinned_and_hooks_are_plain_files() {
    let dir = project();
    let root = dir.path();
    let hook = "#!/bin/sh\necho PRIVATE_HOOK\n";
    fs::create_dir_all(root.join("kit/hooks")).unwrap();
    fs::write(root.join("kit/VERSION"), "1.2.3\n").unwrap();
    for name in ["pre-commit", "pre-push"] {
        fs::write(root.join("kit/hooks").join(name), hook).unwrap();
    }
    fs::write(
        root.join("test_price.py"),
        r#"from pathlib import Path
import unittest
class Package(unittest.TestCase):
    def test_version(self):
        self.assertEqual(Path("kit/VERSION").read_text(), "1.2.3\n")
    def test_hooks(self):
        for name in ["pre-commit", "pre-push"]:
            script = Path("kit/hooks") / name
            self.assertIn("PRIVATE_HOOK",script.read_text())
            self.assertFalse(script.is_symlink())
            self.assertEqual(script.stat().st_mode & 0o111,0)
"#,
    )
    .unwrap();
    commit(root);
    git(
        root,
        &["update-index", "--chmod=+x", "kit/hooks/pre-commit"],
    );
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
            "mode",
        ],
    );
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}});
    let run_inputs = |m: &Value, code| {
        run_with(
            root,
            &id,
            &m.to_string(),
            true,
            code,
            &["--diagnose", "--diagnose-inputs"],
        )
        .0
    };
    let control = run_inputs(&m, 1);
    assert_eq!(
        control["tests"][0]["diagnostics"]["missingInputs"],
        json!([
            {"path":"kit/VERSION","kind":"fixture","count":1},
            {"path":"kit/hooks/pre-commit","kind":"shellSource","count":1}
        ])
    );
    m["shellSources"] =
        json!({"kit/hooks/pre-commit":digest(hook),"kit/hooks/pre-push":digest(hook)});
    let version = digest("1.2.3\n");
    let probe = run_with(
        root,
        &id,
        &m.to_string(),
        true,
        1,
        &[
            "--diagnose",
            "--probe-fixture",
            &format!("kit/VERSION={version}"),
        ],
    )
    .0;
    assert_eq!(probe["fixtureProbe"]["changes"][0]["nowPassing"], 1);
    m["fixtures"] = json!({"kit/VERSION":version});
    fs::write(root.join("kit/hooks/pre-commit"), "PRIVATE_DIRTY").unwrap();
    let r = run_inputs(&m, 0);
    assert_eq!(r["shellSources"], m["shellSources"]);
    assert_eq!(r["fixtures"], m["fixtures"]);
    assert_eq!(r["tests"][0]["first"], r["tests"][0]["second"]);
    assert_eq!(
        r["tests"][0]["first"]["suiteId"],
        control["tests"][0]["first"]["suiteId"]
    );
    assert_ne!(r["selectionId"], control["selectionId"]);
    m["shellSources"]["kit/hooks/pre-push"] = json!(digest("stale"));
    assert!(run_inputs(&m, 2).is_null());
}

#[test]
fn packaged_inputs_reject_wrong_roles_and_non_shell_hooks() {
    let dir = project();
    let root = dir.path();
    fs::create_dir(root.join("hooks")).unwrap();
    let text = "#!/usr/bin/env python3\nprint(0)\n";
    fs::write(root.join("hooks/pre-push"), text).unwrap();
    commit(root);
    let id = plan(root);
    let pin = digest(text);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}});
    let reject = |m: &Value, reason: &str| {
        let (r, err) = run(root, &id, &m.to_string(), false, 2);
        assert!(r.is_null() && err.contains(reason), "{err}");
    };
    for name in [
        "pre-commit",
        "hooks/post-other",
        "kit/not-hooks/pre-push",
        ".git/hooks/pre-commit",
        "VERSION",
    ] {
        m["shellSources"] = json!({name:pin});
        reject(&m, "shell source");
    }
    m["shellSources"] = json!({"hooks/pre-push":pin});
    reject(&m, "hook");
    m["shellSources"] = json!({});
    for name in [
        "hooks/pre-commit",
        "VERSION.env",
        "SUBVERSION",
        "kit/version",
        ".hidden/VERSION",
    ] {
        m["fixtures"] = json!({name:pin});
        reject(&m, "fixture pin");
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn replay_case_changes_separate_exchanged_failures_and_skip_drift() {
    let dir = project();
    let root = dir.path();
    let test = r#"import unittest
from amount import value
class Cases(unittest.TestCase):
    def test_PRIVATE_a(self): self.assertEqual(value, 7)
    def test_PRIVATE_b(self): self.assertEqual(value, 8)
    def test_PRIVATE_c(self): self.fail()
    @unittest.skipIf(value != 9, "PRIVATE_skip")
    def test_PRIVATE_d(self): pass
    @unittest.skipIf(value == 9, "PRIVATE_skip")
    def test_PRIVATE_e(self): pass
"#;
    fs::write(root.join("test_price.py"), test).unwrap();
    commit(root);
    let id = plan(root);
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let control = run_with(root, &id, &m, true, 2, &["--diagnose"]).0;
    let base = control["headCommit"].as_str().unwrap();
    let compare = || {
        let r = run_with(
            root,
            &plan(root),
            &m,
            true,
            2,
            &[
                "--diagnose",
                "--replay-from",
                base,
                "--replay-snapshot-id",
                &id,
                "--compare-cases",
            ],
        )
        .0;
        assert_eq!(
            r["testReplay"]["control"]["selectionId"],
            control["selectionId"]
        );
        assert_eq!(r["testReplay"]["control"]["tests"], control["tests"]);
        assert_eq!(r["status"], "unverified");
        assert!(!r.to_string().contains("\"cases\""));
        r
    };
    fs::write(root.join("src/amount.py"), "value=8\n").unwrap();
    commit(root);
    let swapped = compare();
    let expected = json!([{"nowPassing":1,"nowFailing":1,"stillFailing":1}]);
    assert_eq!(swapped["testReplay"]["caseChanges"], expected);
    assert!(swapped["testReplay"].get("original").is_none());
    fs::write(
        root.join("test_price.py"),
        test.replace("self.fail()", "pass"),
    )
    .unwrap();
    commit(root);
    let edited = compare();
    assert_eq!(edited["tests"][0]["first"]["failed"], 1);
    assert_eq!(
        edited["testReplay"]["original"]["tests"][0]["first"]["failed"],
        2
    );
    assert_eq!(edited["testReplay"]["caseChanges"], expected);
    fs::write(root.join("src/amount.py"), "value=9\n").unwrap();
    commit(root);
    let drift = compare();
    assert_eq!(drift["testReplay"]["caseChanges"], json!([null]));
}

#[test]
fn version_pins_reject_invalid_committed_data_before_execution() {
    let dir = project();
    let root = dir.path();
    let path = "src/versions.env";
    let invalid = "PRIVATE_TOOL_VERSION=1.2.3\nPRIVATE_SETTING=4.5.6\n";
    fs::write(root.join(path), invalid).unwrap();
    commit(root);
    fs::write(root.join(path), "TOOL_VERSION=1.2.3\n").unwrap();
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{(path):digest(invalid)}});
    let (result, err) = run(root, &id, &m.to_string(), false, 2);
    assert!(
        result.is_null() && err.contains("invalid version data"),
        "{err}"
    );
    m["fixtures"][path] = json!(digest("TOOL_VERSION=1.2.3\n"));
    assert!(
        run(root, &id, &m.to_string(), false, 2)
            .1
            .contains("digest mismatch")
    );
    m["fixtures"] = json!({});
    m["shellSources"] = json!({(path):digest(invalid)});
    assert!(
        run(root, &id, &m.to_string(), false, 2)
            .1
            .contains("shell source")
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn version_pins_are_data_only_and_leave_existing_diagnostics_intact() {
    let dir = project();
    let root = dir.path();
    let text = "# versions\nPRIVATE_TOOL_VERSION=1.2.3  # stable\n  # also pinned\nOTHER_VERSION=v0.1.23\nSDK_VERSION=1.2.3rc4\n";
    fs::write(root.join("src/versions.env"), text).unwrap();
    fs::write(
        root.join("test_price.py"),
        r#"import os, unittest
from pathlib import Path
class Versions(unittest.TestCase):
    def test_file(self):
        path = Path("src/versions.env")
        self.assertIn("PRIVATE_TOOL_VERSION=1.2.3  # stable",path.read_text())
        self.assertNotIn("PRIVATE_TOOL_VERSION",os.environ)
        self.assertEqual(path.stat().st_mode & 0o111,0)
"#,
    )
    .unwrap();
    commit(root);
    fs::write(root.join("src/versions.env"), "PRIVATE_DIRTY").unwrap();
    let id = plan(root);
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}});
    let pin = digest(text);
    let r = run_with(
        root,
        &id,
        &m.to_string(),
        true,
        1,
        &[
            "--diagnose",
            "--diagnose-inputs",
            "--probe-fixture",
            &format!("src/versions.env={pin}"),
        ],
    )
    .0;
    assert_eq!(
        r["tests"][0]["diagnostics"]["missingInputs"],
        json!([{"path":"src/versions.env","kind":"unsupported","count":1}])
    );
    assert_eq!(r["fixtureProbe"]["changes"][0]["nowPassing"], 1);
    m["fixtures"] = json!({"src/versions.env":pin});
    let pinned = run(root, &id, &m.to_string(), true, 0).0;
    assert_eq!(pinned["fixtures"], m["fixtures"]);
    assert_eq!(pinned["tests"][0]["first"], pinned["tests"][0]["second"]);
}

#[test]
fn helper_comparison_requires_an_explicit_committed_docker_selection() {
    let dir = project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    for (revision, extra, reason) in [
        ("HEAD", vec!["--diagnose"], "full commit"),
        (head, vec![], "--diagnose"),
        (
            head,
            vec!["--diagnose", "--sandbox-backend", "rootless"],
            "require Docker",
        ),
        (
            head,
            vec!["--diagnose", "--test", "other.py"],
            "one test file",
        ),
        (
            head,
            vec!["--diagnose", "--generated-helpers"],
            "--generated-helpers",
        ),
        (
            head,
            vec!["--diagnose", "--compare-memory", "1024"],
            "--compare-memory",
        ),
        (
            head,
            vec!["--diagnose", "--compare-image", "other"],
            "--compare-image",
        ),
        (
            head,
            vec!["--diagnose", "--probe-fixture", "x"],
            "--probe-fixture",
        ),
        (
            head,
            vec![
                "--diagnose",
                "--replay-from",
                head,
                "--replay-snapshot-id",
                id,
            ],
            "--replay-from",
        ),
        (
            head,
            vec![
                "--diagnose",
                "--failure-lines",
                "--regression-against",
                head,
                "--regression-snapshot-id",
                id,
            ],
            "--regression-against",
        ),
    ] {
        let mut flags = vec!["--compare-generated-helpers"];
        flags.extend(extra);
        let (r, err) = run_at(root, id, &m, false, 2, &flags, revision);
        assert!(
            r.is_null() && err.contains(reason) && !err.contains("unexpected argument"),
            "{err}"
        );
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn helper_comparison_matches_the_directory_deadline_and_private_cases() {
    let dir = project();
    let root = dir.path();
    fs::write(
        root.join("test_price.py"),
        r#"from pathlib import Path
import tempfile, subprocess, unittest, os, signal

class Helper(unittest.TestCase):
    def test_PRIVATE_fixed(self):
        self.assertEqual(tempfile.gettempdir(), "/fixtures")
        self.assertTrue(os.statvfs("/tmp").f_flag & os.ST_NOEXEC)
        self.assertTrue(0 < signal.getitimer(signal.ITIMER_REAL)[0] <= 60)
        self.assertGreater(signal.getitimer(signal.ITIMER_REAL)[0], 30)
    def test_PRIVATE_command(self):
        tmp = Path(tempfile.gettempdir())
        script = tmp / "generated.sh"
        self.assertFalse(script.exists())
        script.write_text('#!/bin/sh\nprintf PRIVATE_RESULT')
        script.chmod(0o700)
        self.assertEqual(subprocess.check_output([script]), b"PRIVATE_RESULT")
"#,
    )
    .unwrap();
    commit(root);
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    fs::write(root.join("test_price.py"), "PRIVATE_DIRTY").unwrap();
    let flags = [
        "--diagnose",
        "--failure-lines",
        "--compare-generated-helpers",
    ];
    let result = run_at(root, id, &m, true, 1, &flags, head).0;
    assert_eq!(result["kind"], "pythonHelperComparison");
    assert_eq!(result["status"], "failed");
    assert_eq!(result["verifiedPatch"], false);
    assert_eq!(
        result["helpers"],
        json!({"deadlineSeconds":60,"before":"noexec","after":"exec"})
    );
    let (a, b) = (&result["before"], &result["after"]);
    assert_eq!(a["image"], b["image"]);
    assert_ne!(a["selectionId"], b["selectionId"]);
    assert_eq!(a["status"], "failed");
    assert_eq!(b["status"], "passed");
    let file = &result["files"][0];
    assert_eq!(file["before"]["diagnostics"]["failures"]["permission"], 1);
    assert_eq!(file["transitions"]["fromPassed"]["passed"], 1);
    assert_eq!(file["transitions"]["fromFailed"]["passed"], 1);
    assert_eq!(file["before"]["first"], file["before"]["second"]);
    assert_eq!(file["after"]["first"], file["after"]["second"]);
    let mut insufficient = flags.to_vec();
    insufficient.extend(["--min-tests", "3"]);
    let uncertain = run_at(root, id, &m, true, 2, &insufficient, head).0;
    assert_eq!(uncertain["status"], "unverified");
    assert!(uncertain["files"][0]["transitions"].is_null());
}

#[test]
fn generated_helpers_require_explicit_scope_before_execution() {
    let dir = project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    for (revision, extra, reason) in [
        ("HEAD", vec!["--diagnose"], "full commit"),
        (
            head,
            vec!["--diagnose", "--sandbox-backend", "rootless"],
            "require Docker",
        ),
        (
            head,
            vec!["--diagnose", "--test", "other.py"],
            "one test file",
        ),
        (head, vec![], "--diagnose"),
        (
            head,
            vec![
                "--diagnose",
                "--replay-from",
                head,
                "--replay-snapshot-id",
                id,
            ],
            "--replay-from",
        ),
    ] {
        let mut flags = vec!["--generated-helpers"];
        flags.extend(extra);
        let (r, err) = run_at(root, id, &m, false, 2, &flags, revision);
        assert!(r.is_null() && err.contains(reason), "{err}");
    }
    let raw = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{},"generatedHelpers":true});
    assert!(
        run(root, id, &raw.to_string(), false, 2)
            .1
            .contains("invalid input manifest")
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn generated_helpers_are_disposable_and_require_an_operator_flag() {
    let dir = project();
    let root = dir.path();
    fs::write(
        root.join("test_price.py"),
        r#"from pathlib import Path
import tempfile, subprocess, unittest

class Helper(unittest.TestCase):
    def test_PRIVATE_script(self):
        tmp = Path(tempfile.gettempdir())
        script = tmp / "generated.sh"
        self.assertFalse(script.exists())
        script.write_text('#!/bin/sh\nprintf PRIVATE_RESULT')
        script.chmod(0o700)
        self.assertEqual(subprocess.check_output([script]), b"PRIVATE_RESULT")
        self.assertEqual(tmp, Path("/fixtures"))
        other = Path("/tmp/normal.sh")
        other.write_bytes(script.read_bytes())
        other.chmod(0o700)
        with self.assertRaises(PermissionError):
            subprocess.check_output([other])
"#,
    )
    .unwrap();
    commit(root);
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let control = run_at(root, id, &m, true, 1, &["--diagnose"], head).0;
    assert!(control.get("generatedHelpers").is_none());
    assert_eq!(control["tests"][0]["first"]["failed"], 1);
    fs::write(root.join("test_price.py"), "PRIVATE_DIRTY").unwrap();
    let flagged = run_at(
        root,
        id,
        &m,
        true,
        0,
        &["--diagnose", "--generated-helpers"],
        head,
    )
    .0;
    assert_eq!(flagged["generatedHelpers"], true);
    assert_ne!(flagged["selectionId"], control["selectionId"]);
    assert_eq!(flagged["tests"][0]["first"], flagged["tests"][0]["second"]);
    assert_eq!(
        flagged["tests"][0]["first"]["suiteId"],
        control["tests"][0]["first"]["suiteId"]
    );
    assert_eq!(flagged["tests"][0]["first"]["failed"], 0);
    assert_eq!(
        run_at(root, id, &m, true, 1, &["--diagnose"], head).0,
        control
    );
}

#[cfg(unix)]
fn package_project() -> (tempfile::TempDir, Value) {
    use std::os::unix::fs::symlink;
    let dir = project();
    let root = dir.path();
    let mut m = json!({"version":1,"pythonPaths":["src","test_price.py"], "fixtures":{}, "packageFiles":{}});
    for (path, text) in [
        (
            "kit/.claude-plugin/plugin.json",
            r#"{"name":"PRIVATE_PLUGIN"}"#,
        ),
        (".codex-plugin/plugin.json", "{}"),
        (".agents/plugins/marketplace.json", "{}"),
        (".claude-plugin/marketplace.json", "{}"),
        ("test-fixtures/positive/input.js", "// PRIVATE_JS"),
        ("kit/skills/check/SKILL.md", "PRIVATE_SKILL"),
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
        m[if path.ends_with(".md") {
            "fixtures"
        } else {
            "packageFiles"
        }][path] = json!(digest(text));
    }
    symlink("kit/skills", root.join("skills")).unwrap();
    m["packageFiles"]["skills"] = json!(digest("kit/skills"));
    fs::write(
        root.join("test_price.py"),
        r#"from pathlib import Path
import unittest, os
class Package(unittest.TestCase):
    def test_layout(self):
        self.assertIn("PRIVATE_PLUGIN",Path("kit/.claude-plugin/plugin.json").read_text())
        self.assertEqual(os.readlink("skills"),"kit/skills")
        self.assertEqual(Path("skills/check/SKILL.md").read_text(),"PRIVATE_SKILL")
        self.assertFalse(Path(".env").exists())
        js = Path("test-fixtures/positive/input.js")
        self.assertIn("PRIVATE_JS",js.read_text())
        self.assertEqual(js.stat().st_mode & 0o111,0)
"#,
    )
    .unwrap();
    commit(root);
    (dir, m)
}

#[test]
#[cfg(unix)]
#[ignore = "uses the pinned Python image"]
fn package_layout_is_bound_to_committed_blobs_and_created_only_in_the_guest() {
    let (dir, m) = package_project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    fs::remove_file(root.join("skills")).unwrap();
    fs::write(root.join("kit/.claude-plugin/plugin.json"), "PRIVATE_DIRTY").unwrap();
    let run_layout = |manifest: &Value, code| {
        run_at(
            root,
            id,
            &manifest.to_string(),
            true,
            code,
            &["--diagnose"],
            head,
        )
        .0
    };
    let mut control = m.clone();
    control.as_object_mut().unwrap().remove("packageFiles");
    let before = run_layout(&control, 1);
    let after = run_layout(&m, 0);
    assert_eq!(after["packageFiles"], m["packageFiles"]);
    assert_eq!(after["tests"][0]["first"], after["tests"][0]["second"]);
    assert_eq!(
        after["tests"][0]["first"]["suiteId"],
        before["tests"][0]["first"]["suiteId"]
    );
    assert_ne!(before["selectionId"], after["selectionId"]);
    assert!(!root.join("skills").exists());
    assert_eq!(
        fs::read_to_string(root.join("kit/.claude-plugin/plugin.json")).unwrap(),
        "PRIVATE_DIRTY"
    );
}

#[test]
#[cfg(unix)]
fn package_layout_rejects_unreviewed_paths_links_and_roles() {
    let (dir, m) = package_project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    for (revision, flags) in [
        ("HEAD", vec!["--diagnose"]),
        (head, vec![]),
        (head, vec!["--diagnose", "--sandbox-backend", "rootless"]),
    ] {
        let (r, err) = run_at(root, id, &m.to_string(), false, 2, &flags, revision);
        assert!(
            r.is_null() && err.contains("package files require"),
            "{err}"
        );
    }
    let reject = |m: &Value, reason: &str| {
        let details = plan_details(root);
        let (r, err) = run_at(
            root,
            details["snapshotId"].as_str().unwrap(),
            &m.to_string(),
            false,
            2,
            &["--diagnose"],
            details["headCommit"].as_str().unwrap(),
        );
        assert!(r.is_null() && err.contains(reason), "{err}");
    };
    for name in [
        ".env",
        ".git/config",
        ".private/.claude-plugin/plugin.json",
        "kit/.codex-plugin/other.json",
        "app.js",
        "other/skills",
        "dist/fixtures/a.js",
        "fixtures/../app.js",
        "fixtures/.x.js",
    ] {
        let mut bad = m.clone();
        bad["packageFiles"][name] = json!(digest("bad"));
        reject(&bad, "invalid input manifest");
    }
    let mut bad = m.clone();
    bad["fixtures"] = json!({});
    reject(&bad, "skill");
    bad = m.clone();
    bad["packageFiles"]["skills"] = json!(digest("stale"));
    reject(&bad, "digest mismatch");
    fs::remove_file(root.join("skills")).unwrap();
    std::os::unix::fs::symlink("../kit/skills", root.join("skills")).unwrap();
    commit(root);
    bad["packageFiles"]["skills"] = json!(digest("../kit/skills"));
    reject(&bad, "skill");
    fs::remove_file(root.join("skills")).unwrap();
    fs::write(root.join("skills"), "kit/skills").unwrap();
    commit(root);
    reject(&m, "mode");
}

#[test]
fn image_comparison_requires_two_distinct_pins_and_fixed_scope() {
    let dir = project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let same = format!("sha256:{}", "a".repeat(64));
    let other = format!("sha256:{}", "b".repeat(64));
    for (revision, image, flags, reason) in [
        ("HEAD", &*other, vec!["--diagnose"], "full local commit"),
        (head, &*same, vec!["--diagnose"], "distinct image"),
        (head, "python:latest", vec!["--diagnose"], "full image ID"),
        (head, &*other, vec![], "--diagnose"),
        (
            head,
            &*other,
            vec!["--diagnose", "--sandbox-backend", "rootless"],
            "require Docker",
        ),
        (
            head,
            &*other,
            vec!["--diagnose", "--extended-image-check", "--test", "other.py"],
            "one test file",
        ),
        (
            head,
            &*other,
            vec!["--diagnose", "--generated-helpers"],
            "cannot be used with",
        ),
        (
            head,
            &*other,
            vec!["--diagnose", "--probe-fixture", "a=1"],
            "cannot be used with",
        ),
        (
            head,
            &*other,
            vec![
                "--diagnose",
                "--replay-from",
                head,
                "--replay-snapshot-id",
                id,
            ],
            "cannot be used with",
        ),
    ] {
        let mut extra = vec!["--compare-image", image];
        extra.extend(flags);
        let (report, error) = run_at(root, id, &m, false, 2, &extra, revision);
        assert!(report.is_null() && error.contains(reason), "{error}");
    }
    let (report, error) = run_at(root, id, &m, false, 2, &["--extended-image-check"], head);
    assert!(report.is_null() && error.contains("--compare-image"));
}

#[test]
#[ignore = "uses the stock Python and pytest images and a local Docker socket"]
fn image_comparison_keeps_skips_and_tracks_failure_identity() {
    let dir = project();
    let root = dir.path();
    let image = std::env::var("ALCHEMI_PYTEST_IMAGE").unwrap();
    let manifest =
        json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let compare = |body: &str, extended: bool, code: i32| {
        let file = root.join("test_price.py");
        fs::write(&file,format!("import unittest, importlib.util\nextra = importlib.util.find_spec('pytest') is not None\nclass Test(unittest.TestCase):\n{body}\n")).unwrap();
        commit(root);
        let details = plan_details(root);
        let id = details["snapshotId"].as_str().unwrap();
        let head = details["headCommit"].as_str().unwrap();
        fs::write(&file, "raise RuntimeError('PRIVATE_dirty')").unwrap();
        let mut flags = vec!["--compare-image", &image, "--diagnose", "--failure-lines"];
        if extended {
            flags.push("--extended-image-check");
        }
        let (result, _) = run_at(root, id, &manifest, true, code, &flags, head);
        assert_eq!(result["headCommit"], head);
        assert_eq!(result["snapshotId"], id);
        assert_eq!(result["after"]["image"], image);
        assert_eq!(result["extendedImageCheck"], extended);
        assert_eq!(result["verifiedPatch"], false);
        assert_ne!(
            result["before"]["selectionId"],
            result["after"]["selectionId"]
        );
        assert!(result.get("selectionId").is_none() && result.get("tests").is_none());
        for side in ["before", "after"] {
            let file = &result["files"][0][side];
            assert_eq!(file["first"], file["second"]);
            assert!(!file["first"].is_null());
        }
        result
    };
    let skipped = compare(
        r#"    @unittest.skipUnless(extra, 'PRIVATE_reason')
    def test_PRIVATE_skip(self): pass
    def test_PRIVATE_pass(self): pass"#,
        true,
        2,
    );
    assert_eq!(skipped["status"], "unverified");
    assert_eq!(skipped["after"]["status"], "passed");
    let change = &skipped["files"][0]["transitions"];
    assert_eq!(change["fromSkipped"]["passed"], 1);
    assert_eq!(change["fromPassed"]["passed"], 1);
    let exchanged = compare(
        r#"    def test_PRIVATE_first(self): self.assertTrue(extra)
    def test_PRIVATE_second(self): self.assertFalse(extra)"#,
        false,
        1,
    );
    assert_eq!(exchanged["status"], "failed");
    let change = &exchanged["files"][0]["transitions"];
    assert_eq!(change["fromFailed"]["passed"], 1);
    assert_eq!(change["fromPassed"]["failed"], 1);
    let mismatch = compare(
        r#"    def test_PRIVATE_ok(self): pass
    if extra:
        def test_PRIVATE_addition(self): pass"#,
        false,
        2,
    );
    assert_eq!(mismatch["before"]["status"], "passed");
    assert_eq!(mismatch["after"]["status"], "passed");
    assert_eq!(mismatch["status"], "unverified");
    assert!(mismatch["files"][0]["transitions"].is_null());
    let passes = compare("    def test_PRIVATE_all(self): pass", false, 0);
    assert_eq!(passes["status"], "passed");
}

#[test]
fn memory_comparison_requires_explicit_fixed_scope() {
    let dir = project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    for limit in ["512", "4096", "01024", "max"] {
        let (report, error) = run_at(
            root,
            id,
            &m,
            false,
            2,
            &["--compare-memory", limit, "--diagnose"],
            head,
        );
        assert!(
            report.is_null() && error.contains("choose 1024 or 2048"),
            "{error}"
        );
    }
    for (revision, flags, reason) in [
        ("HEAD", vec!["--diagnose"], "full local commit"),
        (head, vec![], "--diagnose"),
        (
            head,
            vec!["--diagnose", "--sandbox-backend", "rootless"],
            "require Docker",
        ),
        (
            head,
            vec!["--diagnose", "--test", "other.py"],
            "one test file",
        ),
        (
            head,
            vec!["--diagnose", "--compare-image", "test"],
            "cannot be used with",
        ),
        (
            head,
            vec!["--diagnose", "--generated-helpers"],
            "cannot be used with",
        ),
        (
            head,
            vec!["--diagnose", "--probe-fixture", "path=hash"],
            "cannot be used with",
        ),
        (
            head,
            vec!["--diagnose", "--extended-image-check"],
            "cannot be used with",
        ),
    ] {
        let mut extra = vec!["--compare-memory", "1024"];
        extra.extend(flags);
        let (report, error) = run_at(root, id, &m, false, 2, &extra, revision);
        assert!(report.is_null() && error.contains(reason), "{error}");
    }
}

#[test]
#[ignore = "uses a local cgroup v2 Docker engine and the stock Python image"]
fn memory_comparison_keeps_failures_and_never_treats_an_assertion_as_an_oom() {
    let dir = project();
    let root = dir.path();
    let manifest =
        json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let compare = |body: &str, limit: &str, code: i32| {
        let file = root.join("test_price.py");
        fs::write(&file,format!("import unittest\nfrom pathlib import Path\nclass Test(unittest.TestCase):\n    def test_PRIVATE_case(self):\n        cap=int(Path('/sys/fs/cgroup/memory.max').read_text()) >> 20\n        {body}\n")).unwrap();
        commit(root);
        let details = plan_details(root);
        let head = details["headCommit"].as_str().unwrap();
        fs::write(&file, "raise ValueError('PRIVATE_dirty')").unwrap();
        let (result, _) = run_at(
            root,
            details["snapshotId"].as_str().unwrap(),
            &manifest,
            true,
            code,
            &["--compare-memory", limit, "--diagnose", "--failure-lines"],
            head,
        );
        assert_eq!(result["kind"], "pythonMemoryComparison");
        assert_eq!(result["verifiedPatch"], false);
        assert!(result.get("selectionId").is_none() && result.get("extendedImageCheck").is_none());
        assert_ne!(
            result["before"]["selectionId"],
            result["after"]["selectionId"]
        );
        assert_eq!(result["before"]["image"], result["after"]["image"]);
        for (side, cap) in [("before", 512), ("after", limit.parse::<i32>().unwrap())] {
            assert_eq!(result["memory"][side]["events"], json!(["quiet", "quiet"]));
            assert_eq!(result["memory"][side]["limitMiB"], cap);
        }
        result
    };
    let failed = compare("self.assertEqual(cap,1024,'PRIVATE_oomKill')", "1024", 1);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["files"][0]["transitions"]["fromFailed"]["passed"], 1);
    assert_eq!(failed["memory"]["assessment"], "inconclusive");
    let clean = compare("self.assertIn(cap,[512,2048])", "2048", 0);
    assert_eq!(clean["memory"]["assessment"], "passedAtBothLimits");
    let skipped = compare("self.skipTest('PRIVATE_reason')", "1024", 2);
    assert_eq!(skipped["status"], "unverified");
    assert_eq!(skipped["memory"]["assessment"], "inconclusive");
}

#[test]
#[ignore = "uses the pinned Python image"]
fn jsonl_requires_manifest_pins_and_preserves_committed_bytes() {
    let dir = project();
    let root = dir.path();
    // Include a malformed record and a missing final newline. The project owns parsing.
    let bytes = "{\"id\":1}\r\nPRIVATE_bad record\n{\"id\":2}";
    fs::write(root.join("stream.jsonl"), bytes).unwrap();
    fs::write(
        root.join("test_price.py"),
        r#"import unittest
from pathlib import Path

class Stream(unittest.TestCase):
    def test_bytes(self):
        self.assertEqual(Path("stream.jsonl").read_bytes(),
                         b'{"id":1}\r\nPRIVATE_bad record\n{"id":2}')
"#,
    )
    .unwrap();
    commit(root);
    let id = plan(root);
    fs::write(root.join("stream.jsonl"), "PRIVATE_dirty").unwrap();
    let mut m = json!({"version":1,"pythonPaths":["test_price.py","src"],"fixtures":{}});
    let check = |m: &Value, code| run(root, &id, &m.to_string(), true, code).0;
    let missing = run_with(
        root,
        &id,
        &m.to_string(),
        true,
        1,
        &[
            "--diagnose",
            "--diagnose-inputs",
            "--probe-fixture",
            &format!("stream.jsonl={}", digest(bytes)),
        ],
    )
    .0;
    assert_eq!(missing["status"], "failed");
    assert_eq!(
        missing["tests"][0]["diagnostics"]["missingInputs"][0]["path"],
        "stream.jsonl"
    );
    assert_eq!(missing["fixtureProbe"]["changes"][0]["nowPassing"], 1);
    assert_eq!(missing["fixtureProbe"]["tests"][0]["status"], "passed");
    m["fixtures"]["stream.jsonl"] = json!(digest(bytes));
    let r = run_with(
        root,
        &id,
        &m.to_string(),
        true,
        0,
        &["--diagnose", "--diagnose-inputs"],
    )
    .0;
    assert_eq!(r["fixtures"], m["fixtures"]);
    // ADR 0103 binds probes separately even with the same staged bytes.
    assert_ne!(r["selectionId"], missing["fixtureProbe"]["selectionId"]);
    assert_eq!(
        r["tests"][0]["first"],
        missing["fixtureProbe"]["tests"][0]["first"]
    );
    assert_ne!(r["selectionId"], missing["selectionId"]);
    assert_eq!(r["tests"][0]["first"], r["tests"][0]["second"]);
    assert_eq!(
        r["tests"][0]["first"]["suiteId"],
        missing["tests"][0]["first"]["suiteId"]
    );
    m["fixtures"]["stream.jsonl"] = json!(digest("PRIVATE_dirty"));
    assert!(check(&m, 2).is_null());
}

#[test]
fn profile_unittest_requires_a_single_pinned_docker_file() {
    let dir = project();
    let root = dir.path();
    let details = plan_details(root);
    let id = details["snapshotId"].as_str().unwrap();
    let head = details["headCommit"].as_str().unwrap();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    for (revision, extra, reason) in [
        ("HEAD", vec!["--diagnose"], "full local commit"),
        (head, vec![], "--diagnose"),
        (
            head,
            vec!["--diagnose", "--sandbox-backend", "rootless"],
            "require Docker",
        ),
        (
            head,
            vec!["--diagnose", "--test", "another.py"],
            "one unittest file",
        ),
        (
            head,
            vec!["--diagnose", "--compare-memory", "1024"],
            "--compare-memory",
        ),
        (
            head,
            vec!["--diagnose", "--compare-generated-helpers"],
            "--compare-generated-helpers",
        ),
        (
            head,
            vec!["--diagnose", "--compare-image", "other"],
            "--compare-image",
        ),
    ] {
        let mut flags = vec!["--profile-unittest"];
        flags.extend(extra);
        let (r, err) = run_at(root, id, &m, false, 2, &flags, revision);
        assert!(
            r.is_null() && err.contains(reason) && !err.contains("unexpected argument"),
            "{err}"
        );
    }
}

#[test]
#[ignore = "requires the local Python image and Docker socket"]
fn profile_unittest_preserves_missing_results_and_failure_evidence() {
    let dir = project();
    let root = dir.path();
    let m = json!({"version":1,"pythonPaths":["src","test_price.py"],"fixtures":{}}).to_string();
    let run_profile = |body: &str, helpers: bool, code: i32| {
        let source = format!(
            "import time, unittest\nclass Test(unittest.TestCase):\n    def test_PRIVATE_a(self): {body}\n    def test_PRIVATE_b(self): {body}\n"
        );
        fs::write(root.join("test_price.py"), source).unwrap();
        commit(root);
        let details = plan_details(root);
        let mut flags = vec!["--profile-unittest", "--diagnose", "--min-tests", "2"];
        if helpers {
            flags.push("--generated-helpers");
        }
        let (r, _) = run_at(
            root,
            details["snapshotId"].as_str().unwrap(),
            &m,
            true,
            code,
            &flags,
            details["headCommit"].as_str().unwrap(),
        );
        assert_eq!(r["kind"], "pythonTimingComparison");
        assert_eq!(r["timing"]["generatedHelpers"], helpers);
        assert_eq!(r["timing"]["profileSeconds"], 120);
        assert_eq!(r["verifiedPatch"], false);
        assert!(!r.to_string().contains("durations"));
        r
    };
    let fast = run_profile("pass", true, 0);
    assert_eq!(fast["timing"]["baselineSeconds"], 60);
    assert_eq!(fast["files"][0]["transitions"]["fromPassed"]["passed"], 2);
    let fail = run_profile("self.fail('PRIVATE_output')", false, 1);
    assert_eq!(fail["status"], "failed");
    assert!(fail["timing"]["lines"].is_null());
    let skip = run_profile("self.skipTest('PRIVATE_reason')", false, 2);
    assert!(skip["timing"]["lines"].is_null());
    let slow = run_profile("time.sleep(3.2)", false, 2);
    assert_eq!(slow["timing"]["baselineSeconds"], 6);
    assert_eq!(slow["status"], "unverified");
    assert_eq!(slow["after"]["status"], "passed");
    let file = &slow["files"][0];
    assert!(file["before"]["first"].is_null() && file["before"]["second"].is_null());
    assert!(file["transitions"].is_null());
    let lines = slow["timing"]["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    for (i, row) in lines.iter().enumerate() {
        assert_eq!(row["line"], i + 3);
        assert_eq!(row["cases"], 1);
        assert_eq!(row["ms"].as_array().unwrap().len(), 2);
        assert!(
            row["ms"]
                .as_array()
                .unwrap()
                .iter()
                .all(|n| n.as_u64().unwrap() >= 3100)
        );
    }
}
