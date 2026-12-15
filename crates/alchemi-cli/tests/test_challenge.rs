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

fn exercise(body: &str, examples: &[(u32, i32, &str)], rejection: Option<&str>) -> String {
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
        if x == 50 && matches!(status, "gap" | "detected") {
            let strengthen = |mutation: &str, format: &str| {
                Command::new(env!("CARGO_BIN_EXE_alchemi"))
                    .arg("test-strengthen")
                    .arg(root)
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
                        "--mutation-id",
                        mutation,
                        "--format",
                        format,
                    ])
                    .output()
                    .unwrap()
            };
            let wrong = strengthen(&"0".repeat(64), "patch");
            assert_eq!(wrong.status.code(), Some(2));
            assert!(wrong.stdout.is_empty());
            assert!(String::from_utf8_lossy(&wrong.stderr).contains("mutation ID"));
            let out = strengthen(&id, "patch");
            if let Some(reason) = rejection {
                assert_eq!(out.status.code(), Some(2));
                assert!(out.stdout.is_empty());
                let message = String::from_utf8_lossy(&out.stderr);
                assert!(message.contains(reason), "{message}");
                continue;
            }
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let patch = String::from_utf8(out.stdout).unwrap();
            assert!(patch.starts_with("diff --git a/test_alchemi_"));
            assert_eq!(patch.matches("new file mode").count(), 1);
            assert!(patch.contains("self.assertEqual("));
            assert!(!patch.contains("assertNotEqual"));
            assert!(!patch.contains("Private shipping"));
            let path = private.path().join("new-test.patch");
            fs::write(&path, &patch).unwrap();
            git(root, &["apply", "--check", path.to_str().unwrap()]);
            let out = strengthen(&id, "json");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let text = String::from_utf8(out.stdout).unwrap();
            let proof: Value = serde_json::from_str(&text).unwrap();
            let bundle = strengthen(&id, "bundle");
            assert!(bundle.status.success());
            let bundle: Value = serde_json::from_slice(&bundle.stdout).unwrap();
            assert_eq!(bundle, json!({"proof":proof,"patch":patch}));
            assert_eq!(proof["mutationId"], id);
            assert_eq!(proof["diffId"], alchemi_core::fingerprint([patch.as_str()]));
            assert_eq!(proof["verifiedPatch"], true);
            assert_eq!(proof["contractMismatches"], 1);
            assert_eq!(proof["originalFiles"], 1);
            assert_eq!(proof["originalCollectionPreserved"], true);
            assert_eq!(proof["attemptsPerControl"], 2);
            assert_eq!(proof["assertionLine"], patch.lines().count() - 5);
            assert_eq!(proof["behavior"], "unverified");
            assert_eq!(proof["witness"], json!({"requirement":1,"case":1}));
            assert_eq!(proof["controls"]["original"], "passed");
            assert_eq!(proof["controls"]["mutant"], "failed");
            assert_eq!(proof["controls"]["invertedOriginal"], "failed");
            assert_eq!(proof["controls"]["invertedMutant"], "passed");
            for secret in [
                "Private shipping",
                "settings.txt",
                "assertEqual",
                "test_price",
                "BOUNDARY",
                "json.loads",
                "[50]",
            ] {
                assert!(!text.contains(secret), "{text}");
            }
            let occupied = root.join(proof["testFile"].as_str().unwrap());
            fs::write(&occupied, "keep me").unwrap();
            let out = strengthen(&id, "patch");
            assert_eq!(out.status.code(), Some(2));
            assert!(out.stdout.is_empty());
            assert_eq!(fs::read_to_string(&occupied).unwrap(), "keep me");
            fs::remove_file(occupied).unwrap();
            // Commit the proposed bytes only in the fixture's object store.
            // Neither the dirty checkout nor the index supplies proof.
            git(root, &["apply", "--cached", path.to_str().unwrap()]);
            let tree = git(root, &["write-tree"]);
            let child = |tree: &str| {
                git(
                    root,
                    &[
                        "-c",
                        "user.name=Tests",
                        "-c",
                        "user.email=test@example.invalid",
                        "commit-tree",
                        tree,
                        "-p",
                        &head,
                        "-m",
                        "adopt",
                    ],
                )
            };
            let adopted = child(&tree);
            git(root, &["read-tree", &head]);
            let verify = |commit: &str, diff: &str| {
                Command::new(env!("CARGO_BIN_EXE_alchemi"))
                    .arg("test-strengthen")
                    .arg(root)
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
                        "--mutation-id",
                        &id,
                        "--adopted-head",
                        commit,
                        "--diff-id",
                        diff,
                    ])
                    .output()
                    .unwrap()
            };
            // Matching an operator-supplied digest alone cannot authorize a different assertion.
            let altered = patch.replace("self.assertEqual(", "self.assertNotEqual(");
            fs::write(&path, &altered).unwrap();
            git(root, &["apply", "--cached", path.to_str().unwrap()]);
            let other = child(&git(root, &["write-tree"]));
            git(root, &["read-tree", &head]);
            let rejected = verify(&other, &alchemi_core::fingerprint([altered.as_str()]));
            assert_eq!(rejected.status.code(), Some(2));
            assert!(rejected.stdout.is_empty());
            assert!(String::from_utf8_lossy(&rejected.stderr).contains("fresh proposal differs"));
            let receipt = verify(&adopted, proof["diffId"].as_str().unwrap());
            assert!(
                receipt.status.success(),
                "{}",
                String::from_utf8_lossy(&receipt.stderr)
            );
            let text = String::from_utf8(receipt.stdout).unwrap();
            let verified: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(verified["headCommit"], head);
            assert_eq!(verified["adoption"]["headCommit"], adopted);
            assert_ne!(verified["snapshotId"], verified["adoption"]["snapshotId"]);
            assert_eq!(verified["adoption"]["beforeCollected"], 1);
            assert_eq!(verified["adoption"]["afterCollected"], 2);
            assert_eq!(verified["adoption"]["mutation"], "detected");
            assert_eq!(verified["adoption"]["original"], "passed");
            assert!(verified["adoption"].get("pytestDiscovery").is_none());
            assert_eq!(verified["verifiedPatch"], false);
            assert_eq!(verified["behavior"], "unverified");
            for key in [
                "mutationId",
                "diffId",
                "controls",
                "witness",
                "suiteId",
                "selectionId",
            ] {
                assert_eq!(verified[key], proof[key]);
            }
            for secret in [
                "test_price",
                "Private shipping",
                "[50]",
                "json.loads",
                "diff --git",
                "assertEqual",
            ] {
                assert!(!text.contains(secret), "{text}");
            }
        }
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
        None,
    );
    let strong = exercise(
        "    def test_free(self): self.assertTrue(free(50))",
        &[(50, 0, "detected")],
        Some("confirmed gap"),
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
        exercise(body, &[(50, 2, "unverified")], None);
    }
}

#[test]
fn strengthening_requires_a_mutation_and_both_pins() {
    let (repo, head) = fixture("    pass");
    let private = tempfile::tempdir().unwrap();
    let report = private.path().join("approval.json");
    let spec = private.path().join("contract.json");
    fs::write(&report, "{}").unwrap();
    fs::write(&spec, contract(50)).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("test-strengthen")
        .arg(repo.path())
        .args(["--head", &head, "--report"])
        .arg(&report)
        .args(["--report-sha256", &digest("{}"), "--spec"])
        .arg(&spec)
        .args([
            "--spec-sha256",
            &digest("stale"),
            "--sandbox-image",
            &format!("sha256:{}", "a".repeat(64)),
            "--docker-socket",
            "/absent",
            "--format",
            "patch",
        ]);
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--mutation-id"));
    let out = cmd
        .args(["--mutation-id", &"a".repeat(64)])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("contract digest mismatch"));
}

#[test]
#[ignore = "uses an approved local Python image and Docker socket"]
fn generated_file_must_not_disrupt_the_original_selection() {
    exercise(
        "    def test_isolated(self): self.assertFalse(list(__import__('pathlib').Path('.').glob('test_alchemi_*.py')))",
        &[(50, 1, "gap")],
        Some("original selection"),
    );
}

#[test]
fn bundle_requires_explicit_private_output() {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .args(["test-strengthen", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("json, patch, bundle"), "{help}");
    assert!(help.contains("[default: json]"));
}

#[test]
fn adoption_requires_the_reviewed_diff_and_an_isolated_child_commit() {
    let (repo, _) = fixture("    pass");
    let root = repo.path();
    fs::create_dir_all(root.join("tests/unit")).unwrap();
    fs::write(root.join("tests/unit/test_existing.py"), "pass\n").unwrap();
    git(root, &["add", "tests"]);
    let base = commit(root);
    let file = "test_alchemi_0123456789abcdef.py";
    let diff = format!(
        "diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1,1 @@\n+pass\n"
    );
    let id = alchemi_core::fingerprint([diff.as_str()]);
    let check = |args: &[&str], reason: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("test-strengthen")
            .arg(root)
            .args([
                "--head",
                &base,
                "--report",
                "/absent",
                "--report-sha256",
                &digest("{}"),
                "--spec",
                "/absent",
                "--spec-sha256",
                &digest("{}"),
                "--sandbox-image",
                &format!("sha256:{}", "a".repeat(64)),
                "--docker-socket",
                "/absent",
                "--mutation-id",
                &digest("case"),
            ])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(reason), "{err}");
    };
    check(&["--verify-pytest-discovery"], "--adopted-head");
    check(&["--verify-pytest-suite"], "--verify-pytest-discovery");
    check(&["--check-proposal-suite"], "--check-proposal-discovery");
    check(&["--pytest-failure-lines"], "--verify-pytest-suite");
    check(&["--pytest-skip-sites"], "--verify-pytest-suite");
    check(
        &["--pytest-skip-sites", "--pytest-failure-lines"],
        "cannot be used with",
    );
    check(
        &["--pytest-skip-sites", "--check-proposal-discovery"],
        "cannot be used with",
    );
    check(
        &["--check-proposal-discovery", "--format", "patch"],
        "JSON or bundle",
    );
    check(
        &[
            "--check-proposal-discovery",
            "--adopted-head",
            &base,
            "--diff-id",
            &id,
        ],
        "cannot be used",
    );
    check(&["--adopted-head", &base], "--diff-id");
    check(&["--diff-id", &id], "--adopted-head");
    let candidate = |name: &str, body: &str, extra: bool, executable: bool| {
        git(root, &["read-tree", &base]);
        fs::write(root.join(name), body).unwrap();
        git(root, &["add", "--", name]);
        if executable {
            git(root, &["update-index", "--chmod=+x", "--", name]);
        }
        if extra {
            fs::create_dir_all(root.join("other")).unwrap();
            fs::write(root.join("other/data.txt"), "unreviewed").unwrap();
            git(root, &["add", "other/data.txt"]);
        }
        let tree = git(root, &["write-tree"]);
        git(
            root,
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "commit-tree",
                &tree,
                "-p",
                &base,
                "-m",
                "test",
            ],
        )
    };
    for dir in [
        "",
        "/tests",
        "tests//unit",
        "../tests",
        ".git",
        "tests/.",
        "test folder",
        "tests/--option",
        "a/b/c/d/e/f/g/h/i",
    ] {
        check(&["--test-directory", dir], "safe relative test directory");
    }
    let nested = format!("tests/unit/{file}");
    let nested_id = alchemi_core::fingerprint([diff.replace(file, &nested).as_str()]);
    let nested_check = |head: &str, digest: &str, reason: &str| {
        check(
            &[
                "--test-directory",
                "tests/unit",
                "--adopted-head",
                head,
                "--diff-id",
                digest,
            ],
            reason,
        );
    };
    let child = candidate(&nested, "pass\n", false, false);
    nested_check(&child, &id, "reviewed diff");
    nested_check(
        &candidate(&nested, "pass\n", true, false),
        &nested_id,
        "one new test",
    );
    nested_check(
        &candidate(&nested, "pass\n", false, true),
        &nested_id,
        "one new test",
    );
    // All three trees must be compared even for non-Python sibling changes.
    for extra in ["settings.txt", "tests/info.txt", "tests/unit/info.txt"] {
        git(root, &["read-tree", &child]);
        fs::write(root.join(extra), "unreviewed").unwrap();
        git(root, &["add", "--", extra]);
        let tree = git(root, &["write-tree"]);
        let edited = git(
            root,
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "commit-tree",
                &tree,
                "-p",
                &base,
                "-m",
                "extra",
            ],
        );
        nested_check(&edited, &nested_id, "one new test");
    }
    let correct = candidate(file, "pass\n", false, false);
    nested_check(&correct, &id, "one new test");
    let verify = |head: &str, diff: &str, reason: &str| {
        check(&["--adopted-head", head, "--diff-id", diff], reason)
    };
    verify("HEAD", &id, "full local commit");
    verify(&base, &id, "single parent");
    verify(&correct, &digest("different"), "reviewed diff");
    verify(&candidate(file, "pass\n", true, false), &id, "one new test");
    verify(&candidate(file, "pass\n", false, true), &id, "one new test");
    verify(
        &candidate("other.py", "pass\n", false, false),
        &id,
        "one new test",
    );
    verify(
        &candidate(file, "pass # altered\n", false, false),
        &id,
        "reviewed diff",
    );
    verify(&candidate(file, "pass", false, false), &id, "reviewed diff");
    verify(
        &candidate(file, "pass\r\n", false, false),
        &id,
        "reviewed diff",
    );
    for format in ["bundle", "patch"] {
        check(
            &[
                "--adopted-head",
                &correct,
                "--diff-id",
                &id,
                "--format",
                format,
            ],
            "JSON only",
        );
    }
}

#[test]
#[ignore = "uses a trusted local pytest image and Docker socket"]
fn pytest_discovery_requires_a_new_default_case_and_retains_all_old_cases() {
    let (repo, _) = fixture("    def test_free(self): self.assertTrue(free(51))");
    let root = repo.path();
    fs::create_dir(root.join("tests")).unwrap();
    let test = "tests/test_price.py";
    fs::rename(root.join("test_price.py"), root.join(test)).unwrap();
    fs::write(root.join("pytest.ini"), "[pytest]\ntestpaths = tests\n").unwrap();
    fs::write(
        root.join("tests/test_private.py"),
        r#"from pathlib import Path
import pytest

def test_NEVER_EXECUTE(): raise RuntimeError('PRIVATE_ERROR')

@pytest.mark.parametrize("added", [True, False])
def test_swapped(added):
    assert added == any(Path(__file__).parent.glob("test_alchemi_*.py"))

@pytest.mark.skip
def test_skipped(): pass

@pytest.mark.xfail
def test_expected(): assert False

@pytest.mark.xfail(strict=False)
def test_unexpected(): pass

@pytest.mark.parametrize("private_case", [1, 2])
def test_shared_skip(private_case, private_fixture): pass
"#,
    )
    .unwrap();
    fs::write(root.join("tests/conftest.py"), "import pytest\n@pytest.fixture\ndef private_fixture():\n    pytest.skip('PRIVATE_REASON')\n").unwrap();
    git(root, &["add", "-A"]);
    let head = commit(root);
    let home = tempfile::tempdir().unwrap();
    let image = std::env::var("ALCHEMI_PYTEST_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let runner = ["--sandbox-image", &image, "--docker-socket", &socket];
    let command = |name: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
        cmd.arg(name).arg(root).args(["--head", &head]);
        cmd
    };
    let plan = command("test-plan")
        .args(["--focus", test])
        .output()
        .unwrap();
    let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
    let report = command("run-tests")
        .args(runner)
        .args([
            "--snapshot-id",
            plan["snapshotId"].as_str().unwrap(),
            "--test",
            test,
            "--framework",
            "pytest",
            "--diagnose",
        ])
        .output()
        .unwrap();
    assert!(report.status.success());
    let report = String::from_utf8(report.stdout).unwrap();
    let spec = contract(50);
    let approval = home.path().join("report.json");
    let contract = home.path().join("spec.json");
    fs::write(&approval, &report).unwrap();
    fs::write(&contract, &spec).unwrap();
    let pinned = |name: &str| {
        let mut cmd = command(name);
        cmd.args(runner)
            .arg("--report")
            .arg(&approval)
            .args(["--report-sha256", &digest(&report), "--spec"])
            .arg(&contract)
            .args([
                "--spec-sha256",
                &digest(&spec),
                "--at",
                "price.py:2",
                "--limit",
                "1",
            ]);
        cmd
    };
    let challenge = pinned("test-challenge").output().unwrap();
    assert_eq!(challenge.status.code(), Some(1));
    let challenge: Value = serde_json::from_slice(&challenge.stdout).unwrap();
    let mutation = challenge["trials"][0]["id"].as_str().unwrap();

    // A dirty local configuration cannot expand the reviewed discovery paths.
    fs::write(root.join("pytest.ini"), "[pytest]\ntestpaths = .\n").unwrap();
    for nested in [false, true] {
        let strengthen = || {
            let mut cmd = pinned("test-strengthen");
            cmd.args(["--mutation-id", mutation]);
            if nested {
                cmd.args(["--test-directory", "tests"]);
            }
            cmd
        };
        let bundle = strengthen().args(["--format", "bundle"]).output().unwrap();
        assert!(
            bundle.status.success(),
            "{}",
            String::from_utf8_lossy(&bundle.stderr)
        );
        let proposal: Value = serde_json::from_slice(&bundle.stdout).unwrap();
        assert!(proposal["proof"].get("pytestDiscovery").is_none());
        let checked = strengthen()
            .args(["--format", "bundle", "--check-proposal-discovery"])
            .output()
            .unwrap();
        let mut discovered = Value::Null;
        if nested {
            assert!(
                checked.status.success(),
                "{}",
                String::from_utf8_lossy(&checked.stderr)
            );
            let mut bundle: Value = serde_json::from_slice(&checked.stdout).unwrap();
            discovered = bundle["proof"]
                .as_object_mut()
                .unwrap()
                .remove("pytestDiscovery")
                .unwrap();
            assert_eq!(bundle, proposal);
            assert!(
                !root
                    .join(proposal["proof"]["testFile"].as_str().unwrap())
                    .exists()
            );
        } else {
            assert_eq!(checked.status.code(), Some(2));
            assert!(checked.stdout.is_empty());
            assert!(String::from_utf8_lossy(&checked.stderr).contains("pytest did not discover"));
        }
        let patch = home.path().join("candidate.patch");
        fs::write(&patch, proposal["patch"].as_str().unwrap()).unwrap();
        git(root, &["apply", "--cached", patch.to_str().unwrap()]);
        let tree = git(root, &["write-tree"]);
        let child = git(
            root,
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "commit-tree",
                &tree,
                "-p",
                &head,
                "-m",
                "propose",
            ],
        );
        git(root, &["read-tree", &head]);
        let out = strengthen()
            .args([
                "--adopted-head",
                &child,
                "--diff-id",
                proposal["proof"]["diffId"].as_str().unwrap(),
                "--verify-pytest-discovery",
            ])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        if nested {
            assert!(out.status.success(), "{error}");
            let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
            let proof = &receipt["adoption"]["pytestDiscovery"];
            assert_eq!(*proof, discovered);
            assert_eq!(proof["beforeCollected"], 9);
            assert_eq!(proof["afterCollected"], 10);
            assert_eq!(proof["mutation"], "detected");
            assert_eq!(proof["otherTestsExecuted"], false);
            assert_eq!(receipt["verifiedPatch"], false);
            assert_eq!(receipt["behavior"], "unverified");
            assert!(receipt["adoption"].get("pytestSuite").is_none());
            let adopted_args = [
                "--adopted-head",
                &child,
                "--diff-id",
                proposal["proof"]["diffId"].as_str().unwrap(),
                "--verify-pytest-discovery",
                "--verify-pytest-suite",
            ];
            let mut verify = strengthen();
            verify.args(adopted_args);
            let full = verify.output().unwrap();
            assert_eq!(
                full.status.code(),
                Some(1),
                "{}",
                String::from_utf8_lossy(&full.stderr)
            );
            let mut result: Value = serde_json::from_slice(&full.stdout).unwrap();
            let suite = result["adoption"]
                .as_object_mut()
                .unwrap()
                .remove("pytestSuite")
                .unwrap();
            assert_eq!(result, receipt);
            // One failure changes identity despite equal failure counts.
            assert_eq!(
                suite,
                json!({
                    "attemptsPerSnapshot":2, "originalOutcomesPreserved":false,
                    "verdict":"failed", "addedTest":"passed",
                    "before":{"passed":2,"failed":2,"skipped":3,"xfailed":1,"xpassed":1},
                    "after":{"passed":3,"failed":2,"skipped":3,"xfailed":1,"xpassed":1}
                })
            );
            for secret in [
                "PRIVATE_ERROR",
                "test_swapped",
                "test_private.py",
                "diff --git",
            ] {
                assert!(!String::from_utf8_lossy(&full.stdout).contains(secret));
                assert!(!String::from_utf8_lossy(&full.stderr).contains(secret));
            }
            // The same change must be caught before a private patch can be released.
            let gated = strengthen()
                .args([
                    "--check-proposal-discovery",
                    "--check-proposal-suite",
                    "--format",
                    "bundle",
                ])
                .output()
                .unwrap();
            assert_eq!(gated.status.code(), Some(1));
            let mut denied = proposal["proof"].clone();
            denied["verifiedPatch"] = json!(false);
            denied["pytestDiscovery"] = discovered;
            denied["pytestSuite"] = suite;
            assert_eq!(
                serde_json::from_slice::<Value>(&gated.stdout).unwrap(),
                json!({"proof":denied})
            );
            // Stale checkout lines cannot supply the source or its length.
            fs::write(root.join("tests/test_private.py"), "pass\n").unwrap();
            let skips = strengthen()
                .args(adopted_args)
                .arg("--pytest-skip-sites")
                .output()
                .unwrap();
            assert_eq!(
                skips.status.code(),
                Some(1),
                "{}",
                String::from_utf8_lossy(&skips.stderr)
            );
            let mut report: Value = serde_json::from_slice(&skips.stdout).unwrap();
            let sites = report["adoption"]["pytestSuite"]
                .as_object_mut()
                .unwrap()
                .remove("skipSites")
                .unwrap();
            assert_eq!(
                report,
                serde_json::from_slice::<Value>(&full.stdout).unwrap()
            );
            let expected = json!({"omittedGroups":0,"omittedCases":0,"sites":[
                {"phase":"setup","origin":"frame","file":"tests/conftest.py","line":4,"count":2},
                {"phase":"setup","origin":"test","file":"tests/test_private.py","line":10,"count":1}
            ]});
            assert_eq!(sites, json!({"before":expected,"after":expected}));
            for secret in [
                "PRIVATE_REASON",
                "private_case",
                "test_shared_skip",
                "test_skipped",
                "assignmentId",
                "diff --git",
            ] {
                assert!(!String::from_utf8_lossy(&skips.stdout).contains(secret));
                assert!(!String::from_utf8_lossy(&skips.stderr).contains(secret));
            }
            let located = verify.arg("--pytest-failure-lines").output().unwrap();
            assert_eq!(
                located.status.code(),
                Some(1),
                "{}",
                String::from_utf8_lossy(&located.stderr)
            );
            let mut report: Value = serde_json::from_slice(&located.stdout).unwrap();
            let changes = report["adoption"]["pytestSuite"]
                .as_object_mut()
                .unwrap()
                .remove("failureChanges")
                .unwrap();
            assert_eq!(
                report,
                serde_json::from_slice::<Value>(&full.stdout).unwrap()
            );
            let shared = json!({"file":"tests/test_private.py","testLine":4,"failureLine":4,
                "phase":"call","kind":"other"});
            let swapped = json!({"file":"tests/test_private.py","testLine":6,"failureLine":8,
                "phase":"call","kind":"assertion"});
            assert_eq!(
                changes,
                json!({
                    "stillFailing":[{"before":shared,"after":shared}],
                    "newlyFailing":[swapped],"noLongerFailing":[swapped],
                    "addedFailure":null,"omittedBefore":0,"omittedAfter":0
                })
            );
            for secret in [
                "PRIVATE_ERROR",
                "test_swapped",
                "NEVER_EXECUTE",
                "assignmentId",
                "diff --git",
            ] {
                assert!(!String::from_utf8_lossy(&located.stdout).contains(secret));
                assert!(!String::from_utf8_lossy(&located.stderr).contains(secret));
            }
        } else {
            assert_eq!(out.status.code(), Some(2));
            assert!(out.stdout.is_empty());
            assert!(
                error.contains("pytest did not discover") && error.contains("--test-directory"),
                "{error}"
            );
        }
        for secret in [
            "NEVER_EXECUTE",
            "PRIVATE_ERROR",
            "tests/test_private.py",
            "diff --git",
        ] {
            assert!(!String::from_utf8_lossy(&out.stdout).contains(secret));
            assert!(!error.contains(secret));
        }
    }
}

#[test]
fn first_append_requires_an_explicit_line() {
    let output = cli(Path::new("."))
        .args([
            "--first-append-only",
            "--head",
            "HEAD",
            "--report",
            "r",
            "--spec",
            "s",
            "--spec-sha256",
            "s",
            "--report-sha256",
            "r",
            "--sandbox-image",
            "i",
            "--docker-socket",
            "socket",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--at <FILE:LINE>"));
    assert!(output.stdout.is_empty());
}

#[test]
#[ignore = "uses an approved local Python image and Docker socket"]
fn truncated_collections_require_a_repeated_wrong_answer() {
    let image = std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let private = tempfile::tempdir().unwrap();
    let report = private.path().join("approval.json");
    let spec = private.path().join("contract.json");
    let mut previous = None;
    for (assertion, status, code) in [
        ("self.assertTrue(free([1,2]))", "gap", 1),
        ("self.assertEqual(free([1,2]),[1,2])", "detected", 0),
    ] {
        let (repo, _) = fixture(&format!("    def test_free(self): {assertion}"));
        let root = repo.path();
        fs::write(root.join("price.py"),"def free(rows):\n    out = []\n    for row in rows:\n        out.append(row)\n    return out\n").unwrap();
        git(root, &["add", "price.py"]);
        let head = commit(root);
        let plan = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("test-plan")
            .arg(root)
            .args(["--head", &head, "--focus", "test_price.py"])
            .output()
            .unwrap();
        let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_alchemi"))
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
                "--sandbox-image",
                &image,
                "--docker-socket",
                &socket,
            ])
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        let bytes = String::from_utf8(run.stdout).unwrap();
        fs::write(&report, &bytes).unwrap();
        fs::write(root.join("price.py"), "raise Exception('dirty')").unwrap();
        let challenge = |values: Value, flags: &[&str]| {
            let contract=json!({"version":1,"runtime":"python","requirements":[{
                "id":"ALL","title":"Private collection","cases":[{"module":"price.py","export":"free",
                "args":[values],"expect":values}]}]}).to_string();
            fs::write(&spec, &contract).unwrap();
            cli(root)
                .args(["--head", &head, "--report"])
                .arg(&report)
                .args(["--report-sha256", &digest(&bytes), "--spec"])
                .arg(&spec)
                .args([
                    "--spec-sha256",
                    &digest(&contract),
                    "--sandbox-image",
                    &image,
                    "--docker-socket",
                    &socket,
                ])
                .args(flags)
                .output()
                .unwrap()
        };
        let flags = ["--at", "price.py:4", "--first-append-only"];
        if status == "gap" {
            for bad in [
                &flags[..2],
                &["--at", "price.py:3", "--first-append-only"],
                &["--at", "test_price.py:4", "--first-append-only"],
            ] {
                let out = challenge(json!([1, 2]), bad);
                assert!(
                    out.stdout.is_empty() && out.status.code() == Some(2),
                    "{out:?}"
                );
            }
            let out = challenge(json!([1]), &flags);
            assert_eq!(out.status.code(), Some(2), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["trials"][0]["status"], "unverified");
            assert_eq!(doc["trials"][0]["testAttemptsPerFile"], 0);
        }
        let out = challenge(json!([1, 2]), &flags);
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let trial = &doc["trials"][0];
        assert_eq!(doc["summary"]["available"], 1);
        assert_eq!(trial["kind"], "firstOnly");
        assert_eq!(trial["status"], status);
        assert_eq!(trial["testAttemptsPerFile"], 2);
        assert_eq!(trial["witnesses"], json!([{"requirement":1,"case":1}]));
        if let Some(id) = previous.replace(trial["id"].clone()) {
            assert_eq!(trial["id"], id);
        }
        assert!(!doc.to_string().contains("Private collection"));
    }
}
