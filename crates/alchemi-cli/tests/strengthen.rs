use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{TempDir, tempdir};

fn path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn copy(name: &str) -> TempDir {
    fn tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let item = entry.unwrap();
            let dest = to.join(item.file_name());
            if item.file_type().unwrap().is_dir() {
                tree(&item.path(), &dest);
            } else {
                fs::copy(item.path(), dest).unwrap();
            }
        }
    }
    let dir = tempdir().unwrap();
    tree(&path(name), dir.path());
    dir
}

const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const PY: &str = "ALCHEMI_PYTHON_IMAGE";
const PYTEST: &str = "ALCHEMI_PYTEST_IMAGE";

fn run(
    root: &Path,
    op: &str,
    image: &str,
    format: &str,
    limit: &str,
    extra: &[&str],
    exit: i32,
) -> String {
    let (image, socket) = if image.is_empty() {
        (
            format!("sha256:{}", "0".repeat(64)),
            "/tmp/no-alchemi-engine.sock".into(),
        )
    } else {
        (
            std::env::var(image).unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    };
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg(op)
        .arg(root)
        .args([
            "--sandbox-image",
            &image,
            "--docker-socket",
            &socket,
            "--limit",
            limit,
            "--format",
            format,
        ])
        .args(extra)
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(exit), "{err} {text}");
    assert!(!err.contains("PRIVATE_"));
    if format != "patch" {
        assert!(!text.contains("PRIVATE_"));
    }
    if format == "patch" && exit != 0 {
        assert!(text.is_empty());
    }
    text
}

fn apply(dir: &TempDir, patch: &str) {
    let file = dir.path().join("candidate.patch");
    fs::write(&file, patch).unwrap();
    for check in [true, false] {
        let mut git = Command::new("git");
        git.current_dir(dir.path()).arg("apply");
        if check {
            git.arg("--check");
        }
        assert!(git.arg(&file).status().unwrap().success());
    }
}

#[test]
fn no_patch_for_stale_inputs_missing_runtime_or_invalid_options() {
    let root = path("challenge-discount");
    for extra in [
        vec![],
        vec!["--snapshot", "stale"],
        vec!["--diff", "MATTERS"],
    ] {
        run(&root, "strengthen", "", "patch", "1", &extra, 2);
    }
    run(&root, "strengthen", "", "patch", "0", &[], 2);
    run(&root, "strengthen", "", "patch", "17", &[], 2);
    run(&root, "strengthen", "", "invalid-format", "1", &[], 2);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn applied_tests_reproduce_the_evidence_on_the_same_sample() {
    let dir = copy("challenge-discount");
    let root = dir.path();
    let file = root.join("alchemi.audit.json");
    let mut contract: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let req = &mut contract["requirements"][0];
    req["title"] = json!("PRIVATE_TITLE");
    req["cases"][0]["args"] = json!([10, "PRIVATE_INPUT\n\" ); throw new Error(); //"]);
    fs::write(&file, contract.to_string()).unwrap();
    let proof: Value =
        serde_json::from_str(&run(root, "strengthen", NODE, "json", "3", &[], 0)).unwrap();
    assert_eq!(proof["verified"], true);
    assert_eq!(proof["before"]["summary"]["detected"], 2);
    assert_eq!(proof["after"]["summary"]["detected"], 3);
    assert_eq!(proof["tests"][0]["witnesses"], json!(["BULK case 1"]));
    assert_eq!(proof["tests"][0]["controls"][1]["status"], "failed");
    assert_eq!(proof["replays"][0]["controls"][1]["status"], "passed");
    let test = root.join(proof["tests"][0]["file"].as_str().unwrap());
    assert!(!test.exists());
    let snapshot = proof["before"]["snapshotId"].as_str().unwrap();
    let patch = run(
        root,
        "strengthen",
        NODE,
        "patch",
        "3",
        &["--snapshot", snapshot],
        0,
    );
    assert_eq!(proof["diffId"], alchemi_core::fingerprint([patch.as_str()]));
    assert!(patch.contains("PRIVATE_INPUT") && !patch.contains("PRIVATE_TITLE"));
    assert_eq!(patch.matches("--- /dev/null").count(), 1);
    assert!(!test.exists());
    apply(&dir, &patch);
    let after: Value =
        serde_json::from_str(&run(root, "challenge", NODE, "json", "3", &[], 0)).unwrap();
    assert_eq!(proof["after"], after);
    run(
        root,
        "strengthen",
        NODE,
        "patch",
        "1",
        &["--snapshot", snapshot],
        2,
    );
    run(root, "strengthen", NODE, "patch", "1", &[], 1);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_suite_that_ignores_new_files_cannot_release_a_patch() {
    let dir = copy("challenge-discount");
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"node --test test/price.test.mjs"}}"#,
    )
    .unwrap();
    let report: Value =
        serde_json::from_str(&run(dir.path(), "strengthen", NODE, "json", "1", &[], 1)).unwrap();
    assert_eq!(report["tests"][0]["controls"][0]["status"], "passed");
    assert_eq!(report["verified"], false);
    assert!(report["diffId"].is_null());
    run(dir.path(), "strengthen", NODE, "patch", "1", &[], 1);
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn expanded_python_suite_collects_one_new_test_and_keeps_stable_ids() {
    let dir = copy("python-library");
    for (framework, image) in [("unittest", PY), ("pytest", PYTEST)] {
        let file = dir.path().join("alchemi.audit.json");
        let text = fs::read_to_string(&file)
            .unwrap()
            .replace("unittest", framework);
        fs::write(file, text).unwrap();
        let proof: Value =
            serde_json::from_str(&run(dir.path(), "strengthen", image, "json", "1", &[], 0))
                .unwrap();
        assert_eq!(proof["verified"], true);
        assert_eq!(
            proof["retainedSuiteId"],
            proof["before"]["baseline"][0]["suiteId"]
        );
        assert_eq!(proof["originalCount"], 2);
        assert_eq!(proof["candidateCount"], 3);
        let suite = &proof["after"]["baseline"][0]["suiteId"];
        assert_ne!(suite, &proof["before"]["baseline"][0]["suiteId"]);
        for group in ["tests", "replays"] {
            for c in proof[group][0]["controls"].as_array().unwrap() {
                assert_eq!(c["suite"]["framework"], framework);
                assert_eq!(&c["suite"]["id"], suite);
                assert_eq!(c["suite"]["collected"], 3);
                assert_eq!(c["suite"]["skipped"], 0);
            }
        }
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn one_http_test_replays_several_steps_and_combines_with_a_checklist_case() {
    let dir = copy("audit-api");
    let root = dir.path();
    let cart = root.join("src/cart.mjs");
    fs::write(
        &cart,
        fs::read_to_string(&cart).unwrap().replace("< 4", "<= 4"),
    )
    .unwrap();
    let checklist = path("checklists/minimum.md");
    let proof: Value = serde_json::from_str(&run(
        root,
        "strengthen",
        NODE,
        "json",
        "3",
        &["--checklist", checklist.to_str().unwrap()],
        0,
    ))
    .unwrap();
    assert_eq!(proof["before"]["summary"]["detected"], 1);
    assert_eq!(proof["before"]["summary"]["confirmedGaps"], 2);
    assert_eq!(proof["after"]["summary"]["detected"], 3);
    assert_eq!(proof["tests"].as_array().unwrap().len(), 2);
    assert_eq!(proof["replays"].as_array().unwrap().len(), 2);
    assert!(
        proof["tests"][0]["witnesses"]
            .as_array()
            .unwrap()
            .contains(&json!("CART api 1 step 3"))
    );
    assert_eq!(proof["tests"][1]["witnesses"], json!(["MINIMUM case 1"]));
    assert!(!proof.to_string().contains("/cart\""));
}

#[test]
#[ignore = "uses the pinned Python image"]
fn wsgi_patch_detects_the_missed_status_without_disclosing_the_answer() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("app.py"),
        r#"def app(environ, start_response):
    status = "200 OK" if int(environ["PATH_INFO"][1:]) >= 3 else "400 Bad Request"
    start_response(status, [("Content-Type","application/json")])
    return [b'"PRIVATE_OUTPUT"']
"#,
    )
    .unwrap();
    fs::write(root.join("test_app.py"),"import unittest\nfrom app import app\nclass Basic(unittest.TestCase):\n    def test_handler(self):\n        self.assertTrue(callable(app))\n").unwrap();
    fs::write(root.join("alchemi.audit.json"),json!({"version":1,"runtime":"python","pythonTests":"unittest",
        "requirements":[{"id":"LIMIT","title":"PRIVATE_TITLE","api":[{"module":"app.py","export":"app",
        "steps":[{"method":"GET","path":"/3","expect":{"status":200,"json":"PRIVATE_OUTPUT"}}]}]}]}).to_string()).unwrap();
    let patch = run(root, "strengthen", PY, "patch", "1", &[], 0);
    assert!(!patch.contains("PRIVATE_"));
    apply(&dir, &patch);
    let after: Value =
        serde_json::from_str(&run(root, "challenge", PY, "json", "1", &[], 0)).unwrap();
    assert_eq!(after["summary"]["detected"], 1);
}

#[test]
#[ignore = "uses the pinned Python image"]
fn swapping_out_an_old_test_without_changing_the_count_blocks_export() {
    let dir = copy("python-library");
    let file = dir.path().join("tests/test_checkout.py");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(
        file,
        original
            + r#"
from pathlib import Path
if list(Path(".").glob("test_alchemi_*.py")):
    del CheckoutTests.test_short_loan
    CheckoutTests.test_placeholder = lambda self: self.assertTrue(True)
"#,
    )
    .unwrap();
    run(dir.path(), "strengthen", PY, "patch", "1", &[], 2);
}
