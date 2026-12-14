use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn project() -> TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/python-library");
    let dir = tempdir().unwrap();
    for file in [
        "alchemi.audit.json",
        "library/rates.py",
        "library/checkout.py",
        "tests/test_checkout.py",
    ] {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(source.join(file), path).unwrap();
    }
    dir
}

fn run(dir: &TempDir, op: &str, image: Option<&str>, exit: i32) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(dir.path()).args(["--format", "json"]);
    if let Some(key) = image {
        cmd.args([
            "--sandbox-image",
            &std::env::var(key).unwrap(),
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        ]);
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("PRIVATE_"));
    assert_eq!(
        out.status.code(),
        Some(exit),
        "{} {text}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_str(&text)
        .unwrap_or_else(|_| panic!("missing report {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn syntax_and_transitive_imports_are_reviewed_without_executing_python() {
    let dir = project();
    let audit = run(&dir, "audit", None, 2);
    assert_eq!(audit["checks"][0]["status"], "unverified");
    let rates = &audit["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["file"] == "library/rates.py")
        .unwrap();
    assert_eq!(rates["reachedByTest"], true);
    assert_eq!(rates["functions"], 1);
    fs::write(
        dir.path().join("library/rates.py"),
        "def fee(days)\n  pass\n",
    )
    .unwrap();
    let broken = run(&dir, "audit", None, 1);
    assert_eq!(broken["issues"][0]["rule"], "syntax.parse");
}

const PY: Option<&str> = Some("ALCHEMI_PYTHON_IMAGE");

#[test]
#[ignore = "uses the pinned Python image"]
fn unittest_challenge_and_boundary_repair_keep_the_same_project_tests() {
    let dir = project();
    let audit = run(&dir, "audit", PY, 0);
    let suite = &audit["checks"][0]["suite"];
    assert_eq!(suite["collected"], 2);
    assert_eq!(suite["passed"], 2);
    let result = run(&dir, "challenge", PY, 1);
    assert_eq!(
        result["trials"][0]["relatedTests"],
        json!(["tests/test_checkout.py"])
    );
    assert_eq!(result["trials"][0]["witnesses"], json!(["LOAN case 1"]));
    let rates = dir.path().join("library/rates.py");
    let original = fs::read_to_string(&rates).unwrap();
    fs::write(&rates, original.replace("<=", "<")).unwrap();
    let audit = run(&dir, "audit", PY, 1);
    assert_eq!(audit["issues"][0]["rule"], "testing.missed-case");
    let repair = run(&dir, "repair", PY, 0);
    assert_eq!(repair["attempts"][0]["files"], json!(["library/rates.py"]));
    assert_eq!(
        repair["attempts"][0]["confirmation"]["suiteId"],
        suite["id"]
    );
    assert_eq!(
        fs::read_to_string(&rates).unwrap(),
        original.replace("<=", "<")
    );
    fs::write(&rates, original).unwrap();
    let test = dir.path().join("tests/test_checkout.py");
    fs::write(&test,fs::read_to_string(&test).unwrap()+"\n    def test_last_free_day(self):\n        self.assertEqual(quote(7), {'fee': 0})\n").unwrap();
    let strong = run(&dir, "challenge", PY, 0);
    assert_eq!(strong["summary"]["detected"], 1);
    assert_ne!(strong["baseline"][0]["suiteId"], suite["id"]);
}

fn pytest_project() -> TempDir {
    let dir = project();
    let path = dir.path().join("alchemi.audit.json");
    fs::write(
        &path,
        fs::read_to_string(&path)
            .unwrap()
            .replace("unittest", "pytest"),
    )
    .unwrap();
    dir
}

const PYTEST: Option<&str> = Some("ALCHEMI_PYTEST_IMAGE");

#[test]
#[ignore = "uses pytest in a pinned offline image"]
fn pytest_checks_parametrized_cases_without_leaking_inputs_or_logs() {
    let dir = pytest_project();
    let test = dir.path().join("tests/test_checkout.py");
    let source = r#"import pytest
from library.checkout import quote
@pytest.mark.parametrize("days, cost", [(2,0), (7,0), (8,2)])
def test_PRIVATE_PRICING(days, cost):
    print("PRIVATE_LOG")
    assert quote(days)["fee"] == cost
"#;
    fs::write(&test, source).unwrap();
    let audit = run(&dir, "audit", PYTEST, 0);
    assert_eq!(audit["checks"][0]["suite"]["passed"], 3);
    assert_eq!(audit["checks"][0]["suite"]["framework"], "pytest");
    let report = run(&dir, "challenge", PYTEST, 0);
    assert_eq!(report["trials"][0]["result"], "detected");
    fs::write(&test, source.replace("(7,0)", "(7,2)")).unwrap();
    let audit = run(&dir, "audit", PYTEST, 1);
    assert_eq!(audit["checks"][0]["suite"]["failed"], 1);
    fs::write(
        &test,
        source.replace("print(\"PRIVATE_LOG\")", "pytest.skip('PRIVATE_SKIP')"),
    )
    .unwrap();
    let audit = run(&dir, "audit", PYTEST, 2);
    assert_eq!(audit["checks"][0]["suite"]["skipped"], 3);
    fs::write(&test, source).unwrap();
    fs::write(
        dir.path().join("tests/test_optional.py"),
        "import pytest\npytest.skip('optional', allow_module_level=True)\n",
    )
    .unwrap();
    let partial = run(&dir, "audit", PYTEST, 2);
    assert_eq!(partial["checks"][0]["status"], "unverified");
    let no_pytest = run(&dir, "audit", PY, 2);
    assert_eq!(no_pytest["checks"][0]["status"], "unverified");
}

#[test]
#[ignore = "runs empty, skipped, failing and interrupted Python suites in Docker"]
fn partial_or_missing_results_never_earn_a_pass() {
    let dir = project();
    let test = dir.path().join("tests/test_checkout.py");
    for (source, exit) in [
        ("import unittest\n", 2),
        (
            "import unittest\nclass Test(unittest.TestCase):\n @unittest.skip('PRIVATE_SKIP')\n def test_noop(self): pass\n",
            2,
        ),
        (
            "import unittest\nclass Test(unittest.TestCase):\n def test_wrong(self): self.fail('PRIVATE_FAILURE')\n",
            1,
        ),
        ("import os\nos._exit(0)\n", 2),
        ("from missing_module import x\n", 2),
    ] {
        fs::write(&test, source).unwrap();
        let audit = run(&dir, "audit", PY, exit);
        assert_ne!(audit["checks"][0]["status"], "passed");
    }
}

#[test]
#[ignore = "tests the Python suite fingerprint gate against conditional discovery"]
fn changing_the_discovered_tests_blocks_challenges_and_repairs() {
    let dir = project();
    fs::write(
        dir.path().join("tests/test_checkout.py"),
        r#"from library.checkout import quote
import unittest
class Loan(unittest.TestCase):
    def test_short(self): self.assertEqual(quote(2), {"fee":0})
    if quote(7)["fee"]:
        def test_extra(self): self.assertEqual(quote(8), {"fee":2})
"#,
    )
    .unwrap();
    let challenge = run(&dir, "challenge", PY, 2);
    assert_eq!(challenge["trials"][0]["result"], "inconclusive");
    assert_eq!(challenge["summary"]["confirmedGaps"], 0);
    let path = dir.path().join("library/rates.py");
    fs::write(&path, fs::read_to_string(&path).unwrap().replace("<=", "<")).unwrap();
    let repair = run(&dir, "repair", PY, 1);
    assert_eq!(repair["attempts"][0]["candidate"]["verdict"], "passed");
    assert_eq!(repair["verified"], false);
    assert_eq!(
        repair["attempts"][0]["regressions"],
        json!(["Python test collection changed"])
    );
}

#[test]
fn suite_selection_is_explicit_and_never_accepts_a_command() {
    let dir = project();
    let path = dir.path().join("alchemi.audit.json");
    for contract in [
        json!({"version":1,"runtime":"python","requirements":[],"pythonTests":"custom-command"}),
        json!({"version":1,"runtime":"node","requirements":[],"pythonTests":"pytest"}),
    ] {
        fs::write(&path, contract.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("audit")
            .arg(dir.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    fs::write(
        &path,
        json!({"version":1,"runtime":"python","requirements":[]}).to_string(),
    )
    .unwrap();
    let audit = run(&dir, "audit", None, 2);
    assert_eq!(audit["checks"], json!([]));
    assert!(
        audit["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "testing.python-not-selected")
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn module_collision_preserves_relative_imports_and_standard_modules() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("site/models")).unwrap();
    fs::write(root.join("site/models/value.py"), "n = 40\n").unwrap();
    fs::write(
        root.join("site/models/part.py"),
        r#"from .value import n
import site
def answer():
    print("PRIVATE_LOG")
    assert hasattr(site, "addsitedir")
    return n + 2
"#,
    )
    .unwrap();
    fs::write(
        root.join("json.py"),
        r#"import json
def answer():
    return json.loads("42")
"#,
    )
    .unwrap();
    let spec = json!({"version":1,"runtime":"python","requirements":[
    {"id":"PART","title":"Load the requested source","cases":[
        {"module":"site/models/part.py","export":"answer","args":[],"expect":42},
        {"module":"json.py","export":"answer","args":[],"expect":42}
    ]}]});
    fs::write(root.join("alchemi.audit.json"), spec.to_string()).unwrap();
    let ok = run(&dir, "audit", PY, 0);
    for case in ok["requirements"][0]["cases"].as_array().unwrap() {
        assert_eq!(case["status"], "passed");
    }
    fs::write(root.join("site/models/value.py"), "n = 41\n").unwrap();
    let bad = run(&dir, "audit", PY, 1);
    assert_eq!(bad["requirements"][0]["cases"][0]["status"], "failed");
    assert_eq!(bad["requirements"][0]["cases"][1]["status"], "passed");

    // A package can win over a same-named .py file. Even when its output
    // would match, the runtime must withhold proof for the requested file.
    fs::write(root.join("site/models/value.py"), "n = 40\n").unwrap();
    fs::create_dir(root.join("json")).unwrap();
    fs::write(root.join("json/__init__.py"), "def answer(): return 42\n").unwrap();
    let ambiguous = run(&dir, "audit", PY, 2);
    assert_eq!(
        ambiguous["requirements"][0]["cases"][1]["status"],
        "unverified"
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn module_collision_unittest_preserves_package_state_and_identity() {
    let dir = project();
    let package = dir.path().join("site");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("__init__.py"), "counter = []\n").unwrap();
    for (name, n) in [("test_a", 1), ("test_b", 2)] {
        fs::write(
            package.join(format!("{name}.py")),
            format!(
                r#"import unittest
from . import counter
counter.append({n})
class Test(unittest.TestCase):
    def test_PRIVATE_same_name(self):
        self.assertEqual(sorted(counter), [1, 2])
"#
            ),
        )
        .unwrap();
    }
    let first = run(&dir, "audit", PY, 0);
    let suite = &first["checks"][0]["suite"];
    assert_eq!(suite["collected"], 4);
    assert_eq!(suite["passed"], 4);
    assert_eq!(run(&dir, "audit", PY, 0)["checks"][0]["suite"], *suite);
    fs::write(
        package.join("__init__.py"),
        "raise ImportError('PRIVATE_ERROR')\n",
    )
    .unwrap();
    let failed = run(&dir, "audit", PY, 2);
    assert_eq!(failed["checks"][0]["status"], "unverified");
}
