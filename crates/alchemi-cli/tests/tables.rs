use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

const BULK: &str = include_str!("../../../fixtures/decision-tables/bulk.json");
const DELIVERY: &str = include_str!("../../../fixtures/decision-tables/delivery.json");
const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const PYTHON: &str = "ALCHEMI_PYTHON_IMAGE";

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
    if !args.contains(&"--expand-tables") {
        assert!(!text.contains("PRIVATE_"));
    }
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

#[test]
fn expands_every_combination_in_order_and_retains_other_evidence() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut c: Value = serde_json::from_str(DELIVERY).unwrap();
    let r = &mut c["requirements"][0];
    r["cases"] =
        json!([{"module":"fees.py","export":"delivery","args":[0,"standard"],"expect":{"fee":5}}]);
    write(root, &c);
    let output = run(root, "audit", "", &["--expand-tables"], 0);
    let expanded: Value = serde_json::from_str(&output).unwrap();
    let req = &expanded["requirements"][0];
    assert!(req.get("table").is_none());
    let cases = req["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 7);
    for (i, fee) in [5, 12, 0, 12, 0, 12].into_iter().enumerate() {
        assert_eq!(
            cases[i + 1]["args"],
            json!([49 + i / 2, (["standard", "express"][i % 2])])
        );
        assert_eq!(cases[i + 1]["expect"], json!({"fee":fee}));
    }
    let checklist = dir.path().join("check.md");
    let title = c["requirements"][0]["title"].as_str().unwrap();
    let extra = format!(
        "- `DELIVERY` {title}\n|module|export|args|expect|\n|---|---|---|---|\n|fees.py|delivery|[55,\"standard\"]|{{\"fee\":0}}|\n"
    );
    fs::write(&checklist, &extra).unwrap();
    let args = &["--checklist", checklist.to_str().unwrap()];
    let audit = report(root, "audit", "", args, 2);
    let req = &audit["requirements"][0];
    assert_eq!(req["table"]["firstCase"], 2);
    assert_eq!(req["table"]["shape"], json!([3, 2]));
    assert_eq!(req["table"]["cells"][3], json!({"row":3,"positions":[2,2]}));
    assert_eq!(req["cases"].as_array().unwrap().len(), 8);
    assert!(
        req["cases"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["status"] == "unverified")
    );
    assert_eq!(audit["checklist"]["entries"][0]["exampleLines"], json!([4]));
    fs::write(
        &checklist,
        extra.replace("55,\"standard\"", "49,\"standard\""),
    )
    .unwrap();
    assert!(run(root, "audit", "", args, 2).is_empty());
    write(root, &expanded);
    assert!(run(root, "audit", "", &["--expand-tables"], 2).is_empty());
    let flat = report(root, "audit", "", &[], 2);
    assert!(flat["requirements"][0].get("table").is_none());
    assert_eq!(
        flat["requirements"][0]["cases"].as_array().unwrap().len(),
        7
    );
}

#[test]
fn no_partial_domain_ambiguous_policy_or_unsafe_math_can_pass() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let original: Value = serde_json::from_str(BULK).unwrap();
    for (pointer, value) in [
        ("", Value::Null),
        ("", Value::Null),
        ("/inputs", json!([])),
        ("/rows", json!([])),
        ("/inputs/0/range", json!([11, 9])),
        ("/inputs/0/range", json!([0, 32])),
        ("/inputs/0", json!({"values":[9,10,10]})),
        ("/inputs/0", json!({"values":[9,10.5]})),
        ("/inputs/0", json!({"values":[9,10,"PRIVATE_DATA"]})),
        ("/inputs/0", json!({"values":[9,10,9007199254740992_u64]})),
        ("/inputs/0", json!({"range":[9,9]})),
        ("/rows/0/when", json!([])),
        ("/rows/1/when/0", json!({"gt":10})),
        ("/rows/0/when/0", json!({"lte":10})),
        ("/rows/0/when/0", json!("any")),
        ("/rows/0/when/0", json!({"between":[10,9]})),
        ("/rows/0/when/0", json!({"eval":"PRIVATE_SCRIPT"})),
        ("/rows/1/then/linear/arg", json!(0)),
        ("/rows/1/then/linear/arg", json!(2)),
        ("/rows/1/then/linear/multiply", json!(9007199254740991_i64)),
        ("/rows/1/then", json!({"value":{"answer":2.5}})),
        (
            "/rows/1/then",
            json!({"linear":{"arg":1,"multiply":1,"add":9007199254740991_i64}}),
        ),
        (
            "/rows/1/then",
            json!({"linear":{"arg":1,"multiply":4,"typo":1}}),
        ),
        ("/rows/1/then", json!({"value":"x".repeat(16_384)})),
        ("/module", json!("../PRIVATE_PATH.mjs")),
        ("/module", json!("a.py")),
    ] {
        let mut v = original.clone();
        *v["requirements"][0]["table"].pointer_mut(pointer).unwrap() = value;
        write(p, &v);
        assert!(
            run(p, "audit", "", &["--expand-tables"], 2).is_empty(),
            "{pointer}"
        );
    }
    let mut v = original;
    let r = &mut v["requirements"][0];
    r["table"]["inputs"] = json!([{"range":[1,16]},{"values":[true,false]}]);
    for row in r["table"]["rows"].as_array_mut().unwrap() {
        row["when"].as_array_mut().unwrap().push(json!("any"));
    }
    write(p, &v);
    assert_eq!(
        report(p, "audit", "", &[], 2)["requirements"][0]["cases"]
            .as_array()
            .unwrap()
            .len(),
        32
    );
    v["requirements"][0]["cases"] = json!([{"module":"a.js","export":"f","args":[],"expect":null}]);
    write(p, &v);
    assert!(run(p, "audit", "", &[], 2).is_empty());
}

#[test]
fn equivalent_outputs_bind_the_rule_definition_and_private_literals_stay_off_reports() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let mut v: Value = serde_json::from_str(BULK).unwrap();
    v["requirements"][0]["table"]["inputs"] =
        json!([{"range":[9,11]},{"values":[null,{"k":"PRIVATE_ARG"}]}]);
    v["requirements"][0]["table"]["rows"] = json!([
        {"when":[{"between":[9,9]},"any"],"then":{"value":null}},
        {"when":[{"gt":9},{"eq":null}],"then":{"linear":{"arg":1,"multiply":-2,"add":7}}},
        {"when":[{"gt":9},{"eq":{"k":"PRIVATE_ARG"}}],"then":{"value":"PRIVATE_RESULT"}}
    ]);
    write(p, &v);
    let before = report(p, "audit", "", &[], 2);
    let expanded = run(p, "audit", "", &["--expand-tables"], 0);
    let data: Value = serde_json::from_str(&expanded).unwrap();
    assert_eq!(data["requirements"][0]["cases"][2]["expect"], -13);
    assert!(expanded.contains("PRIVATE_RESULT"));
    assert!(run(p, "audit", "", &["--format", "html"], 2).contains("Decision table"));
    assert!(run(p, "audit", "", &[], 2).contains("6 combinations"));
    v["requirements"][0]["table"]["rows"][0]["when"][0] = json!({"eq":9});
    write(p, &v);
    assert_eq!(expanded, run(p, "audit", "", &["--expand-tables"], 0));
    assert_ne!(
        before["snapshotId"],
        report(p, "audit", "", &[], 2)["snapshotId"]
    );
    assert!(run(p, "audit", "", &["--expand-tables", "--format", "json"], 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_passed_rewrite_fails_at_ten_and_the_verified_repair_and_new_test_cover_that_cell() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let original = fixture("rewrite-price");
    for file in [
        "src/price.mjs",
        "test/price.test.mjs",
        "package.json",
        "alchemi.audit.json",
    ] {
        fs::create_dir_all(p.join(file).parent().unwrap()).unwrap();
        fs::copy(original.join(file), p.join(file)).unwrap();
    }
    let spec = fixture("decision-tables/bulk.json");
    let args = ["--spec", spec.to_str().unwrap()];
    let old = report(p, "audit", NODE, &[], 0);
    let broken = report(p, "audit", NODE, &args, 1);
    assert_eq!(broken["checks"][0]["status"], "passed");
    let cases = &broken["requirements"][0]["cases"];
    assert_eq!(cases[0]["status"], "passed");
    assert_eq!(cases[1]["status"], "failed");
    assert_eq!(cases[2]["status"], "passed");
    assert!(cases[1]["evidence"].as_str().unwrap().contains("row 2"));
    assert!(!broken.to_string().contains("Expected 40"));
    assert_eq!(broken["issues"][0]["rule"], "testing.missed-case");
    let patch = |s: &Value, code| {
        run(
            p,
            "repair",
            NODE,
            &[
                args[0],
                args[1],
                "--snapshot",
                s.as_str().unwrap(),
                "--format",
                "patch",
            ],
            code,
        )
    };
    assert!(patch(&old["snapshotId"], 2).is_empty());
    let diff = patch(&broken["snapshotId"], 0);
    assert!(diff.contains("items >= 10"));
    assert!(
        fs::read_to_string(p.join("src/price.mjs"))
            .unwrap()
            .contains("items > 10")
    );
    let file = dir.path().join("candidate.patch");
    fs::write(&file, diff).unwrap();
    assert!(
        Command::new("git")
            .current_dir(p)
            .arg("apply")
            .arg(file)
            .status()
            .unwrap()
            .success()
    );
    let fixed = report(p, "audit", NODE, &args, 0);
    let proof = report(
        p,
        "strengthen",
        NODE,
        &[
            args[0],
            args[1],
            "--snapshot",
            fixed["snapshotId"].as_str().unwrap(),
            "--limit",
            "1",
        ],
        0,
    );
    assert_eq!(proof["verified"], true);
    assert_eq!(proof["tests"][0]["witnesses"], json!(["BULK case 2"]));
    assert_eq!(proof["before"]["summary"]["confirmedGaps"], 1);
    assert_eq!(proof["after"]["summary"]["detected"], 1);
}

#[test]
#[ignore = "uses the pinned Python image"]
fn python_table_catches_one_interaction_while_the_project_suite_passes() {
    let path = fixture("decision-tables/delivery.json");
    let r = report(
        &fixture("delivery"),
        "audit",
        PYTHON,
        &["--spec", path.to_str().unwrap()],
        1,
    );
    assert_eq!(r["checks"][0]["status"], "passed");
    let req = &r["requirements"][0];
    assert_eq!(req["table"]["cells"][3]["positions"], json!([2, 2]));
    let failures: Vec<_> = req["cases"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (c["status"] == "failed").then_some(i + 1))
        .collect();
    assert_eq!(failures, [4]);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn comparison_export_keeps_the_table_without_duplicating_generated_cases() {
    let dir = tempdir().unwrap();
    let base = dir.path().join("reference");
    let project = dir.path().join("candidate");
    for (p, rule) in [(&base, ">="), (&project, ">")] {
        fs::create_dir_all(p.join("src")).unwrap();
        fs::write(
            p.join("src/price.mjs"),
            format!("export const price=n=>n * (n {rule} 10 ? 4 : 5);"),
        )
        .unwrap();
    }
    let mut v: Value = serde_json::from_str(BULK).unwrap();
    let t = &mut v["requirements"][0]["table"];
    t["inputs"][0]["range"] = json!([9, 9]);
    t["rows"].as_array_mut().unwrap().pop();
    write(&base, &v);
    let export = run(
        &project,
        "compare",
        NODE,
        &[
            "--against",
            base.to_str().unwrap(),
            "--limit",
            "1",
            "--format",
            "spec",
        ],
        0,
    );
    let expanded: Value = serde_json::from_str(&export).unwrap();
    assert!(
        expanded["requirements"][0]["cases"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(expanded["requirements"][1]["cases"][0]["args"], json!([10]));
    write(&project, &expanded);
    let replay = report(&project, "audit", NODE, &[], 1);
    assert_eq!(
        replay["requirements"][0]["cases"].as_array().unwrap().len(),
        1
    );
    assert_eq!(replay["requirements"][1]["status"], "failed");
}
