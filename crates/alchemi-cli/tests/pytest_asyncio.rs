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
