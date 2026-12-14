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
    let mut command = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let out = command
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
    assert!(missing.get("committed").is_none());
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

fn git_commit(dir: &TempDir) -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "fixture",
    ]);
    git(&["rev-parse", "HEAD"])
}

fn external_contract(dir: &TempDir) -> TempDir {
    let operator = tempdir().unwrap();
    fs::rename(
        dir.path().join("alchemi.audit.json"),
        operator.path().join("contract.json"),
    )
    .unwrap();
    operator
}

#[test]
fn committed_challenges_require_independent_inputs_and_an_eligible_target() {
    let dir = fixture();
    let operator = external_contract(&dir);
    let path = operator.path().join("contract.json");
    let spec = path.to_str().unwrap();
    let head = git_commit(&dir);
    let inside = dir.path().join("inside.json");
    fs::copy(&path, &inside).unwrap();
    for args in [
        vec!["--head", "HEAD"],
        vec!["--workspace", spec],
        vec!["--at", "src/price.mjs:2"],
        vec!["--head", "HEAD", "--spec", inside.to_str().unwrap()],
        vec!["--head", "HEAD", "--spec", spec, "--workspace", spec],
        vec!["--head", "HEAD", "--spec", spec, "--checklist", spec],
        vec!["--head", "HEAD", "--spec", spec, "--promises"],
        vec!["--head", "HEAD", "--spec", spec, "--github-reviews", spec],
        vec![
            "--head",
            "HEAD",
            "--spec",
            spec,
            "--diff",
            &head,
            "--at",
            "src/price.mjs:2",
        ],
    ] {
        assert!(challenge(&dir, false, &args, 2).is_null());
    }
    for value in [
        "../other.js:1",
        "src/price.mjs:0",
        "src/price.mjs:99",
        "src/price.mjs:02",
        "test/price.test.mjs:1",
        "missing.ts:1",
    ] {
        assert!(
            challenge(
                &dir,
                false,
                &["--head", &head, "--spec", spec, "--at", value],
                2
            )
            .is_null()
        );
    }
    let missing = challenge(
        &dir,
        false,
        &["--head", "HEAD", "--spec", spec, "--at", "src/price.mjs:2"],
        2,
    );
    assert_eq!(missing["committed"]["headCommit"], head);
    assert_eq!(missing["verdict"], "incomplete");
    assert_eq!(
        missing["committed"]["target"],
        json!({"file":"src/price.mjs","line":2})
    );
    assert!(missing["committed"].get("workspaceSha256").is_none());
    assert!(!missing.to_string().contains(spec));
}

#[test]
#[ignore = "uses the pinned Node image and a committed offline workspace"]
fn workspace_challenge_ignores_dirty_files_then_detects_a_committed_regression_test() {
    let dir = fixture();
    let operator = external_contract(&dir);
    let contract = operator.path().join("contract.json");
    let root = dir.path();
    fs::write(root.join("package-lock.json"), "{}").unwrap();
    fs::write(root.join("PRIVATE_fixture.json"), "42").unwrap();
    // Node can resolve a member's own export without installing dependencies.
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["src"],"scripts":{"test":"node --test"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("src/package.json"),
        r#"{"name":"@shop/price","exports":"./price.mjs"}"#,
    )
    .unwrap();
    fs::write(root.join("src/member.test.mjs"),"import {price} from '@shop/price'; import assert from 'node:assert/strict'; assert.equal(price(1),5);").unwrap();
    fs::write(root.join("test/workspace.test.mjs"),
      "import {readFileSync} from 'node:fs'; import assert from 'node:assert/strict'; assert.equal(readFileSync('PRIVATE_fixture.json','utf8'),'42');").unwrap();
    fs::write(root.join("src/other.mjs"), "export const x=1+2;").unwrap();
    let base = git_commit(&dir);
    let src = root.join("src/price.mjs");
    fs::write(&src,"const ignored = 1 + 1;\nexport function price(items) {\nreturn items >= 10 ? items * 4 : items * 5;\n}").unwrap();
    let weak = git_commit(&dir);
    let plan = operator.path().join("plan.json");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("workspace-plan")
        .arg(root)
        .args([
            "--head",
            &weak,
            "--sandbox-image",
            &std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap(),
            "--include",
            "PRIVATE_fixture.json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    fs::write(&plan, &output.stdout).unwrap();
    let test = root.join("test/threshold.test.mjs");
    fs::write(&test,"import assert from 'node:assert/strict'; import {price} from '../src/price.mjs'; assert.equal(price(10),40);").unwrap();
    let strong = git_commit(&dir);
    fs::write(root.join("PRIVATE_fixture.json"), "0").unwrap();
    let changed = git_commit(&dir);
    fs::write(root.join(".alchemi.toml"), "invalid").unwrap();
    fs::write(&src, "throw Error('PRIVATE_dirty')").unwrap();
    let run = |head: &str, code| {
        challenge(
            &dir,
            true,
            &[
                "--head",
                head,
                "--diff",
                &base,
                "--workspace",
                plan.to_str().unwrap(),
                "--spec",
                contract.to_str().unwrap(),
                "--at",
                "src/price.mjs:3",
                "--limit",
                "1",
            ],
            code,
        )
    };
    assert!(run(&changed, 2).is_null());
    let original = run(&weak, 1);
    assert_eq!(original["committed"]["baseCommit"], base);
    assert_eq!(original["committed"]["headCommit"], weak);
    assert_eq!(
        original["committed"]["workspaceSha256"],
        alchemi_core::strengthen::digest(std::str::from_utf8(&output.stdout).unwrap())
    );
    assert_eq!(
        original["committed"]["contractSha256"],
        alchemi_core::strengthen::digest(&fs::read_to_string(&contract).unwrap())
    );
    assert_eq!(original["summary"]["available"], 3);
    assert_eq!(original["summary"]["confirmedGaps"], 1);
    assert_eq!(original["trials"][0]["line"], 3);
    assert!(
        original["trials"][0]["relatedTests"]
            .as_array()
            .unwrap()
            .contains(&json!("src/member.test.mjs"))
    );
    assert_eq!(original["trials"][0]["witnesses"], json!(["BULK case 1"]));
    let fixed = run(&strong, 0);
    assert_eq!(fixed["summary"]["detected"], 1);
    assert_eq!(fixed["trials"][0]["id"], original["trials"][0]["id"]);
    assert_ne!(fixed["snapshotId"], original["snapshotId"]);
    assert_eq!(
        fs::read_to_string(src).unwrap(),
        "throw Error('PRIVATE_dirty')"
    );
}
