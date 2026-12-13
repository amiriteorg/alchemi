use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/challenge-discount");
    for name in [
        "src/price.mjs",
        "test/price.test.mjs",
        "package.json",
        "alchemi.audit.json",
    ] {
        let target = dir.path().join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(src.join(name), target).unwrap();
    }
    dir
}

fn challenge(dir: &TempDir, live: bool, args: &[&str], code: i32) -> Value {
    let image = if live {
        std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap()
    } else {
        format!("sha256:{}", "0".repeat(64))
    };
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("challenge")
        .arg(dir.path())
        .args([
            "--sandbox-image",
            &image,
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap_or("/tmp/no-engine.sock".into()),
            "--format",
            "json",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_"));
    if out.stdout.is_empty() {
        assert_eq!(code, 2);
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn no_evidence_never_scores_as_success() {
    let dir = fixture();
    for args in [
        vec!["--limit", "0"],
        vec!["--limit", "17"],
        vec!["--snapshot", "stale"],
    ] {
        assert!(challenge(&dir, false, &args, 2).is_null());
    }
    let missing = challenge(&dir, false, &[], 2);
    assert_eq!(missing["verdict"], "incomplete");
    assert_eq!(missing["summary"]["detected"], 0);
    assert_eq!(missing["trials"], json!([]));
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"exit 0"}}"#,
    )
    .unwrap();
    let noop = challenge(&dir, false, &[], 2);
    assert_eq!(noop["verdict"], "incomplete");
    assert_eq!(noop["summary"]["detected"], 0);
}

#[test]
#[ignore = "runs real mutation trials with the local Node image"]
fn detects_a_gap_then_proves_the_strengthened_test_catches_it() {
    let dir = fixture();
    let src = dir.path().join("src/price.mjs");
    let original = fs::read(&src).unwrap();
    let weak = challenge(&dir, true, &[], 1);
    assert_eq!(weak["verdict"], "gaps");
    assert_eq!(weak["summary"]["detected"], 2);
    assert_eq!(weak["summary"]["survived"], 1);
    assert_eq!(weak["summary"]["confirmedGaps"], 1);
    let first = &weak["trials"][0];
    assert_eq!(first["file"], "src/price.mjs");
    assert_eq!(first["line"], 2);
    assert_eq!(first["relatedTests"], json!(["test/price.test.mjs"]));
    assert_eq!(first["witnesses"], json!(["BULK case 1"]));
    assert_eq!(first["result"], "survived");
    assert_eq!(first["runs"].as_array().unwrap().len(), 2);
    assert!(!weak.to_string().contains("return items"));
    assert_eq!(fs::read(&src).unwrap(), original);
    fs::write(dir.path().join("test/threshold.test.mjs"),"import assert from 'node:assert/strict'; import {price} from '../src/price.mjs'; assert.equal(price(10),40);").unwrap();
    assert!(
        challenge(
            &dir,
            true,
            &["--snapshot", weak["snapshotId"].as_str().unwrap()],
            2
        )
        .is_null()
    );
    let strong = challenge(&dir, true, &[], 0);
    assert_eq!(strong["verdict"], "detected");
    assert_eq!(strong["summary"]["detected"], 3);
    assert_eq!(strong["summary"]["survived"], 0);
    assert_eq!(strong["trials"][0]["id"], first["id"]);
    assert_ne!(strong["snapshotId"], weak["snapshotId"]);
    assert_eq!(fs::read(&src).unwrap(), original);
}

#[test]
#[ignore = "runs real isolated checks on changed files without an acceptance contract"]
fn diff_scope_without_an_oracle_does_not_confirm_a_gap() {
    let dir = fixture();
    fs::remove_file(dir.path().join("alchemi.audit.json")).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .current_dir(dir.path())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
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
        "base",
    ]);
    let empty = challenge(&dir, true, &["--diff", "HEAD"], 2);
    assert_eq!(empty["summary"]["available"], 0);
    fs::write(
        dir.path().join("src/other.js"),
        "// PRIVATE_SOURCE\nexport const f = (a,b) => a && b || a;",
    )
    .unwrap();
    fs::write(
        dir.path().join("test/other.test.mjs"),
        "const fake = 1 < 3;",
    )
    .unwrap();
    let report = challenge(&dir, true, &["--limit", "1", "--diff", "HEAD"], 1);
    assert_eq!(report["summary"]["available"], 2);
    assert_eq!(report["summary"]["confirmedGaps"], 0);
    assert_eq!(report["summary"]["survived"], 1);
    assert_eq!(report["trials"][0]["file"], "src/other.js");
    assert_eq!(report["trials"][0]["kind"], "logic");
    assert_eq!(report["trials"][0]["witnesses"], json!([]));
}

#[test]
#[ignore = "uses Node and the isolated browser to audit the generated report"]
fn report_can_be_reviewed_offline_on_mobile() {
    let dir = fixture();
    let site = tempdir().unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let rendered = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("challenge")
        .arg(dir.path())
        .args([
            "--sandbox-image",
            &std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap(),
            "--docker-socket",
            &socket,
            "--limit",
            "1",
            "--format",
            "html",
        ])
        .output()
        .unwrap();
    assert_eq!(rendered.status.code(), Some(1));
    let html = String::from_utf8(rendered.stdout).unwrap();
    assert!(html.contains("default-src 'none'") && !html.contains("unsafe-inline"));
    assert!(
        !html.contains("@STYLE@") && !html.contains("@NONCE@") && !html.contains("return items")
    );
    fs::write(site.path().join("index.html"), html).unwrap();
    fs::write(site.path().join("alchemi.audit.json"),r#"{"version":1,"requirements":[{"id":"REPORT","title":"Review a gap","journeys":[{
        "page":"index.html","viewport":"mobile",
        "steps":[{"action":"click","id":"filter"},{"action":"press","key":"ArrowDown"},{"action":"press","key":"Enter"}],
        "expect":[{"id":"headline","text":"1 confirmed gap"},{"id":"sample","text":"Sampled 1 of 3 operators"}]
    }]}]}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(site.path())
        .args([
            "--sandbox-image",
            &std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap(),
            "--docker-socket",
            &socket,
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let journey = &report["requirements"][0]["journeys"][0];
    assert_eq!(journey["overflowPx"], 0);
    assert_eq!(journey["blockedRequests"], 0);
    assert_eq!(journey["accessibility"], json!([]));
}

#[test]
#[ignore = "uses the pinned Node image to exercise inconclusive and missed output distinctions"]
fn thrown_exception_does_not_confirm_a_wrong_return_value() {
    let dir = fixture();
    fs::write(dir.path().join("src/price.mjs"),
        "export function price(items) { if(items === 10) return 40; throw Error('PRIVATE_OUTPUT'); }").unwrap();
    fs::write(
        dir.path().join("test/price.test.mjs"),
        "import assert from 'node:assert/strict'; assert.equal(2,2);",
    )
    .unwrap();
    let result = challenge(&dir, true, &[], 1);
    assert_eq!(result["summary"]["survived"], 1);
    assert_eq!(result["summary"]["confirmedGaps"], 0);
    assert_eq!(
        result["trials"][0]["runs"][0]["failures"],
        json!(["BULK case 1"])
    );
    assert_eq!(result["trials"][0]["witnesses"], json!([]));
}
