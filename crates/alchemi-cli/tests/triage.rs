mod history;
use alchemi_core::strengthen::digest;
use history::{command, commit, git, project};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const SPEC: &str = include_str!("../../../fixtures/triage/contract.json");
const GOOD: &str = include_str!("../../../fixtures/test-replay/base/price.mjs");
const BAD: &str = include_str!("../../../fixtures/test-replay/change/price.mjs");
const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const KEY: &str = "PRICE case 1";

fn invoke(p: &Path, op: &str, image: Option<&str>) -> Command {
    let (id, endpoint) = if let Some(var) = image {
        (
            std::env::var(var).unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    } else {
        (
            format!("sha256:{}", "0".repeat(64)),
            p.join("missing.sock").to_str().unwrap().to_string(),
        )
    };
    let mut c = command(p, env!("CARGO_BIN_EXE_alchemi"));
    c.args([
        op,
        "--spec",
        "../contract.json",
        "--sandbox-image",
        &id,
        "--docker-socket",
        &endpoint,
    ]);
    c
}

fn ci(p: &Path, image: Option<&str>) -> String {
    let output = invoke(p, "ci", image)
        .args(["--base", "HEAD^", "--output", "../bundle"])
        .output()
        .unwrap();
    assert!(matches!(output.status.code(), Some(1 | 2)), "{:?}", output);
    let path = p.join("../bundle/review.json");
    let run = digest(&fs::read_to_string(path).unwrap());
    assert!(
        fs::read_to_string(p.join("../bundle/digest.md"))
            .unwrap()
            .contains(&run)
    );
    run
}

fn triage(p: &Path, run: &str, key: &str, image: Option<&str>, code: i32) -> Value {
    let output = invoke(p, "triage", image)
        .args([
            "--test",
            key,
            "--report",
            "../bundle/review.json",
            "--run",
            run,
        ])
        .output()
        .unwrap();
    let out = String::from_utf8(output.stdout).unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{err} {out}");
    for private in [
        "PRIVATE_",
        "price.mjs",
        "rate.mjs",
        "function price",
        "return ",
        "bundle/review.json",
    ] {
        assert!(
            !out.contains(private) && !err.contains(private),
            "leaked {private}"
        );
    }
    if out.is_empty() {
        assert_eq!(code, 2);
        return Value::String(err);
    }
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["runId"], run);
    assert_eq!(report["test"], key);
    assert_eq!(report["current"]["commit"], git(p, &["rev-parse", "HEAD"]));
    assert_eq!(
        report["baseline"]["commit"],
        git(p, &["rev-parse", "HEAD^"])
    );
    report
}

#[test]
fn rejects_stale_duplicate_and_misbound_artifacts() {
    let dir = project(SPEC);
    let p = &dir.path().join("repo");
    commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", BAD);
    fs::create_dir(dir.path().join("bundle")).unwrap();
    let file = dir.path().join("bundle/review.json");
    let invalid = |raw: &str, id: &str| {
        fs::write(&file, raw).unwrap();
        triage(p, id, KEY, None, 2).as_str().unwrap().to_string()
    };
    assert!(invalid("{}", &"0".repeat(64)).contains("digest mismatch"));
    let duplicate = r#"{"version":1,"version":1}"#;
    assert!(invalid(duplicate, &digest(duplicate)).contains("unique-key"));
    let mut forged = serde_json::json!({"version":1,"verdict":"blocked","comparison":{"image":format!("sha256:{}","0".repeat(64))},"baseCommit":"HEAD"});
    let raw = forged.to_string();
    assert!(invalid(&raw, &digest(&raw)).contains("full local"));
    forged["baseCommit"] = git(p, &["rev-parse", "HEAD^"]).into();
    let raw = forged.to_string();
    assert!(invalid(&raw, &digest(&raw)).contains("snapshot differs"));
}

#[test]
#[ignore = "uses the local Docker CLI with a nonexistent socket"]
fn unavailable_endpoint_requires_two_failed_independent_controls() {
    let dir = project(SPEC);
    let p = &dir.path().join("repo");
    commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", BAD);
    let r = triage(p, &ci(p, None), KEY, None, 0);
    assert_eq!(r["verdict"], "infrastructure");
    assert_eq!(r["health"], serde_json::json!([false, false]));
    assert!(r["restoration"].is_null());
}

#[test]
#[ignore = "uses the local Node sandbox"]
fn binds_the_contract_and_ignores_worktree_and_index_edits() {
    let dir = project(include_str!("../../../fixtures/bisect/contract.json"));
    let p = &dir.path().join("repo");
    fs::create_dir(p.join("test")).unwrap();
    fs::write(
        p.join("test/price.test.mjs"),
        include_str!("../../../fixtures/test-replay/base/test/price.test.mjs"),
    )
    .unwrap();
    commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", BAD);
    let id = ci(p, Some(NODE));
    fs::write(p.join("price.mjs"), "PRIVATE_STAGED").unwrap();
    git(p, &["add", "."]);
    fs::write(p.join("price.mjs"), "PRIVATE_UNSTAGED").unwrap();
    let state = || [git(p, &["diff"]), git(p, &["diff", "--cached"])];
    let before = state();
    for key in [KEY, "node:test"] {
        let r = triage(p, &id, key, Some(NODE), 0);
        assert_eq!(r["verdict"], "regression");
        assert_eq!(r["current"]["attempts"][0], r["current"]["attempts"][1]);
        assert_eq!(r["baseline"]["attempts"][0]["signal"], "passed");
        assert!(r["health"].is_null() && r["restoration"].is_null());
        assert_eq!(state(), before);
    }
    fs::write(dir.path().join("contract.json"), SPEC).unwrap();
    let err = triage(p, &id, KEY, Some(NODE), 2);
    assert!(err.as_str().unwrap().contains("snapshot differs"));
}

#[test]
#[ignore = "uses the local Node sandbox"]
fn only_a_passing_restoration_establishes_a_missing_module() {
    for still_broken in [false, true] {
        let dir = project(SPEC);
        let p = &dir.path().join("repo");
        let source = include_str!("../../../fixtures/triage/price.mjs");
        fs::write(
            p.join("rate.mjs"),
            include_str!("../../../fixtures/triage/rate.mjs"),
        )
        .unwrap();
        commit(p, "price.mjs", source);
        fs::remove_file(p.join("rate.mjs")).unwrap();
        commit(
            p,
            "price.mjs",
            &source.replace(
                "return items",
                if still_broken {
                    "return 99"
                } else {
                    "return items"
                },
            ),
        );
        let id = ci(p, Some(NODE));
        let r = triage(p, &id, KEY, Some(NODE), if still_broken { 2 } else { 0 });
        assert_eq!(
            r["verdict"],
            if still_broken {
                "inconclusive"
            } else {
                "dependency"
            }
        );
        assert_eq!(
            r["restoration"]["attempts"][1]["signal"],
            if still_broken {
                "output-mismatch"
            } else {
                "passed"
            }
        );
        assert!(!p.join("rate.mjs").exists());
    }
}

#[test]
#[ignore = "uses the local Python sandbox"]
fn a_stable_preexisting_failure_is_not_new() {
    let dir = project(
        &SPEC
            .replace("price.mjs", "price.py")
            .replace("\"version\": 1", "\"version\":1,\"runtime\":\"python\""),
    );
    let p = &dir.path().join("repo");
    commit(p, "price.py", "def price(n): return 5*n\n");
    commit(p, "price.py", "def price(n): return 5*n\n# PRIVATE_ONLY\n");
    let image = Some("ALCHEMI_PYTHON_IMAGE");
    let r = triage(p, &ci(p, image), KEY, image, 0);
    assert_eq!(r["verdict"], "existing-failure");
}

#[test]
#[ignore = "uses the local Docker CLI with a nonexistent socket"]
fn absent_entry_point_cannot_be_explained_by_an_unavailable_runner() {
    let dir = project(SPEC);
    let p = &dir.path().join("repo");
    commit(p, "different.mjs", GOOD);
    commit(p, "different.mjs", BAD);
    let r = triage(p, &ci(p, None), KEY, None, 2);
    assert_eq!(r["verdict"], "inconclusive");
    assert!(r["health"].is_null());
}

#[test]
#[ignore = "uses the local Node sandbox"]
fn empty_collection_is_not_an_outage() {
    let dir = project(include_str!("../../../fixtures/bisect/contract.json"));
    let p = &dir.path().join("repo");
    commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", BAD);
    let r = triage(p, &ci(p, Some(NODE)), "node:test", Some(NODE), 2);
    assert_eq!(r["verdict"], "inconclusive");
    assert!(r["current"]["suiteId"].is_string());
    assert!(r["health"].is_null());
}

#[test]
#[ignore = "uses the local Node sandbox"]
fn a_healthy_runner_does_not_explain_unverified_guest_results() {
    let dir = project(include_str!("../../../fixtures/bisect/contract.json"));
    let p = &dir.path().join("repo");
    fs::write(p.join("price.test.mjs"), "import './PRIVATE_MISSING.mjs';").unwrap();
    commit(p, "price.mjs", GOOD);
    commit(p, "price.mjs", BAD);
    let r = triage(p, &ci(p, Some(NODE)), "node:test", Some(NODE), 2);
    assert_eq!(r["verdict"], "inconclusive");
    assert_eq!(r["health"], serde_json::json!([true, true]));
}
