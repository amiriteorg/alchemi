use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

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
    if !args.contains(&"--expand-cases") {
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
fn enumeration_is_complete_and_preserves_input_checks_and_provenance() {
    let root = fixture("distinct-node");
    let expanded = run(&root, "audit", "", &["--expand-cases"], 0);
    let literal: Value = serde_json::from_str(&expanded).unwrap();
    let r = &literal["requirements"][0];
    assert!(r.get("invariants").is_none());
    let cases = r["cases"].as_array().unwrap();
    assert_eq!(
        cases
            .iter()
            .map(|c| c["args"][0].clone())
            .collect::<Vec<_>>(),
        vec![
            json!(["A", "A", "B"]),
            json!(["A", "B", "A"]),
            json!(["B", "A", "A"]),
            json!(["A", "A", "A", "B"]),
            json!(["A", "A", "B", "B"]),
        ]
    );
    assert!(
        cases
            .iter()
            .all(|c| c["preserveArgs"] == true && c["expect"] == 2)
    );
    let preview = report(&root, "audit", "", &[], 2);
    let req = &preview["requirements"][0];
    assert_eq!(
        req["invariants"][0],
        json!({"rule":{"permutations":1},"case":1,"pattern":[1,1,3],"firstCase":2,"orders":[[1,3,2],[3,1,2]]})
    );
    assert_eq!(
        req["invariants"][1]["orders"],
        json!([[1, 1, 2, 3], [1, 2, 3, 3]])
    );
    assert!(
        req["cases"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] == "unverified" && c["samples"] == 0)
    );
    let dir = tempdir().unwrap();
    write(dir.path(), &literal);
    let spec = dir.path().join("alchemi.audit.json");
    let flat = report(&root, "audit", "", &["--spec", spec.to_str().unwrap()], 2);
    let original = report(
        &root,
        "audit",
        "",
        &["--spec", root.join("alchemi.audit.json").to_str().unwrap()],
        2,
    );
    assert_eq!(req["cases"], flat["requirements"][0]["cases"]);
    assert_ne!(original["snapshotId"], flat["snapshotId"]);
    assert!(run(&root, "audit", "", &[], 2).contains("Reorder argument 1 from case 1"));
}

fn contract() -> Value {
    json!({"version":1,"requirements":[{"id":"R","title":"Stable","cases":[
        {"module":"math.mjs","export":"sum","args":[[1,2,3],4,5],"expect":15,"maxMedianMs":9}
    ],"invariants":[{"case":1,"rule":{"permutations":1}}]}]})
}

#[test]
fn derivations_do_not_displace_tables_or_added_checklist_answers() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut c = contract();
    c["requirements"][0]["invariants"] =
        json!([{"case":1,"rule":{"reverse":1}},{"case":1,"rule":{"swap":[2,3]}}]);
    c["requirements"][0]["table"] = json!({"module":"math.mjs","export":"double","inputs":[{"values":[5]}],
        "rows":[{"when":["any"],"then":{"value":10}}]});
    write(root, &c);
    let expanded: Value =
        serde_json::from_str(&run(root, "audit", "", &["--expand-cases"], 0)).unwrap();
    let cases = &expanded["requirements"][0]["cases"];
    assert_eq!(cases[1]["args"], json!([5]));
    assert_eq!(cases[2]["args"], json!([[3, 2, 1], 4, 5]));
    assert_eq!(cases[3]["args"], json!([[1, 2, 3], 5, 4]));
    assert_eq!(cases[3]["maxMedianMs"], 9.0);
    let checklist = root.join("review.md");
    let add = |value| {
        fs::write(&checklist,format!("- Stable\n| Module | Export | Args | Expect |\n| --- | --- | --- | --- |\n| math.mjs | sum | [[3,2,1],4,5] | {value} |\n")).unwrap()
    };
    add(15);
    let opts = ["--checklist", checklist.to_str().unwrap()];
    let r = report(root, "audit", "", &opts, 2);
    let item = &r["requirements"][0];
    assert_eq!(item["table"]["firstCase"], 2);
    assert_eq!(item["invariants"][1]["firstCase"], 4);
    assert_eq!(item["cases"].as_array().unwrap().len(), 5);
    assert_eq!(r["checklist"]["entries"][0]["exampleLines"], json!([4]));
    add(16);
    assert!(run(root, "audit", "", &opts, 2).is_empty());
}

#[test]
fn invalid_vacuous_overlapping_and_excess_rules_cannot_pass() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for (path, value) in [
        ("/invariants/0/case", json!(0)),
        ("/invariants/0/case", json!(2)),
        ("/invariants/0/rule", json!({"permutations":2})),
        ("/invariants/0/rule", json!({"reverse":0})),
        ("/invariants/0/rule", json!({"swap":[1,1]})),
        ("/invariants/0/rule", json!({"swap":[1,4]})),
        (
            "/invariants/0/rule",
            json!({"arbitrary":"PRIVATE_FUNCTION"}),
        ),
        ("/invariants/0/rule", json!({"duplicateEach":1,"reverse":1})),
        (
            "/invariants/0",
            json!({"case":1,"rule":{"reverse":1},"firstCase":7}),
        ),
        (
            "/invariants",
            json!([{"case":1,"rule":{"permutations":1}},{"case":1,"rule":{"reverse":1}}]),
        ),
        ("/cases/0/args/0", json!([])),
        ("/cases/0/args/0", json!([1, 1])),
        ("/cases/0/args/0", json!([1, 2, 3, 4, 5])),
        ("/cases/0/args/0", json!([0, 9007199254740992i64])),
        (
            "/cases/0/args/0",
            json!([1,{"label":"PRIVATE_TEST","n":1.5}]),
        ),
    ] {
        let mut c = contract();
        *c["requirements"][0].pointer_mut(path).unwrap() = value;
        write(root, &c);
        assert!(
            run(root, "audit", "", &["--expand-cases"], 2).is_empty(),
            "{path}"
        );
    }
    let mut c = contract();
    c["requirements"][0]["cases"][0]["args"][0] = json!([{"s":"PRIVATE_TEST"},false,true,null]);
    write(root, &c);
    let r = report(root, "audit", "", &[], 2);
    let list = &r["requirements"][0]["invariants"][0]["orders"];
    assert_eq!(list.as_array().unwrap().len(), 23);
    let mut variant = c.clone();
    variant["requirements"][0]["invariants"][0]["rule"] = json!({"reverse":1});
    write(root, &variant);
    assert!(!run(root, "audit", "", &["--format", "html"], 2).contains("PRIVATE_TEST"));
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn equivalent_input_exposes_a_blind_spot_in_two_passing_project_suites() {
    for (name, image) in [("distinct-node", NODE), ("distinct-python", PYTHON)] {
        let project = fixture(name);
        let mut plain: Value =
            serde_json::from_str(&fs::read_to_string(project.join("alchemi.audit.json")).unwrap())
                .unwrap();
        plain["requirements"][0]
            .as_object_mut()
            .unwrap()
            .remove("invariants");
        let dir = tempdir().unwrap();
        write(dir.path(), &plain);
        let path = dir.path().join("alchemi.audit.json");
        let seed = report(
            &project,
            "audit",
            image,
            &["--spec", path.to_str().unwrap()],
            0,
        );
        let result = report(&project, "audit", image, &[], 1);
        assert_eq!(seed["checks"][0]["suite"], result["checks"][0]["suite"]);
        assert_eq!(result["checks"][0]["suite"]["passed"], 2);
        let cases = result["requirements"][0]["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 5);
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(c["status"], if i == 1 { "failed" } else { "passed" });
            assert_eq!(c["inputCheck"]["status"], "passed");
        }
        assert!(!result.to_string().contains("received 3"));
        assert!(
            result["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["rule"] == "testing.missed-case")
        );
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn comparison_export_preserves_rules_without_duplicating_derivations() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let old = root.join("old");
    let new = root.join("new");
    for (path, extra) in [(&old, ""), (&new, "+ (n===2 ? 1 : 0)")] {
        fs::create_dir(path).unwrap();
        fs::write(
            path.join("math.mjs"),
            format!("export const sum=(n,a,b)=> n+a+b {extra};"),
        )
        .unwrap();
    }
    let mut spec = contract();
    spec["requirements"][0]["cases"][0] =
        json!({"module":"math.mjs","export":"sum","args":[1,2,3],"expect":6});
    spec["requirements"][0]["invariants"] = json!([{"case":1,"rule":{"swap":[2,3]}}]);
    write(&old, &spec);
    let list = root.join("accepted.md");
    fs::write(&list,"- Stable\n| Module | Export | Args | Expect |\n| --- | --- | --- | --- |\n| math.mjs | sum | [1,3,2] | 6 |\n").unwrap();
    let expanded: Value = serde_json::from_str(&run(
        &new,
        "compare",
        NODE,
        &[
            "--against",
            old.to_str().unwrap(),
            "--checklist",
            list.to_str().unwrap(),
            "--limit",
            "1",
            "--format",
            "spec",
        ],
        0,
    ))
    .unwrap();
    let r = &expanded["requirements"][0];
    assert_eq!(r["invariants"], spec["requirements"][0]["invariants"]);
    // Keep the reviewed checklist example even when a rule independently reaches it.
    assert_eq!(r["cases"].as_array().unwrap().len(), 2);
    assert_eq!(r["cases"][1]["args"], json!([1, 3, 2]));
    write(&new, &expanded);
    let replay = report(&new, "audit", NODE, &[], 1);
    assert_eq!(
        replay["requirements"][0]["cases"].as_array().unwrap().len(),
        3
    );
    assert_eq!(replay["requirements"][1]["status"], "failed");
}

#[test]
#[ignore = "uses the pinned Node image"]
fn swapped_example_becomes_a_verified_regression_test() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("seats.mjs"),
        "export function occupied(left, right) { return left > 0 ? left : right; }\n",
    )
    .unwrap();
    fs::write(root.join("seats.test.mjs"),"import {test} from 'node:test';\nimport assert from 'node:assert/strict';\nimport {occupied} from './seats.mjs';\ntest('left',()=>assert.equal(occupied(8,0),8));\n").unwrap();
    write(
        root,
        &json!({"version":1,"nodeTests":{"minTests":1},"requirements":[{
            "id":"SEATS","title":"Report occupancy when exactly one side is in use",
            "cases":[{"module":"seats.mjs","export":"occupied","args":[8,0],"expect":8}],
            "invariants":[{"case":1,"rule":{"swap":[1,2]}}]
        }]}),
    );
    let audit = report(root, "audit", NODE, &[], 0);
    let proof = report(
        root,
        "strengthen",
        NODE,
        &[
            "--limit",
            "1",
            "--snapshot",
            audit["snapshotId"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(proof["verified"], true);
    assert_eq!(proof["tests"][0]["witnesses"], json!(["SEATS case 2"]));
    assert_eq!(proof["before"]["summary"]["confirmedGaps"], 1);
    assert_eq!(proof["after"]["summary"]["detected"], 1);
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}
