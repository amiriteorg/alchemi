use serde_json::Value;
use std::{fs, path::Path, process::Command};

const PRICE: &str = include_str!("../../../fixtures/bisect/contract.json");
const GOOD: &str = include_str!("../../../fixtures/test-replay/base/price.mjs");
const BAD: &str = include_str!("../../../fixtures/test-replay/change/price.mjs");
const TEST: &str = include_str!("../../../fixtures/test-replay/base/test/price.test.mjs");
const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";

fn command(root: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

fn git(root: &Path, args: &[&str]) -> String {
    let result = command(root, "git").args(args).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn project(spec: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("contract.json"), spec).unwrap();
    git(dir.path(), &["init", "-q", "repo"]);
    dir
}

fn commit(p: &Path, file: &str, content: &str) -> String {
    fs::write(p.join(file), content).unwrap();
    git(p, &["add", "."]);
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "PRIVATE_MESSAGE",
        ],
    );
    git(p, &["rev-parse", "HEAD"])
}

fn bisect(p: &Path, good: &str, key: &str, image: Option<&str>, code: i32) -> Value {
    let (image, socket) = if let Some(var) = image {
        (
            std::env::var(var).unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    } else {
        (
            format!("sha256:{}", "0".repeat(64)),
            "/missing.sock".to_owned(),
        )
    };
    let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args([
            "bisect",
            "--good",
            good,
            "--test",
            key,
            "--spec",
            "../contract.json",
            "--sandbox-image",
            &image,
            "--docker-socket",
            &socket,
        ])
        .output()
        .unwrap();
    let out = String::from_utf8(result.stdout).unwrap();
    let err = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(code), "{err} {out}");
    assert!(!out.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    if out.is_empty() {
        assert_eq!(code, 2);
        return Value::String(err);
    }
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["test"], key);
    assert_eq!(report["image"], image);
    if code == 2 {
        assert!(report["firstBad"].is_null() && report["lastGood"].is_null());
    }
    report
}

#[test]
fn rejects_invalid_range_selector_and_repository_contract_before_execution() {
    let dir = project(PRICE);
    let p = &dir.path().join("repo");
    let good = commit(p, "price.mjs", GOOD);
    let invalid = |rev, key| bisect(p, rev, key, None, 2).as_str().unwrap().to_string();
    assert!(invalid(&good, "PRICE case 1").contains("distinct first-parent"));
    commit(p, "price.mjs", BAD);
    for test in ["PRICE case 0", "PRICE case 1 inputs", "pytest", "npm test"] {
        assert!(invalid(&good, test).contains("select an exact"));
    }
    fs::write(p.join("internal.json"), PRICE).unwrap();
    fs::remove_file(dir.path().join("contract.json")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(p.join("internal.json"), dir.path().join("contract.json"))
            .unwrap();
        assert!(invalid(&good, "PRICE case 1").contains("external contract"));
    }
    for _ in 0..32 {
        commit(p, "price.mjs", BAD);
    }
    assert!(invalid(&good, "PRICE case 1").contains("within 32 steps"));
}

#[test]
#[ignore = "local Node sandbox"]
fn locates_failure_before_a_revert_without_touching_the_worktree_or_index() {
    let dir = project(PRICE);
    let p = &dir.path().join("repo");
    fs::create_dir(p.join("test")).unwrap();
    fs::write(p.join("test/price.test.mjs"), TEST).unwrap();
    let ids = [GOOD, BAD, GOOD, GOOD, BAD].map(|src| commit(p, "price.mjs", src));
    fs::write(p.join("price.mjs"), "PRIVATE_STAGED").unwrap();
    git(p, &["add", "."]);
    fs::write(p.join("price.mjs"), "PRIVATE_UNSTAGED").unwrap();
    let diff = || {
        [
            git(p, &["diff"]),
            git(p, &["diff", "--cached"]),
            git(p, &["rev-parse", "HEAD"]),
        ]
    };
    let before = diff();
    for key in ["PRICE case 1", "node:test"] {
        let r = bisect(p, &ids[0], key, Some(NODE), 0);
        assert_eq!(r["history"], serde_json::json!(ids));
        assert_eq!(r["verdict"], "located");
        assert_eq!(r["firstBad"], ids[1]);
        assert_eq!(r["lastGood"], ids[0]);
        assert_eq!(r["probes"][1]["attempts"], r["probes"][4]["attempts"]);
        assert_eq!(before, diff());
    }
    fs::write(p.join("price.mjs"), BAD).unwrap();
    commit(
        p,
        "test/price.test.mjs",
        &TEST.replace("bulk discount", "PRIVATE_CHANGED"),
    );
    let r = bisect(p, &ids[0], "node:test", Some(NODE), 2);
    assert_eq!(r["verdict"], "suite-changed");
}

#[test]
#[ignore = "local Node sandbox"]
fn missing_export_cannot_be_blamed_for_a_mismatch() {
    let dir = project(PRICE);
    let p = &dir.path().join("repo");
    let good = commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", "export const missing=1;");
    commit(p, "price.mjs", BAD);
    let r = bisect(p, &good, "PRICE case 1", Some(NODE), 2);
    assert_eq!(r["verdict"], "incomplete");
}

#[test]
#[ignore = "local Python, Node and browser sandboxes"]
fn observes_python_http_and_browser_signals() {
    for (image, key, spec, file, source, from, to, signal) in [
        (
            "ALCHEMI_PYTHON_IMAGE",
            "PRICE case 1",
            r#"{"version":1,"runtime":"python","requirements":[{"id":"PRICE","title":"PRIVATE_TITLE","cases":[{"module":"price.py","export":"price","args":[10],"expect":40}]}]}"#,
            "price.py",
            "def price(n): return 4*n",
            "4*n",
            "5*n",
            "output-mismatch",
        ),
        (
            NODE,
            "CART api 1 step 1",
            r#"{"version":1,"requirements":[{"id":"CART","title":"PRIVATE_TITLE","api":[{"module":"api.mjs","export":"handler","steps":[{"method":"GET","path":"/PRIVATE_PATH","expect":{"status":204,"empty":true}}]}]}]}"#,
            "api.mjs",
            "export function handler(req,res) { res.writeHead(204).end(); }",
            "204",
            "404",
            "response-mismatch",
        ),
        (
            "ALCHEMI_BROWSER_IMAGE",
            "HOME journey 1",
            r#"{"version":1,"requirements":[{"id":"HOME","title":"PRIVATE_TITLE","journeys":[{"page":"index.html","viewport":"mobile","steps":[],"expect":[{"id":"result","text":"PRIVATE_READY"}]}]}]}"#,
            "index.html",
            "<!doctype html><html lang=en><meta name=viewport content='width=device-width, initial-scale=1'><title>Home</title><h1>Home</h1><main id=result>PRIVATE_READY</main></html>",
            "PRIVATE_READY",
            "PRIVATE_BAD",
            "journey-mismatch",
        ),
    ] {
        let dir = project(spec);
        let p = &dir.path().join("repo");
        let good = commit(p, file, source);
        let bad = commit(p, file, &source.replace(from, to));
        let r = bisect(p, &good, key, Some(image), 0);
        assert_eq!(r["firstBad"], bad);
        assert_eq!(r["probes"][1]["attempts"][1]["signal"], signal);
    }
}

#[test]
#[ignore = "local unittest and pytest sandboxes"]
fn changing_which_python_test_failed_prevents_attribution() {
    for (framework, image) in [
        ("unittest", "ALCHEMI_PYTHON_IMAGE"),
        ("pytest", "ALCHEMI_PYTEST_IMAGE"),
    ] {
        let contract = serde_json::json!({"version":1,"runtime":"python","pythonTests":framework,
            "requirements":[{"id":"PRICE","title":"Small orders","cases":[{"module":"price.py","export":"price","args":[9],"expect":45}]}]});
        let dir = project(&contract.to_string());
        let p = &dir.path().join("repo");
        fs::write(p.join("test_price.py"), "import unittest\nfrom price import price\nclass Order(unittest.TestCase):\n    def test_PRIVATE_price(self):\n        self.assertEqual(price(10), 40)\n    def test_small(self):\n        self.assertEqual(price(9), 45)\n").unwrap();
        let good = commit(
            p,
            "price.py",
            "def price(n): return n * (4 if n >= 10 else 5)\n",
        );
        commit(p, "price.py", "def price(n): return n * 4\n");
        commit(p, "price.py", "def price(n): return n * 5\n");
        let r = bisect(p, &good, framework, Some(image), 2);
        assert_eq!(r["verdict"], "failure-changed");
        let tip = &r["probes"][1]["attempts"][0]["suite"];
        let middle = &r["probes"][2]["attempts"][0]["suite"];
        assert_eq!(tip["failed"], 1);
        assert_eq!(middle["failed"], 1);
        assert_ne!(tip["failureId"], middle["failureId"]);
    }
}
