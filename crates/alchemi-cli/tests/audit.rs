use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::tempdir;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audit-store")
}
fn run(root: &Path, args: &[&str], code: i32) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn audit(root: &Path, args: &[&str], code: i32) -> Value {
    let mut flags = vec!["--format", "json"];
    flags.extend_from_slice(args);
    serde_json::from_slice(&run(root, &flags, code).stdout).unwrap()
}
fn copy_store(root: &Path) {
    for file in [
        "src/cart.mjs",
        "src/postage.mjs",
        "test/cart.test.mjs",
        "package.json",
        "README.md",
        "alchemi.audit.json",
    ] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::copy(fixture().join(file), root.join(file)).unwrap();
    }
}

#[test]
fn e2e_paths_keep_budget_checks_and_declarations_cannot_bridge_coverage() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("e2e")).unwrap();
    fs::write(
        root.join("alchemi.audit.json"),
        r#"{"version":1,"requirements":[],"budgets":{"maxModuleBytes":55,"maxFunctionLines":2}}"#,
    )
    .unwrap();
    fs::write(root.join("uncovered.ts"), "export const value=3;").unwrap();
    fs::write(root.join("types.d.ts"), "export * from './uncovered';").unwrap();
    fs::write(
        root.join("e2e/cart.ts"),
        "import '../types.d.ts';\nexport function verify() {\n  return true;\n}\n",
    )
    .unwrap();
    let r = audit(root, &[], 1);
    let modules = r["modules"].as_array().unwrap();
    let module = |file: &str| modules.iter().find(|m| m["file"] == file).unwrap();
    assert_eq!(module("e2e/cart.ts")["test"], true);
    assert_eq!(module("types.d.ts")["reachedByTest"], Value::Null);
    assert_eq!(module("uncovered.ts")["reachedByTest"], false);
    let issues = r["issues"].as_array().unwrap();
    assert!(
        issues
            .iter()
            .any(|i| i["file"] == "uncovered.ts" && i["rule"] == "testing.no-import")
    );
    for rule in ["budget.function-lines", "budget.module-bytes"] {
        assert!(
            issues
                .iter()
                .any(|i| i["file"] == "e2e/cart.ts" && i["rule"] == rule),
            "{issues:?}"
        );
    }
}

#[test]
fn syntax_and_tests_do_not_prove_intent_without_execution() {
    let report = audit(&fixture(), &[], 2);
    assert_eq!(report["verdict"], "incomplete");
    assert_eq!(report["requirements"][0]["status"], "unverified");
    assert_eq!(report["summary"]["passed"], 0);
    assert_eq!(report["summary"]["unverified"], 2);
    assert_eq!(report["summary"]["testFiles"], 1);
    assert_eq!(report["summary"]["sourceFiles"], 2);
    assert_eq!(report, audit(&fixture(), &[], 2));
}

#[test]
fn draft_extracts_unverified_claims_and_ignores_fences() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("README.md"),"# Cart\n## Features\n- [x] Refund an order\n- [ ] Show receipts\n```\n- example only\n```\n## Setup\n- run me\n").unwrap();
    let draft: Value = serde_json::from_slice(&run(dir.path(), &["--draft"], 0).stdout).unwrap();
    assert_eq!(draft["requirements"].as_array().unwrap().len(), 2);
    assert_eq!(draft["requirements"][0]["title"], "Refund an order");
    fs::write(dir.path().join("alchemi.audit.json"), draft.to_string()).unwrap();
    let data = audit(dir.path(), &[], 2);
    assert_eq!(data["summary"]["unverified"], 2);
    assert!(
        data["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] != "passed")
    );
}

#[test]
fn diff_follows_transitive_users_and_tests_across_cycles() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    copy_store(root);
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(root)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["init", "-q"]);
    git(&["add", "--", "."]);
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
    fs::write(
        root.join("src/postage.mjs"),
        "import './cart.mjs'; export function postage(){return 0;}",
    )
    .unwrap();
    let data = audit(root, &["--diff", "HEAD"], 2);
    assert_eq!(data["impact"]["changed"], json!(["src/postage.mjs"]));
    assert_eq!(data["impact"]["dependents"], json!(["src/cart.mjs"]));
    assert_eq!(data["impact"]["tests"], json!(["test/cart.test.mjs"]));
    fs::remove_file(root.join("src/postage.mjs")).unwrap();
    let deleted = audit(root, &["--diff", "HEAD"], 2);
    assert_eq!(deleted["impact"]["tests"], json!(["test/cart.test.mjs"]));
}

#[test]
fn audit_detects_stubs_empty_catches_skipped_tests_and_budgets() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("app.ts"),"export function save() { try { fetch('x'); } catch (e) { /* oops */ } }\nfunction load(){ throw new Error('Not implemented'); }").unwrap();
    fs::write(root.join("app.test.ts"), "test.skip('save', () => {});").unwrap();
    fs::write(
        root.join("alchemi.audit.json"),
        r#"{"version":1,"requirements":[],"budgets":{"maxModuleBytes":20}}"#,
    )
    .unwrap();
    let data = audit(root, &[], 1);
    let ids: Vec<_> = data["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["rule"].as_str().unwrap())
        .collect();
    for id in [
        "quality.empty-catch",
        "quality.stub",
        "testing.skipped",
        "budget.module-bytes",
    ] {
        assert!(ids.contains(&id), "{ids:?}");
    }
}

#[test]
fn invalid_contracts_dont_leak_input_or_run_project_scripts() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"touch RAN","build":"touch RAN"}}"#,
    )
    .unwrap();
    for input in [
        r#"{"version":1,"command":"PRIVATE_INPUT","requirements":[]}"#,
        r#"{"version":1,"requirements":[{"id":"a","title":"A"},{"id":"a","title":"B"}]}"#,
        r#"{"version":1,"requirements":[{"id":"a","title":"A","cases":[{"module":"../outside.js","export":"save","args":[],"expect":true}]}]}"#,
        r#"{"version":1,"requirements":[{"id":"a","title":"A","cases":[{"module":"app.js","export":"save","args":[]}]}]}"#,
    ] {
        fs::write(root.join("alchemi.audit.json"), input).unwrap();
        let out = run(root, &[], 2);
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("PRIVATE_INPUT"));
    }
    assert!(!root.join("RAN").exists());
}

#[test]
fn html_is_standalone_and_treats_repo_text_as_data() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("README.md"),
        "## Requirements\n- </script><script>window.pwned=1</script>",
    )
    .unwrap();
    let out = run(dir.path(), &["--format", "html"], 2);
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("Content-Security-Policy") && html.contains("Alchemi"));
    assert!(!html.contains("<script>window.pwned") && !html.contains("unsafe-inline"));
}

fn runtime(python: bool) -> Vec<String> {
    vec![
        "--docker-socket".into(),
        std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        "--sandbox-image".into(),
        std::env::var(if python {
            "ALCHEMI_PYTHON_IMAGE"
        } else {
            "ALCHEMI_SANDBOX_IMAGE"
        })
        .unwrap(),
    ]
}
#[test]
#[ignore = "runs real acceptance checks in Docker"]
fn green_project_tests_still_fail_a_requirement_then_pass_after_correction() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    copy_store(root);
    let flags = runtime(false);
    let args: Vec<_> = flags.iter().map(String::as_str).collect();
    let broken = audit(root, &args, 1);
    assert!(
        broken["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "test" && c["status"] == "passed")
    );
    assert_eq!(broken["summary"]["passed"], 1);
    assert_eq!(broken["requirements"][1]["status"], "failed");
    assert_eq!(broken["requirements"][1]["cases"][1]["samples"], 5);
    assert_eq!(broken["summary"]["failed"], 1);
    assert_eq!(broken["issues"][0]["rule"], "testing.missed-case");
    assert!(
        broken["issues"][0]["action"]
            .as_str()
            .unwrap()
            .contains("test/cart.test.mjs")
    );
    let file = root.join("src/postage.mjs");
    fs::write(
        &file,
        fs::read_to_string(&file).unwrap().replace("> 50", ">= 50"),
    )
    .unwrap();
    let fixed = audit(root, &args, 0);
    assert_eq!(fixed["verdict"], "passed");
    assert_eq!(fixed["summary"]["passed"], 2);
    assert_ne!(broken["snapshotId"], fixed["snapshotId"]);
}

#[test]
#[ignore = "runs Python acceptance checks in Docker"]
fn python_cases_are_independent_and_untrusted_output_is_private() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("app.py"),
        "def price(n):\n print('PRIVATE_INPUT')\n open('scratch','w').close()\n return n * 2\n",
    )
    .unwrap();
    fs::write(root.join("alchemi.audit.json"),r#"{"version":1,"runtime":"python","requirements":[{"id":"A","title":"Double","cases":[{"module":"app.py","export":"price","args":[3],"expect":6}]}]}"#).unwrap();
    let flags = runtime(true);
    let args: Vec<_> = flags.iter().map(String::as_str).collect();
    let output = audit(root, &args, 0);
    assert!(!output.to_string().contains("PRIVATE_INPUT"));
    assert!(!root.join("scratch").exists());
    assert_eq!(output["requirements"][0]["status"], "passed");
}

#[test]
fn external_contract_wins_and_imports_preserve_only_safe_evidence() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    copy_store(root);
    let contract = root.join("independent.json");
    fs::write(
        &contract,
        r#"{"version":1,"requirements":[{"id":"R1","title":"A different requirement"}]}"#,
    )
    .unwrap();
    let report = root.join("report.json");
    fs::write(&report,r#"[{"RuleID":"synthetic","File":"src/cart.mjs","StartLine":1,"EndLine":1,"Secret":"PRIVATE_INPUT"}]"#).unwrap();
    let data = audit(
        root,
        &[
            "--spec",
            contract.to_str().unwrap(),
            "--gitleaks-report",
            report.to_str().unwrap(),
        ],
        1,
    );
    assert_eq!(data["contract"], "external");
    assert_eq!(data["requirements"][0]["id"], "R1");
    assert_eq!(data["externalAnalyzers"], json!(["gitleaks"]));
    assert_eq!(data["issues"][0]["rule"], "gitleaks.synthetic");
    assert!(!data.to_string().contains("PRIVATE_INPUT"));
}

#[test]
fn absent_engine_and_empty_checks_cannot_pass_or_run_on_host() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    copy_store(root);
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"exit 0","typecheck":"touch RAN"}}"#,
    )
    .unwrap();
    let id = format!("sha256:{}", "0".repeat(64));
    let data = audit(
        root,
        &[
            "--sandbox-image",
            &id,
            "--docker-socket",
            root.join("absent.sock").to_str().unwrap(),
        ],
        2,
    );
    assert_eq!(data["verdict"], "incomplete");
    assert_eq!(data["checks"][0]["status"], "unverified");
    assert_eq!(data["checks"][1]["status"], "unverified");
    assert!(!root.join("RAN").exists());
    assert_eq!(data["summary"]["unverified"], 2);
}

#[test]
#[ignore = "runs latency and structured return value cases in Docker"]
fn measured_budget_and_structured_results_gate_the_verdict() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("app.mjs"),
        r#"
        import { existsSync } from 'node:fs';
        export async function run(x) {
          if (existsSync('alchemi.audit.json') || existsSync('.env')) throw Error();
          console.log("PRIVATE_INPUT");
          await new Promise(resolve => setTimeout(resolve, 12));
          return { result: [x, null, true] };
        }
    "#,
    )
    .unwrap();
    fs::write(root.join(".env"), "PRIVATE_INPUT").unwrap();
    let case =
        json!({"module":"app.mjs","export":"run","args":[3],"expect":{"result":[3.0,null,true]}});
    let mut slow = case.clone();
    slow["maxMedianMs"] = json!(1);
    let spec = json!({"version":1,"requirements":[{"id":"S","title":"Speed","cases":[case,slow]}]});
    fs::write(root.join("alchemi.audit.json"), spec.to_string()).unwrap();
    let flags = runtime(false);
    let args: Vec<_> = flags.iter().map(String::as_str).collect();
    let data = audit(root, &args, 1);
    let cases = &data["requirements"][0]["cases"];
    assert_eq!(cases[0]["status"], "passed");
    assert_eq!(cases[1]["status"], "failed");
    assert_eq!(cases[1]["samples"], 5);
    assert!(cases[1]["medianMs"].as_f64().unwrap() > 1.0);
    assert!(!data.to_string().contains("PRIVATE_INPUT"));
}
