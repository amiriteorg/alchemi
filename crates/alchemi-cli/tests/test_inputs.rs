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

fn plan(root: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("test-plan")
        .arg(root)
        .args(["--head", "HEAD", "--focus", "test_price.py"])
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn run(root: &Path, snapshot: &str, manifest: &str, live: bool, code: i32) -> (Value, String) {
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
            "HEAD",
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
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(manifest.as_bytes())
        .unwrap();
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
