use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn rejects_asyncio_for_unittest_before_loading_sources() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("run-tests")
        .arg(dir.path())
        .args([
            "--framework",
            "unittest",
            "--pytest-asyncio",
            "--test",
            "test_price.py",
            "--snapshot-id",
            "unused",
            "--sandbox-image",
            "unused",
            "--docker-socket",
            "unused",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("--pytest-asyncio requires --framework pytest")
    );
}

#[test]
#[ignore = "requires pinned pytest images with and without pytest-asyncio"]
fn pytest_asyncio_is_explicit_and_preserves_collection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("test_price.py");
    let source = r#"import asyncio
import pytest

@pytest.fixture
async def price():
    await asyncio.sleep(0)
    return 7

async def test_price(price):
    await asyncio.sleep(0)
    assert price == 7, "PRIVATE_assertion"
"#;
    fs::write(&file, source).unwrap();
    // A project module must never stand in for the operator's plugin.
    fs::create_dir(root.join("pytest_asyncio")).unwrap();
    fs::write(
        root.join("pytest_asyncio/__init__.py"),
        "raise RuntimeError('PRIVATE_shadow')",
    )
    .unwrap();
    fs::write(root.join("pytest_asyncio/plugin.py"), "").unwrap();
    let cli = env!("CARGO_BIN_EXE_alchemi");
    let plan = || {
        let out = Command::new(cli)
            .arg("test-plan")
            .arg(root)
            .args(["--focus", "test_price.py"])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["snapshotId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let run = |image: &str, flags: &[&str], code| {
        let out = Command::new(cli)
            .arg("run-tests")
            .arg(root)
            .args([
                "--snapshot-id",
                &plan(),
                "--test",
                "test_price.py",
                "--framework",
                "pytest",
                "--sandbox-image",
                image,
                "--docker-socket",
                &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
            ])
            .args(flags)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!err.contains("PRIVATE_") && !text.contains("PRIVATE_"));
        assert_eq!(out.status.code(), Some(code), "{err} {text}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["tests"][0]["first"], report["tests"][0]["second"]);
        report
    };
    let image = std::env::var("ALCHEMI_PYTEST_ASYNCIO_IMAGE").unwrap();
    let stock = std::env::var("ALCHEMI_PYTEST_IMAGE").unwrap();
    let flags = ["--pytest-asyncio"];
    let off = run(&image, &[], 1);
    assert!(off.get("pytestAsyncio").is_none());
    let on = run(&image, &flags, 0);
    assert_eq!(on["pytestAsyncio"], true);
    assert_eq!(on["snapshotId"], off["snapshotId"]);
    assert_ne!(on["selectionId"], off["selectionId"]);
    let trial = &on["tests"][0]["first"];
    assert_eq!(trial["collected"], 1);
    assert_eq!(trial["suiteId"], off["tests"][0]["first"]["suiteId"]);
    let missing = run(&stock, &flags, 2);
    assert_eq!(missing["status"], "unverified");
    assert!(missing["tests"][0]["first"].is_null());

    fs::write(&file, source.replace("price == 7", "price == 8")).unwrap();
    let wrong = run(&image, &flags, 1);
    assert_eq!(wrong["tests"][0]["first"]["failed"], 1);
    assert_eq!(wrong["tests"][0]["first"]["suiteId"], trial["suiteId"]);
    fs::write(
        &file,
        "import pytest\n@pytest.mark.skip\nasync def test_price(): pass\n",
    )
    .unwrap();
    let skipped = run(&image, &flags, 2);
    assert_eq!(skipped["tests"][0]["first"]["skipped"], 1);
}

#[test]
fn pytest_range_requires_a_full_collection_pin_and_explicit_comparison() {
    let run = |framework: &str, extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .args([
                "run-tests",
                "--framework",
                framework,
                "--head",
                "HEAD",
                "--test",
                "test_private.py",
                "--snapshot-id",
                "unused",
                "--sandbox-image",
                "unused",
                "--docker-socket",
                "unused",
                "--diagnose",
                "--input-manifest",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("unexpected argument"), "{err}");
        err.into_owned()
    };
    let id = "f".repeat(64);
    assert!(run("pytest", &["--pytest-suite-id", &id]).contains("--pytest-range"));
    for mode in [
        &[][..],
        &["--compare-image", "other"],
        &["--generated-helpers"],
        &["--compare-generated-helpers"],
    ] {
        let mut flags = vec!["--pytest-suite-id", &id, "--pytest-range", "2-4"];
        flags.extend_from_slice(mode);
        let error = run("pytest", &flags);
        assert!(
            error.contains("--extended-image-check") && error.contains("--compare-memory"),
            "{error}"
        );
    }
    for mode in [
        &["--compare-memory", "1024"][..],
        &["--compare-image", "other", "--extended-image-check"],
    ] {
        let mut args = mode.to_vec();
        args.extend(["--pytest-range", "2-4"]);
        assert!(run("pytest", &args).contains("--pytest-suite-id"));
        let scoped = |framework: &str, spec: &str, pin: &str| {
            let mut flags = mode.to_vec();
            flags.extend(["--pytest-range", spec, "--pytest-suite-id", pin]);
            run(framework, &flags)
        };
        for spec in [
            "0-3",
            "2-1",
            "1-",
            "3",
            "2:4",
            "1-2-3",
            "1-4294967296",
            "01-2",
            "+1-2",
        ] {
            assert!(scoped("pytest", spec, &id).contains("invalid value"));
        }
        assert!(scoped("unittest", "2-4", &id).contains("requires --framework pytest"));
        for bad in ["abcd", &"A".repeat(64)] {
            assert!(scoped("pytest", "2-4", bad).contains("suite ID"));
        }
    }
}

#[test]
#[ignore = "requires two pinned pytest images and Docker with cgroup v2"]
fn pytest_range_keeps_the_complete_collection_and_selected_cases_separate() {
    use std::{io::Write, process::Stdio};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let name = "test_price.py";
    let file = root.join(name);
    fs::write(
        &file,
        r#"import pytest
def test_PRIVATE_outside():
    raise AssertionError("PRIVATE_not_selected")
@pytest.mark.parametrize("price", [1,2])
def test_PRIVATE_selected(price):
    assert price > 0
def test_PRIVATE_other():
    pass
from pathlib import Path
if Path('/sys/fs/cgroup/memory.max').read_text().strip() == str(2048 << 20):
    def test_PRIVATE_extra():
        pass
"#,
    )
    .unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", name],
        vec![
            "-c",
            "user.name=local",
            "-c",
            "user.email=local@example.invalid",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let cli = env!("CARGO_BIN_EXE_alchemi");
    let plan = Command::new(cli)
        .arg("test-plan")
        .arg(root)
        .args(["--head", "HEAD", "--focus", name])
        .output()
        .unwrap();
    let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
    let image = std::env::var("ALCHEMI_PYTEST_IMAGE").unwrap();
    let other = std::env::var("ALCHEMI_PYTEST_ASYNCIO_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let compare = |mode: &[&str], flags: &[&str], code| {
        let mut child = Command::new(cli)
            .arg("run-tests")
            .arg(root)
            .args([
                "--framework",
                "pytest",
                "--head",
                plan["headCommit"].as_str().unwrap(),
                "--snapshot-id",
                plan["snapshotId"].as_str().unwrap(),
                "--test",
                name,
                "--diagnose",
                "--input-manifest",
                "--sandbox-image",
                &image,
                "--docker-socket",
                &socket,
            ])
            .args(mode)
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let manifest = br#"{"version":1,"pythonPaths":["test_price.py"],"fixtures":{}}"#;
        // It can refuse its arguments before it reads this.
        let _ = child.stdin.take().unwrap().write_all(manifest);
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
        assert_eq!(out.status.code(), Some(code), "{err} {text}");
        if text.is_empty() {
            return Value::Null;
        }
        serde_json::from_str(&text).unwrap()
    };
    let run = |flags: &[&str], code| {
        compare(
            &["--compare-image", &other, "--extended-image-check"],
            flags,
            code,
        )
    };
    let full = run(&[], 1);
    assert!(full.get("pytestRange").is_none());
    let trial = &full["files"][0]["before"]["first"];
    assert_eq!(trial["collected"], 4);
    let suite = trial["suiteId"].as_str().unwrap();
    fs::write(&file, "raise AssertionError('PRIVATE_dirty')").unwrap();
    let scoped = |range: &str, id: &str, code| {
        run(&["--pytest-range", range, "--pytest-suite-id", id], code)
    };
    let partial = scoped("4-5", suite, 0);
    assert_eq!(
        partial["pytestRange"],
        serde_json::json!({"firstLine":4,"lastLine":5,"fullSuiteId":suite})
    );
    assert_ne!(partial["comparisonId"], full["comparisonId"]);
    assert_eq!(
        partial["files"][0]["transitions"]["fromPassed"]["passed"],
        2
    );
    for side in ["before", "after"] {
        assert_ne!(partial[side]["selectionId"], full[side]["selectionId"]);
        let pair = &partial["files"][0][side];
        assert_eq!(pair["first"], pair["second"]);
        assert_ne!(pair["first"]["suiteId"], suite);
    }
    let failing = scoped("2-2", suite, 1);
    assert_eq!(
        failing["files"][0]["transitions"]["fromFailed"]["failed"],
        1
    );
    assert!(scoped("1-13", suite, 2).is_null());
    // Even the correct ID of the selected cases cannot stand in for the full file.
    let subset = partial["files"][0]["before"]["first"]["suiteId"]
        .as_str()
        .unwrap();
    let memory = |limit: &str, range: &str, pin: &str, code| {
        compare(
            &["--compare-memory", limit],
            &["--pytest-range", range, "--pytest-suite-id", pin],
            code,
        )
    };
    let bounded = memory("1024", "4-5", suite, 0);
    assert_eq!(bounded["kind"], "pythonMemoryComparison");
    assert_eq!(bounded["pytestRange"], partial["pytestRange"]);
    assert_eq!(bounded["memory"]["assessment"], "passedAtBothLimits");
    assert_eq!(bounded["before"]["image"], bounded["after"]["image"]);
    assert_ne!(bounded["comparisonId"], partial["comparisonId"]);
    for side in ["before", "after"] {
        assert_eq!(
            bounded["memory"][side]["events"],
            serde_json::json!(["quiet", "quiet"])
        );
        assert_eq!(bounded["files"][0][side]["first"]["suiteId"], subset);
        assert_ne!(bounded[side]["selectionId"], partial[side]["selectionId"]);
    }
    let failed = memory("1024", "2-2", suite, 1);
    assert_eq!(failed["memory"]["assessment"], "inconclusive");
    assert_eq!(failed["files"][0]["transitions"]["fromFailed"]["failed"], 1);
    // At 2048 MiB a new case outside the range invalidates the entire comparison.
    let drift = memory("2048", "4-5", suite, 2);
    assert_eq!(drift["before"]["status"], "passed");
    assert_eq!(drift["after"]["status"], "unverified");
    assert_eq!(drift["memory"]["assessment"], "inconclusive");
    assert!(drift["files"][0]["transitions"].is_null());
    for r in [
        scoped("1-1", suite, 2),
        scoped("4-5", subset, 2),
        memory("1024", "4-5", subset, 2),
    ] {
        assert_eq!(r["status"], "unverified");
        assert!(r["files"][0]["transitions"].is_null());
        for side in ["before", "after"] {
            assert!(r["files"][0][side]["first"].is_null());
            assert!(r["files"][0][side]["second"].is_null());
        }
    }
}
