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

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("test-challenge").arg(root);
    cmd
}

fn fixture(body: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("price.py"), "def free(x):\n    return x >= 50\n").unwrap();
    fs::write(
        root.join("test_price.py"),
        format!(
            "import unittest\nfrom price import free\nclass TestPrice(unittest.TestCase):\n{body}\n"
        ),
    )
    .unwrap();
    fs::write(root.join("settings.txt"), "pinned").unwrap();
    git(root, &["add", "."]);
    let head = commit(root);
    (dir, head)
}

fn contract(x: u32) -> String {
    json!({"version":1,"runtime":"python","requirements":[{
        "id":"BOUNDARY","title":"Private shipping threshold","cases":[{
            "module":"price.py","export":"free","args":[x],"expect":true
        }]
    }]})
    .to_string()
}

#[test]
fn rejects_stale_operator_inputs_before_execution() {
    let (repo, head) = fixture("    pass");
    let private = tempfile::tempdir().unwrap();
    let root = repo.path();
    let report = private.path().join("approval.json");
    let spec = private.path().join("contract.json");
    let image = format!("sha256:{}", "a".repeat(64));
    let data = json!({"version":1, "backend":"docker", "diagnose":true,"status":"passed",
        "headCommit":head,"image":image,"fixtures":{},"tests":[{"test":"test_price.py"}]})
    .to_string();
    fs::write(&report, &data).unwrap();
    fs::write(&spec, contract(50)).unwrap();
    for (r, s, msg) in [
        (
            digest("changed"),
            digest(&contract(50)),
            "report digest mismatch",
        ),
        (digest(&data), digest("changed"), "contract digest mismatch"),
        (
            digest(&data),
            digest(&contract(50)),
            "expected a passing approval",
        ),
    ] {
        let out = cli(root)
            .args(["--head", &head, "--report"])
            .arg(&report)
            .args(["--report-sha256", &r, "--spec"])
            .arg(&spec)
            .args([
                "--spec-sha256",
                &s,
                "--sandbox-image",
                &image,
                "--docker-socket",
                "/absent",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(msg), "{err}");
    }
}

fn exercise(body: &str, examples: &[(u32, i32, &str)]) -> String {
    use std::{io::Write, process::Stdio};
    let (repo, head) = fixture(body);
    let root = repo.path();
    let private = tempfile::tempdir().unwrap();
    let report = private.path().join("approval.json");
    let spec = private.path().join("contract.json");
    let image = std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let plan = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("test-plan")
        .arg(root)
        .args(["--head", &head, "--focus", "test_price.py"])
        .output()
        .unwrap();
    let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("run-tests")
        .arg(root)
        .args([
            "--head",
            &head,
            "--snapshot-id",
            plan["snapshotId"].as_str().unwrap(),
            "--framework",
            "unittest",
            "--test",
            "test_price.py",
            "--diagnose",
            "--diagnose-inputs",
            "--failure-lines",
            "--input-manifest",
            "--sandbox-image",
            &image,
            "--docker-socket",
            &socket,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let manifest = json!({"version":1,"pythonPaths":["price.py","test_price.py"],"fixtures":{"settings.txt":digest("pinned")}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(manifest.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let approval = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{approval}");
    fs::write(&report, &approval).unwrap();
    // A re-hashed approval with a fabricated collection must fail the exact replay.
    if examples.len() > 1 {
        let mut altered: Value = serde_json::from_str(&approval).unwrap();
        for attempt in ["first", "second"] {
            altered["tests"][0][attempt]["suiteId"] = json!("f".repeat(64));
        }
        let altered = altered.to_string();
        fs::write(&report, &altered).unwrap();
        fs::write(&spec, contract(50)).unwrap();
        let out = cli(root)
            .args(["--head", &head, "--report"])
            .arg(&report)
            .args(["--report-sha256", &digest(&altered), "--spec"])
            .arg(&spec)
            .args([
                "--spec-sha256",
                &digest(&contract(50)),
                "--sandbox-image",
                &image,
                "--docker-socket",
                &socket,
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("approved tests did not reproduce"));
        fs::write(&report, &approval).unwrap();
    }
    fs::write(root.join("price.py"), "raise Exception('dirty checkout')").unwrap();
    let mut id = String::new();
    for &(x, code, status) in examples {
        let data = contract(x);
        fs::write(&spec, &data).unwrap();
        let out = cli(root)
            .args(["--head", &head, "--report"])
            .arg(&report)
            .args(["--report-sha256", &digest(&approval), "--spec"])
            .arg(&spec)
            .args([
                "--spec-sha256",
                &digest(&data),
                "--sandbox-image",
                &image,
                "--docker-socket",
                &socket,
                "--at",
                "price.py:2",
                "--limit",
                "1",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{text} {err}");
        if status == "baseline" {
            assert!(
                text.is_empty() && err.contains("contract baseline"),
                "{text} {err}"
            );
            continue;
        }
        let doc: Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text} {err}"));
        let trial = &doc["trials"][0];
        assert_eq!(doc["summary"]["sampled"], 1);
        assert_eq!(trial["status"], status, "{text}");
        assert_eq!(trial["line"], 2);
        assert_eq!(doc["baseline"]["contractCases"], 1);
        assert_eq!(doc["baseline"]["attempts"], 2);
        assert_eq!(trial["testAttemptsPerFile"], if x == 50 { 2 } else { 0 });
        assert_eq!(
            trial["witnesses"],
            if x == 50 {
                json!([{"requirement":1,"case":1}])
            } else {
                json!([])
            }
        );
        assert_eq!(doc["verifiedPatch"], false);
        assert_eq!(doc["behavior"], "unverified");
        for secret in [
            "Private shipping",
            "test_price",
            "settings.txt",
            "return x",
            "assertTrue",
            "BOUNDARY",
            "args",
            "expect",
            "approval.json",
        ] {
            assert!(!text.contains(secret), "{text}");
        }
        id = trial["id"].as_str().unwrap().to_owned();
    }
    assert_eq!(git(root, &["status", "--porcelain"]), "M price.py");
    assert_eq!(
        fs::read_to_string(root.join("price.py")).unwrap(),
        "raise Exception('dirty checkout')"
    );
    id
}

#[test]
#[ignore = "uses an approved local Python image and Docker socket"]
fn distinguishes_missed_and_detected_boundary_with_original_tests() {
    let weak = exercise(
        "    def test_free(self): self.assertTrue(free(51))",
        &[(50, 1, "gap"), (51, 2, "unverified"), (49, 2, "baseline")],
    );
    let strong = exercise(
        "    def test_free(self): self.assertTrue(free(50))",
        &[(50, 0, "detected")],
    );
    assert_eq!(weak, strong);
}

#[test]
#[ignore = "uses an approved local Python image and Docker socket"]
fn changed_collection_skips_and_errors_are_inconclusive() {
    for body in [
        "    if free(50):\n        def test_a(self): pass\n    else:\n        def test_b(self): pass",
        "    def test_free(self): pass\n    if free(50):\n        def test_extra(self): pass",
        "    @unittest.skipUnless(free(50),'private')\n    def test_free(self): pass",
        "    def test_free(self):\n        if not free(50): raise RuntimeError('private')",
    ] {
        exercise(body, &[(50, 2, "unverified")]);
    }
}
