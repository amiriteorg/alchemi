use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn invoke(root: &Path, op: &str, args: &[&str], code: i32) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    let out = cmd.arg(op).arg(root).args(args).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    if text.is_empty() {
        assert_eq!(code, 2);
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    }
}

fn plan(root: &Path) -> String {
    invoke(root, "test-plan", &["--focus", "test_price.py"], 0)["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn run(
    root: &Path,
    snapshot: &str,
    framework: &str,
    tests: &[&str],
    args: &[&str],
    code: i32,
) -> Value {
    let image = std::env::var(if framework == "pytest" {
        "ALCHEMI_PYTEST_IMAGE"
    } else {
        "ALCHEMI_PYTHON_IMAGE"
    })
    .unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let mut flags = vec![
        "--snapshot-id",
        snapshot,
        "--framework",
        framework,
        "--sandbox-image",
        &image,
        "--docker-socket",
        &socket,
    ];
    for test in tests {
        flags.extend(["--test", test]);
    }
    flags.extend_from_slice(args);
    invoke(root, "run-tests", &flags, code)
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn selected_files_require_matching_real_collections_in_fresh_guests() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/amount.py"), "value = 7\n").unwrap();
    fs::write(p.join("pyproject.toml"), "# PRIVATE_metadata").unwrap();
    fs::write(
        p.join("test_price.py"),
        r#"from pathlib import Path
import unittest
from amount import value

class Price(unittest.TestCase):
    def test_value(self):
        print("PRIVATE_log")
        self.assertEqual(value, 7, "PRIVATE_assertion")
        self.assertFalse(Path("pyproject.toml").exists())
        self.assertFalse(Path("marker").exists())
        Path("marker").touch()
"#,
    )
    .unwrap();
    fs::write(
        p.join("test_broken.py"),
        "raise RuntimeError('PRIVATE_other')\n",
    )
    .unwrap();
    fs::write(p.join("test_empty.py"), "value=42\n").unwrap();
    fs::write(p.join("test_skip.py"),"import unittest\nclass Case(unittest.TestCase):\n @unittest.skip('PRIVATE_skip')\n def test_skip(self): pass\n").unwrap();
    let snapshot = plan(p);
    for fw in ["unittest", "pytest"] {
        let flags = ["--python-root", "src"];
        let tests = ["test_price.py"];
        let r = run(p, &snapshot, fw, &tests, &flags, 0);
        assert_eq!(r["status"], "passed");
        assert_eq!(r["snapshotId"], snapshot);
        assert_eq!(r["tests"][0]["first"], r["tests"][0]["second"]);
        assert_eq!(r["tests"][0]["first"]["collected"], 1);
        assert!(!p.join("marker").exists());
        let lost = run(p, &snapshot, fw, &tests, &[], 2);
        assert_eq!(lost["status"], "unverified");
        let under = run(
            p,
            &snapshot,
            fw,
            &tests,
            &["--python-root", "src", "--min-tests", "2"],
            2,
        );
        assert_ne!(under["selectionId"], r["selectionId"]);
        assert_eq!(under["status"], "unverified");
        let empty = run(
            p,
            &snapshot,
            fw,
            &["test_empty.py", "test_skip.py", "test_price.py"],
            &flags,
            2,
        );
        assert_eq!(empty["tests"][0]["status"], "unverified");
        assert_eq!(empty["tests"][1]["status"], "passed");
        assert_eq!(empty["tests"][2]["first"]["skipped"], 1);
        assert_eq!(empty["tests"][2]["status"], "unverified");
    }
    fs::write(p.join("src/amount.py"), "value = 8\n").unwrap();
    assert!(
        run(
            p,
            &snapshot,
            "unittest",
            &["test_price.py"],
            &["--python-root", "src"],
            2
        )
        .is_null()
    );
    let current = plan(p);
    for fw in ["unittest", "pytest"] {
        let r = run(
            p,
            &current,
            fw,
            &["test_price.py"],
            &["--python-root", "src"],
            1,
        );
        assert_eq!(r["status"], "failed");
        let trial = &r["tests"][0];
        assert_eq!(trial["first"]["failed"], 1);
        assert_eq!(trial["first"]["failureId"].as_str().unwrap().len(), 64);
        assert_eq!(trial["first"], trial["second"]);
    }
}

#[test]
fn rejects_partial_or_unsupported_selections_before_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("test_price.py"), "").unwrap();
    fs::write(p.join("amount.py"), "").unwrap();
    fs::write(p.join("test_price.js"), "").unwrap();
    let snapshot = plan(p);
    let image = format!("sha256:{}", "a".repeat(64));
    let socket = tmp.path().join("not-a-socket");
    for extra in [
        vec![],
        vec!["--test=amount.py"],
        vec!["--test=test_price.js"],
        vec!["--test=test_price.py", "--test=test_price.py"],
        vec!["--test=test_price.py", "--test=missing.py"],
        vec!["--test=test_price.py", "--python-root=.."],
        vec!["--test=test_price.py", "--python-root=absent"],
        vec!["--test=test_price.py", "--min-tests=0"],
    ] {
        let mut flags = vec![
            "--snapshot-id",
            &snapshot,
            "--framework",
            "pytest",
            "--sandbox-image",
            &image,
            "--docker-socket",
            socket.to_str().unwrap(),
        ];
        flags.extend(extra);
        assert!(invoke(p, "run-tests", &flags, 2).is_null());
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn committed_data_is_explicit_pinned_and_independent_of_dirty_files() {
    use alchemi_core::strengthen::digest;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(p).args(args).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    fs::write(
        p.join("test_price.py"),
        r#"from pathlib import Path
import unittest
class Prices(unittest.TestCase):
    def test_import(self):
        self.assertEqual(Path("prices.json").read_text(), "[5]")
        self.assertEqual(Path("tasks.order").read_text(), "PRIVATE_task")
        self.assertFalse(Path("unselected.txt").exists())
"#,
    )
    .unwrap();
    fs::write(p.join("prices.json"), "[5]").unwrap();
    fs::write(p.join("tasks.order"), "PRIVATE_task").unwrap();
    fs::write(p.join("unselected.txt"), "PRIVATE_other").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("prices.json", p.join("link.json")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    let sha = git(&["rev-parse", "HEAD"]);
    let id = invoke(
        p,
        "test-plan",
        &["--head", "HEAD", "--focus=test_price.py"],
        0,
    )["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(p.join("prices.json"), "[6]").unwrap();
    fs::write(
        p.join("test_price.py"),
        "raise RuntimeError('PRIVATE_dirty')",
    )
    .unwrap();
    let price = format!("prices.json={}", digest("[5]"));
    let order = format!("tasks.order={}", digest("PRIVATE_task"));
    let args = ["--head", "HEAD", "--fixture", &price, "--fixture", &order];
    let check = |flags: &[&str], code| run(p, &id, "unittest", &["test_price.py"], flags, code);
    let r = check(&args, 0);
    assert_eq!(r["headCommit"], sha);
    assert_eq!(r["fixtures"]["tasks.order"], digest("PRIVATE_task"));
    assert_eq!(r["tests"][0]["first"]["collected"], 1);
    let lost = check(&args[..4], 1);
    assert_eq!(lost["tests"][0]["first"]["failed"], 1);
    assert_ne!(lost["selectionId"], r["selectionId"]);
    assert_eq!(lost["snapshotId"], r["snapshotId"]);
    for bad in [
        "prices.json",
        "link.json",
        "missing.json",
        "../prices.json",
        ".hidden.txt",
        "package.json",
        "test_price.py",
    ] {
        let pin = format!(
            "{bad}={}",
            digest(if bad == "prices.json" { "[6]" } else { "[5]" })
        );
        assert!(check(&["--head", "HEAD", "--fixture", &pin], 2).is_null());
    }
    assert!(check(&["--fixture", &price], 2).is_null());
    assert!(
        check(
            &["--head", "HEAD", "--fixture", &price, "--fixture", &price],
            2
        )
        .is_null()
    );
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn diagnose_reports_only_repeated_failure_categories() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("test_price.py"),
        r#"import unittest
from pathlib import Path
class Case(unittest.TestCase):
    def test_PRIVATE_assertion(self):
        self.fail("PRIVATE_text")
    def test_missing(self):
        Path("PRIVATE_path").read_text()
    def test_import(self):
        import PRIVATE_unavailable_dependency
    def test_other(self):
        raise ValueError("PRIVATE_prose")
    @unittest.skip("PRIVATE_reason")
    def test_skip(self): pass
"#,
    )
    .unwrap();
    let id = plan(p);
    for fw in ["unittest", "pytest"] {
        let run_case = |flags: &[&str]| run(p, &id, fw, &["test_price.py"], flags, 2);
        let plain = run_case(&[]);
        assert!(plain["tests"][0].get("diagnostics").is_none());
        let report = run_case(&["--diagnose"]);
        assert_eq!(report["diagnose"], true);
        assert_ne!(plain["selectionId"], report["selectionId"]);
        let row = &report["tests"][0];
        assert_eq!(row["first"], plain["tests"][0]["first"]);
        assert_eq!(row["first"], row["second"]);
        assert_eq!(row["status"], "unverified");
        let diag = &row["diagnostics"];
        assert_eq!(diag["state"], "repeated");
        assert_eq!(diag["failures"]["assertion"], 1);
        assert_eq!(diag["failures"]["missingFile"], 1);
        assert_eq!(diag["failures"]["import"], 1);
        assert_eq!(diag["failures"]["other"], 1);
        assert!(diag["next"].as_array().unwrap().len() >= 5);
    }
    fs::write(
        p.join("test_price.py"),
        r#"import unittest
class Case(unittest.TestCase):
    def test_multiple(self):
        with self.subTest(i=1): self.fail("PRIVATE_text")
        with self.subTest(i=2): raise PermissionError("PRIVATE_path")
"#,
    )
    .unwrap();
    let subtests = run(
        p,
        &plan(p),
        "unittest",
        &["test_price.py"],
        &["--diagnose"],
        1,
    );
    assert_eq!(subtests["tests"][0]["first"]["failed"], 1);
    assert_eq!(
        subtests["tests"][0]["diagnostics"]["failures"]["multiple"],
        1
    );
    fs::write(
        p.join("test_price.py"),
        r#"import pytest
import subprocess

@pytest.fixture
def broken():
    raise FileNotFoundError("PRIVATE_fixture")

def test_setup(broken): pass
def test_command(): raise subprocess.CalledProcessError(1, "PRIVATE_command")
def test_deadline(): raise subprocess.TimeoutExpired("PRIVATE_command", 3)
def test_permissions(): raise PermissionError("PRIVATE_permission")
"#,
    )
    .unwrap();
    let native = run(
        p,
        &plan(p),
        "pytest",
        &["test_price.py"],
        &["--diagnose"],
        1,
    );
    assert_eq!(
        native["tests"][0]["diagnostics"]["failures"],
        serde_json::json!({"missingFile":1,"process":1,"timeout":1,"permission":1})
    );
    fs::write(p.join("test_price.py"), "import PRIVATE_missing\n").unwrap();
    for fw in ["pytest", "unittest"] {
        let broken = run(p, &plan(p), fw, &["test_price.py"], &["--diagnose"], 2);
        let diag = &broken["tests"][0]["diagnostics"];
        assert_eq!(diag["state"], "incomplete");
        assert!(diag["failures"].as_object().unwrap().is_empty());
    }
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn missing_inputs_are_correlated_to_committed_names_only() {
    use alchemi_core::strengthen::digest;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        assert!(cmd.current_dir(p).args(args).status().unwrap().success());
    };
    fs::write(
        p.join("test_price.py"),
        r#"from pathlib import Path
import unittest
class Prices(unittest.TestCase):
    def test_asset(self):
        Path("price.txt").read_text()
    def test_absolute(self):
        Path("/work/price.txt").read_text()
    def test_private(self):
        Path("PRIVATE_untracked.txt").read_text()
    def test_hidden(self):
        Path(".PRIVATE_hidden.txt").read_text()
    def test_other_root(self):
        Path("/tmp/price.txt").read_text()
    def test_symlink(self):
        Path("PRIVATE_link.txt").read_text()
    def test_helper(self):
        Path("helper.sh").read_text()
    def test_unsupported(self):
        Path("setup.env").read_text()
"#,
    )
    .unwrap();
    for file in [
        "price.txt",
        ".PRIVATE_hidden.txt",
        "setup.env",
        "helper.sh",
        "PRIVATE_unused.json",
    ] {
        fs::write(p.join(file), "PRIVATE_bytes").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink("price.txt", p.join("PRIVATE_link.txt")).unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    fs::write(p.join("PRIVATE_untracked.txt"), "PRIVATE_dirty").unwrap();
    fs::remove_file(p.join("price.txt")).unwrap();
    let id = invoke(
        p,
        "test-plan",
        &["--head", "HEAD", "--focus=test_price.py"],
        0,
    )["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned();
    for fw in ["unittest", "pytest"] {
        let flags = ["--head", "HEAD", "--diagnose", "--diagnose-inputs"];
        let check = |args: &[&str]| run(p, &id, fw, &["test_price.py"], args, 1);
        let before = check(&flags[..3]);
        assert!(before.get("diagnoseInputs").is_none());
        assert!(
            before["tests"][0]["diagnostics"]
                .get("missingInputs")
                .is_none()
        );
        let report = check(&flags);
        assert_eq!(report["diagnoseInputs"], true);
        assert_ne!(before["selectionId"], report["selectionId"]);
        let row = &report["tests"][0];
        assert_eq!(row["first"], before["tests"][0]["first"]);
        assert_eq!(row["first"], row["second"]);
        assert_eq!(row["first"]["failed"], 8);
        assert_eq!(
            row["diagnostics"]["missingInputs"],
            serde_json::json!([
                {"path":"helper.sh","kind":"shellSource","count":1},
                {"path":"price.txt","kind":"fixture","count":2},
                {"path":"setup.env","kind":"unsupported","count":1}
            ])
        );
        let pin = format!("price.txt={}", digest("PRIVATE_bytes"));
        let mut args = flags.to_vec();
        args.extend(["--fixture", &pin]);
        let supplied = check(&args);
        let recheck = &supplied["tests"][0];
        assert_eq!(row["first"]["suiteId"], recheck["first"]["suiteId"]);
        assert_eq!(recheck["first"]["failed"], 6);
        assert_eq!(
            recheck["diagnostics"]["missingInputs"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}

fn commit_fixture(p: &Path, focus: &str) -> (String, String) {
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(p).args(args).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    let sha = git(&["rev-parse", "HEAD"]);
    let snapshot = invoke(p, "test-plan", &["--head", &sha, "--focus", focus], 0)["snapshotId"]
        .as_str()
        .unwrap()
        .to_owned();
    (sha, snapshot)
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn original_assertions_survive_edited_tests_and_helpers() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    let commit = || commit_fixture(p, "test_price.py");
    fs::create_dir(p.join("tests")).unwrap();
    fs::write(p.join("tests/__init__.py"), "").unwrap();
    fs::write(p.join("tests/helper.py"), "expected=7\n").unwrap();
    fs::write(p.join("price.py"), "value=7\n").unwrap();
    let test = "import unittest\nfrom price import value\nfrom tests.helper import expected\nclass Case(unittest.TestCase):\n def test_PRIVATE_price(self): self.assertEqual(value,expected,'PRIVATE_message')\n";
    fs::write(p.join("test_price.py"), test).unwrap();
    let (base, id) = commit();
    fs::write(p.join("price.py"), "value=8\n").unwrap();
    fs::write(p.join("tests/helper.py"), "expected=8\n").unwrap();
    let helper = commit();
    fs::remove_file(p.join("tests/helper.py")).unwrap();
    fs::write(p.join("tests/__init__.py"), "from . import other\n").unwrap();
    fs::write(p.join("tests/other.py"), "expected=8\n").unwrap();
    fs::write(
        p.join("test_price.py"),
        test.replace("tests.helper", "tests.other")
            .replace("value,expected", "value,8"),
    )
    .unwrap();
    let edited = commit();
    fs::write(p.join("price.py"), "value=7\n").unwrap();
    fs::write(
        p.join("test_price.py"),
        test.replace("tests.helper", "tests.other")
            .replace("value,expected", "value,7"),
    )
    .unwrap();
    let fixed = commit();
    fs::write(
        p.join("test_price.py"),
        test.replace("tests.helper", "tests.other")
            .replace("value,expected", "value,7")
            .replace("test_PRIVATE_price", "test_PRIVATE_changed"),
    )
    .unwrap();
    let renamed = commit();
    fs::write(p.join("test_price.py"), "raise Exception('PRIVATE_dirty')").unwrap();
    for fw in ["unittest", "pytest"] {
        for (revision, expected, code) in [
            (&helper, "failed", 1),
            (&edited, "failed", 1),
            (&fixed, "passed", 0),
        ] {
            let args = [
                "--head",
                &revision.0,
                "--diagnose",
                "--diagnose-inputs",
                "--replay-from",
                &base,
                "--replay-snapshot-id",
                &id,
            ];
            let check =
                |flags: &[&str], code| run(p, &revision.1, fw, &["test_price.py"], flags, code);
            let current = check(&args[..4], 0);
            assert!(current.get("testReplay").is_none());
            let replay = check(&args, code);
            assert_eq!(current["tests"], replay["tests"]);
            assert_ne!(current["selectionId"], replay["selectionId"]);
            let evidence = &replay["testReplay"];
            assert_eq!(evidence["baseCommit"], base);
            assert_eq!(evidence["baseSnapshotId"], id);
            assert_eq!(evidence["control"]["tests"][0]["status"], "passed");
            assert_eq!(evidence["original"]["tests"][0]["status"], expected);
            assert_eq!(
                evidence["original"]["tests"][0]["first"],
                evidence["original"]["tests"][0]["second"]
            );
            assert_eq!(
                evidence["original"]["tests"][0]["first"]["suiteId"],
                current["tests"][0]["first"]["suiteId"]
            );
            assert_eq!(replay["status"], expected);
            if revision == &helper {
                assert_eq!(evidence["files"], serde_json::json!(["tests/helper.py"]));
            } else {
                assert_eq!(
                    evidence["files"],
                    serde_json::json!([
                        "test_price.py",
                        "tests/__init__.py",
                        "tests/helper.py",
                        "tests/other.py"
                    ])
                );
            }
        }
    }
    let replay = |revision: &(String, String), code| {
        run(
            p,
            &revision.1,
            "unittest",
            &["test_price.py"],
            &[
                "--head",
                &revision.0,
                "--diagnose",
                "--replay-from",
                &base,
                "--replay-snapshot-id",
                &id,
            ],
            code,
        )
    };
    let unchanged = replay(&(base.clone(), id.clone()), 0);
    assert_eq!(unchanged["testReplay"]["files"], serde_json::json!([]));
    assert!(unchanged["testReplay"].get("control").is_none());
    let altered = replay(&renamed, 2);
    assert_eq!(altered["tests"][0]["status"], "passed");
    assert_eq!(
        altered["testReplay"]["original"]["tests"][0]["status"],
        "passed"
    );
    assert_eq!(altered["status"], "unverified");
    let flags = [
        "--head",
        &fixed.0,
        "--diagnose",
        "--replay-from",
        &base,
        "--replay-snapshot-id",
        &edited.1,
    ];
    let stale = run(p, &fixed.1, "unittest", &["test_price.py"], &flags, 2);
    assert!(stale.get("tests").is_none());
    assert_eq!(fs::read_to_string(p.join("price.py")).unwrap(), "value=7\n");
    assert!(
        fs::read_to_string(p.join("test_price.py"))
            .unwrap()
            .contains("PRIVATE_dirty")
    );
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn failure_lines_are_relative_to_the_committed_test_only() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .current_dir(p)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
    };
    fs::write(
        p.join("helper.py"),
        "def fail(): raise FileNotFoundError('PRIVATE_name')\n",
    )
    .unwrap();
    fs::write(
        p.join("test_price.py"),
        r#"import unittest
from helper import fail
class Case(unittest.TestCase):
    def check(self): self.fail("PRIVATE_text")
    def test_PRIVATE_price(self): self.check()
    def test_second(self): self.check()
    def test_io(self): fail()
    if "pytest" not in __import__("sys").modules:
        def test_ambiguous(self):
            with self.subTest(i=1): self.fail("PRIVATE_first")
            with self.subTest(i=2): self.fail("PRIVATE_second")
"#,
    )
    .unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    let id = plan(p);
    fs::write(p.join("test_price.py"), "raise Exception('PRIVATE_dirty')").unwrap();
    for fw in ["unittest", "pytest"] {
        let check = |args: &[&str], code| run(p, &id, fw, &["test_price.py"], args, code);
        let plain = check(&["--head", "HEAD", "--diagnose"], 1);
        assert!(plain.get("failureLines").is_none());
        assert!(plain["tests"][0]["diagnostics"].get("lines").is_none());
        let report = check(&["--head", "HEAD", "--diagnose", "--failure-lines"], 1);
        assert_ne!(plain["selectionId"], report["selectionId"]);
        assert_eq!(report["failureLines"], true);
        assert_eq!(report["tests"][0]["first"], plain["tests"][0]["first"]);
        assert_eq!(
            report["tests"][0]["diagnostics"]["lines"],
            serde_json::json!([
                {"line":4,"kind":"assertion","count":2},
                {"line":7,"kind":"missingFile","count":1}
            ])
        );
        assert!(check(&["--head", "HEAD", "--failure-lines"], 2).is_null());
        assert!(check(&["--diagnose", "--failure-lines"], 2).is_null());
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn module_collision_selected_unittest_repeats_the_requested_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let test = "site/test_price.py";
    fs::create_dir(root.join("site")).unwrap();
    fs::write(root.join("site/amount.py"), "value = 7\n").unwrap();
    fs::write(
        root.join(test),
        r#"import unittest
from .amount import value
class Price(unittest.TestCase):
    def test_PRIVATE_price(self):
        self.assertEqual(value, 7)
"#,
    )
    .unwrap();
    let check = |code| {
        let plan = invoke(root, "test-plan", &["--focus", test], 0);
        let id = plan["snapshotId"].as_str().unwrap();
        let r = run(root, id, "unittest", &[test], &["--diagnose"], code);
        let row = &r["tests"][0];
        assert_eq!(row["first"], row["second"]);
        assert_eq!(row["first"]["collected"], 1);
        assert_eq!(row["diagnostics"]["state"], "repeated");
        row["first"].clone()
    };
    let good = check(0);
    fs::write(root.join("site/amount.py"), "value = 8\n").unwrap();
    let bad = check(1);
    assert_eq!(bad["suiteId"], good["suiteId"]);
    assert_eq!(bad["failed"], 1);
}

fn regression_case(root: &Path, name: &str, body: &str) {
    let source = format!(
        "import unittest
from price import value
class Case(unittest.TestCase):
 def test_PRIVATE_price(self):
  {body}
"
    );
    fs::write(root.join(name), source).unwrap();
}

#[test]
fn regression_requires_new_tests_and_pinned_distinct_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("price.py"), "value=0").unwrap();
    fs::write(p.join("prices.json"), "[]").unwrap();
    regression_case(p, "test_old.py", "pass");
    let commit = || commit_fixture(p, "price.py");
    let (base, id) = commit();
    regression_case(p, "test_price.py", "self.assertEqual(value,7)");
    let test_only = commit();
    fs::write(p.join("price.py"), "value=7").unwrap();
    fs::write(p.join("prices.json"), "[7]").unwrap();
    let fixed = commit();
    fs::write(p.join("conftest.py"), "# PRIVATE_setup").unwrap();
    let setup = commit();
    let image = format!("sha256:{}", "a".repeat(64));
    let reject = |head: &(String, String), prior: &str, pin: &str, test: &str, extra: &[&str]| {
        let mut flags = vec![
            "--snapshot-id",
            &head.1,
            "--head",
            &head.0,
            "--test",
            test,
            "--framework",
            "unittest",
            "--sandbox-image",
            &image,
            "--docker-socket",
            "/no-socket",
            "--diagnose",
            "--failure-lines",
            "--regression-against",
            prior,
            "--regression-snapshot-id",
            pin,
        ];
        flags.extend_from_slice(extra);
        assert!(invoke(p, "run-tests", &flags, 2).is_null());
    };
    let test = "test_price.py";
    reject(&test_only, &base, &id, test, &[]);
    reject(&fixed, &base, &id, "test_old.py", &[]);
    reject(&fixed, &base, &fixed.1, test, &[]);
    reject(&fixed, &fixed.0, &fixed.1, test, &[]);
    reject(&fixed, &base[..8], &id, test, &[]);
    reject(
        &fixed,
        &base,
        &id,
        test,
        &["--replay-from", &base, "--replay-snapshot-id", &id],
    );
    let pin = format!("prices.json={}", alchemi_core::strengthen::digest("[7]"));
    reject(&fixed, &base, &id, test, &["--fixture", &pin]);
    reject(&setup, &base, &id, test, &[]);
    reject(&setup, &base, &id, test, &["--test", "conftest.py"]);
}

fn compare_regression(framework: &str, cases: &[(&str, &str)], code: i32) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("price.py"), "value=0").unwrap();
    let (base, id) = commit_fixture(p, "price.py");
    fs::write(p.join("price.py"), "value=7").unwrap();
    for &(name, body) in cases {
        regression_case(p, name, body);
    }
    let (head, snapshot) = commit_fixture(p, "price.py");
    fs::write(p.join("price.py"), "raise Exception('PRIVATE_dirty')").unwrap();
    let flags = [
        "--head",
        &head,
        "--diagnose",
        "--failure-lines",
        "--regression-against",
        &base,
        "--regression-snapshot-id",
        &id,
    ];
    let tests: Vec<_> = cases.iter().map(|(name, _)| *name).collect();
    let r = run(p, &snapshot, framework, &tests, &flags, code);
    assert_eq!(r["baseSnapshotId"], id);
    assert_ne!(r["baselineWithTestsId"], id);
    r
}

#[test]
#[ignore = "uses the pinned Python and pytest images"]
fn regression_distinguishes_only_repeated_assertions_in_the_same_suite() {
    for framework in ["unittest", "pytest"] {
        let r = compare_regression(
            framework,
            &[(
                "test_price.py",
                "self.assertEqual(value,7,'PRIVATE_message')\n def test_control(self): self.assertGreaterEqual(value,0)",
            )],
            0,
        );
        assert_eq!(r["kind"], "pythonRegression");
        assert_ne!(r["baselineSelectionId"], r["candidateSelectionId"]);
        assert_eq!(r["status"], "passed");
        assert_eq!(r["verifiedPatch"], false);
        assert_eq!(r["behavior"], "unverified");
        let row = &r["files"][0];
        assert_eq!(row["outcome"], "distinguished");
        assert_eq!(row["changes"]["nowPassing"], 1);
        for key in ["baseline", "candidate"] {
            assert_eq!(row[key]["first"]["collected"], 2);
            assert_eq!(row[key]["first"], row[key]["second"]);
        }
    }
    let r = compare_regression(
        "unittest",
        &[
            ("test_pass.py", "self.assertGreaterEqual(value,0)"),
            ("test_fail.py", "self.assertEqual(value,8)"),
        ],
        1,
    );
    assert_eq!(r["status"], "failed");
    assert_eq!(r["files"][0]["outcome"], "candidateFailed");
    assert_eq!(r["files"][1]["outcome"], "noFailure");
    let r = compare_regression(
        "unittest",
        &[
            ("test_fail.py", "self.assertEqual(value,8)"),
            (
                "test_error.py",
                "if not value: raise ValueError('PRIVATE_exception')",
            ),
            ("test_skip.py", "self.skipTest('PRIVATE_reason')"),
            (
                "test_drift.py",
                "self.assertEqual(value,7)\n if value:\n  def test_extra(self): pass",
            ),
        ],
        2,
    );
    assert_eq!(r["status"], "unverified");
    for i in [0, 1, 3] {
        assert_eq!(
            r["files"][i]["outcome"],
            if i == 1 {
                "unconfirmedFailure"
            } else {
                "inconclusive"
            }
        );
        assert!(r["files"][i]["changes"].is_null());
    }
}

#[test]
fn regression_input_review_reconstructs_both_selections_without_a_runtime() {
    use alchemi_core::strengthen::digest;
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("price.py"), "value=0").unwrap();
    fs::write(p.join("rates.json"), "[]").unwrap();
    let (base, id) = commit_fixture(p, "price.py");
    fs::write(p.join("price.py"), "value=7").unwrap();
    regression_case(p, "test_price.py", "self.assertEqual(value,7)");
    let (head, snapshot) = commit_fixture(p, "price.py");
    let report = invoke(
        p,
        "run-tests",
        &[
            "--head",
            &head,
            "--snapshot-id",
            &snapshot,
            "--test",
            "test_price.py",
            "--framework",
            "unittest",
            "--diagnose",
            "--failure-lines",
            "--sandbox-image",
            &format!("sha256:{}", "a".repeat(64)),
            "--docker-socket",
            p.join("no-socket").to_str().unwrap(),
            "--fixture",
            &format!("rates.json={}", digest("[]")),
            "--regression-against",
            &base,
            "--regression-snapshot-id",
            &id,
        ],
        2,
    );
    assert_eq!(report["status"], "unverified");
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("report.json");
    fs::write(p.join("price.py"), "raise Exception('PRIVATE_dirty')").unwrap();
    let review = |data: &Value, code| {
        let text = format!("{data}\n");
        fs::write(&path, &text).unwrap();
        invoke(
            p,
            "test-input-review",
            &[
                "--head",
                &head,
                "--regression",
                "--report",
                path.to_str().unwrap(),
                "--report-sha256",
                &digest(&text),
            ],
            code,
        )
    };
    let result = review(&report, 0);
    assert_eq!(result["inputsMatch"], true);
    assert_eq!(result["comparisonId"], report["comparisonId"]);
    assert_eq!(result["behavior"], "unverified");
    assert_eq!(result["verifiedPatch"], false);
    assert!(result.get("files").is_none());
    for key in [
        "baselineWithTestsId",
        "baseSnapshotId",
        "snapshotId",
        "comparisonId",
        "baselineSelectionId",
        "candidateSelectionId",
    ] {
        let mut bad = report.clone();
        bad[key] = Value::from(digest("changed"));
        assert!(review(&bad, 2).is_null());
    }
    for (field, value) in [
        ("framework", Value::from("pytest")),
        ("image", Value::from(format!("sha256:{}", "b".repeat(64)))),
        ("minTests", Value::from(2)),
        ("fixtures", serde_json::json!({})),
        ("baseCommit", Value::from(head.as_str())),
        ("packageFiles", serde_json::json!({})),
    ] {
        let mut bad = report.clone();
        bad[field] = value;
        assert!(review(&bad, 2).is_null());
    }
    let mut bad = report.clone();
    bad["files"][0]["baseline"]["diagnostics"]["lines"] = serde_json::json!([{"line":500}]);
    assert!(review(&bad, 2).is_null());
}
