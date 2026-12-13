use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

const BULK: &str = include_str!("../../../fixtures/node-tests/bulk.json");
const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn run(root: &Path, op: &str, image: &str, args: &[&str], code: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(args);
    if !image.is_empty() {
        cmd.arg("--sandbox-image")
            .arg(std::env::var(image).unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!err.contains("PRIVATE_"));
    assert!(!text.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    if !err.is_empty() && code == 2 {
        assert!(text.is_empty(), "{err}");
    }
    text
}

fn report(root: &Path, op: &str, image: &str, args: &[&str], code: i32) -> Value {
    serde_json::from_str(&run(
        root,
        op,
        image,
        &[args, &["--format", "json"]].concat(),
        code,
    ))
    .unwrap()
}

fn write(root: &Path, contract: &Value) {
    fs::write(root.join("alchemi.audit.json"), contract.to_string()).unwrap();
}

fn project() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::copy(
        fixture("challenge-discount/src/price.mjs"),
        root.join("src/price.mjs"),
    )
    .unwrap();
    fs::write(root.join("alchemi.audit.json"), BULK).unwrap();
    dir
}

fn tests(root: &Path, body: &str) {
    fs::write(
        root.join("price.test.mjs"),
        format!(
            r#"
import {{test,describe,it}} from "node:test";
import {{price}} from "./src/price.mjs";
{body}
"#
        ),
    )
    .unwrap();
}

#[test]
fn opt_in_is_strict_and_bound_to_the_snapshot() {
    let dir = project();
    let root = dir.path();
    let r = report(root, "audit", "", &[], 2);
    assert_eq!(r["checks"][0]["name"], "node:test");
    assert_eq!(r["checks"][0]["status"], "unverified");
    assert!(r["checks"][0].get("suite").is_none());
    let mut c: Value = serde_json::from_str(BULK).unwrap();
    c.as_object_mut().unwrap().remove("nodeTests");
    write(root, &c);
    let default = report(root, "audit", "", &[], 2);
    assert_eq!(default["checks"], json!([]));
    assert_ne!(default["snapshotId"], r["snapshotId"]);
    for bad in [
        Value::Null,
        json!({}),
        json!({"minTests":0}),
        json!({"minTests":10001}),
        json!({"minTests":1.5}),
        json!({"minTests":1,"command":"noop"}),
    ] {
        c["nodeTests"] = bad;
        write(root, &c);
        assert!(run(root, "audit", "", &[], 2).is_empty());
    }
    c["runtime"] = json!("python");
    c["nodeTests"] = json!({"minTests":1});
    write(root, &c);
    assert!(run(root, "audit", "", &[], 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Node image"]
fn discovery_rejects_missing_ambiguous_or_incomplete_evidence() {
    let dir = project();
    let root = dir.path();
    assert_eq!(
        report(root, "audit", NODE, &[], 2)["checks"][0]["status"],
        "unverified"
    );
    for invalid in [
        "console.log('ok 1 - PRIVATE_FAKE');",
        "import './PRIVATE_MISSING.mjs';",
        "test('a',()=>{});test('a',()=>{});",
        "describe.skip('group',()=>{});test('a',()=>{});test('b',()=>{});",
        "process.exit(0);",
    ] {
        tests(root, invalid);
        let r = report(root, "audit", NODE, &[], 2);
        assert_eq!(r["checks"][0]["status"], "unverified");
        assert!(r["checks"][0].get("suite").is_none());
    }
    tests(root, "test('PRIVATE_SMALL',()=>{});");
    assert_eq!(
        report(root, "audit", NODE, &[], 2)["checks"][0]["suite"]["passed"],
        1
    );
    tests(
        root,
        "test('a',()=>{});test('PRIVATE_BAD',()=>{throw Error('PRIVATE_REASON')});",
    );
    assert_eq!(
        report(root, "audit", NODE, &[], 1)["checks"][0]["suite"]["failed"],
        1
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn npm_success_cannot_cover_skips_and_todos() {
    let spec = fixture("node-tests/bulk.json");
    let r = report(
        &fixture("node-tests/skipped"),
        "audit",
        NODE,
        &["--spec", spec.to_str().unwrap()],
        2,
    );
    assert_eq!(r["verdict"], "incomplete");
    assert_eq!(r["checks"][1]["name"], "test");
    assert_eq!(r["checks"][1]["status"], "passed");
    let s = &r["checks"][0]["suite"];
    assert_eq!(s["passed"], 1);
    assert_eq!(s["skipped"], 2);
    assert_eq!(s["minTests"], 2);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn group_names_and_entry_files_distinguish_tests_independently_of_order() {
    let dir = project();
    let root = dir.path();
    tests(
        root,
        "test('outer',async t=>{await t.test('inner',()=>{})});",
    );
    assert_eq!(
        report(root, "audit", NODE, &[], 0)["checks"][0]["suite"]["collected"],
        2
    );
    let a = "describe('PRIVATE_A',()=>it('leaf',()=>{}));";
    let b = "describe('PRIVATE_B',()=>it('leaf',()=>{}));";
    tests(root, &format!("{a}{b}"));
    let first = report(root, "audit", NODE, &[], 0)["checks"][0]["suite"].clone();
    assert_eq!(first["collected"], 2);
    tests(root, &format!("{b}{a}"));
    assert_eq!(
        report(root, "audit", NODE, &[], 0)["checks"][0]["suite"],
        first
    );
    fs::copy(root.join("price.test.mjs"), root.join("other.test.mjs")).unwrap();
    let second = report(root, "audit", NODE, &[], 0);
    assert_eq!(second["checks"][0]["suite"]["collected"], 4);
    assert_ne!(second["checks"][0]["suite"]["id"], first["id"]);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_different_test_with_the_same_count_blocks_mutation_credit_and_repair() {
    let dir = project();
    let root = dir.path();
    tests(
        root,
        "test(price(10)===40?'a':'b',()=>{});test('c',()=>{});",
    );
    let trial = report(root, "challenge", NODE, &["--limit", "1"], 2);
    assert_eq!(trial["trials"][0]["result"], "inconclusive");
    assert_eq!(trial["summary"]["confirmedGaps"], 0);
    fs::copy(
        fixture("rewrite-price/src/price.mjs"),
        root.join("src/price.mjs"),
    )
    .unwrap();
    let r = report(root, "repair", NODE, &[], 1);
    assert_eq!(r["verified"], false);
    assert!(r["attempts"].as_array().unwrap().iter().any(|a| {
        a["regressions"]
            .as_array()
            .unwrap()
            .contains(&json!("Node test collection changed"))
    }));
    assert!(run(root, "repair", NODE, &["--format", "patch"], 1).is_empty());
    tests(root, "test('a',()=>{});test('c',()=>{});");
    assert_eq!(report(root, "repair", NODE, &[], 0)["verified"], true);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_generated_test_cannot_replace_an_original() {
    let dir = project();
    let root = dir.path();
    tests(
        root,
        r#"
import {readdirSync} from "node:fs";
test(readdirSync(".").some(f=>f.startsWith("alchemi_"))?"b":"a",()=>{});
test("c",()=>{});
"#,
    );
    assert!(
        run(
            root,
            "strengthen",
            NODE,
            &["--limit", "1", "--format", "patch"],
            2
        )
        .is_empty()
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_test_script_that_misses_a_native_failure_cannot_earn_detection_credit() {
    let dir = project();
    let root = dir.path();
    // npm explicitly selects only one file. Native discovery also runs the boundary assertion.
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"node --test price.test.mjs"}}"#,
    )
    .unwrap();
    tests(
        root,
        "test('regular',()=>{if(price(3)!==15)throw Error()});",
    );
    fs::write(
        root.join("boundary.test.mjs"),
        r#"
import {test} from "node:test";
import {price} from "./src/price.mjs";
test("boundary",()=>{if(price(10)!==40)throw Error("PRIVATE_BOUNDARY")});
"#,
    )
    .unwrap();
    let report = report(root, "challenge", NODE, &["--limit", "1"], 2);
    assert_eq!(report["trials"][0]["result"], "inconclusive");
    assert_eq!(report["trials"][0]["runs"][0]["test"], "unverified");
    assert_eq!(report["summary"]["detected"], 0);
    assert_eq!(report["summary"]["confirmedGaps"], 0);
}
