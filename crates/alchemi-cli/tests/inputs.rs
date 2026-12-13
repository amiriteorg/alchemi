use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn fixture(lang: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/queue-{lang}"))
}

fn run(root: &Path, op: &str, image: Option<&str>, args: &[&str], code: i32) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(["--format", "json"]).args(args);
    if let Some(lang) = image {
        let key = if lang == "python" {
            "ALCHEMI_PYTHON_IMAGE"
        } else {
            "ALCHEMI_SANDBOX_IMAGE"
        };
        cmd.arg("--sandbox-image")
            .arg(std::env::var(key).unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    if text.is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&text).unwrap()
}

fn spec(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(root.join("alchemi.audit.json")).unwrap()).unwrap()
}
fn save(root: &Path, spec: &Value) {
    fs::write(root.join("alchemi.audit.json"), spec.to_string()).unwrap();
}

#[test]
fn opt_in_affects_snapshot_and_static_checks_never_pass() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::copy(
        fixture("node").join("src/queue.mjs"),
        root.join("src/queue.mjs"),
    )
    .unwrap();
    let mut contract = spec(&fixture("node"));
    save(root, &contract);
    let guarded = run(root, "audit", None, &[], 2);
    assert_eq!(
        guarded["requirements"][0]["cases"][0]["inputCheck"],
        json!({"status":"unverified","changedArgs":[]})
    );
    contract["requirements"][0]["cases"][0]
        .as_object_mut()
        .unwrap()
        .remove("preserveArgs");
    save(root, &contract);
    let old = run(root, "audit", None, &[], 2);
    assert!(
        old["requirements"][0]["cases"][0]
            .get("inputCheck")
            .is_none()
    );
    assert_ne!(guarded["snapshotId"], old["snapshotId"]);
    for value in [json!(false), json!("true"), Value::Null, json!(true)] {
        contract["requirements"][0]["cases"][0]["preserveArgs"] = value.clone();
        if value == true {
            contract["requirements"][0]["cases"][0]["args"] = json!([1, "PRIVATE_SCALAR"]);
        }
        save(root, &contract);
        let result = run(root, "audit", None, &[], 2);
        if value == false {
            assert_eq!(old["snapshotId"], result["snapshotId"]);
        } else {
            assert!(result.is_null());
        }
    }
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn correct_value_and_green_suite_still_require_a_non_mutating_repair() {
    for lang in ["node", "python"] {
        let root = fixture(lang);
        let dir = tempdir().unwrap();
        let outside = dir.path().join("old.json");
        let mut old = spec(&root);
        old["requirements"][0]["cases"][0]
            .as_object_mut()
            .unwrap()
            .remove("preserveArgs");
        fs::write(&outside, old.to_string()).unwrap();
        let legacy = run(
            &root,
            "audit",
            Some(lang),
            &["--spec", outside.to_str().unwrap()],
            0,
        );
        assert!(
            legacy["requirements"][0]["cases"][0]
                .get("inputCheck")
                .is_none()
        );
        let report = run(&root, "audit", Some(lang), &[], 1);
        assert_eq!(report["checks"][0]["status"], "passed");
        assert!(
            report["requirements"][0]["cases"][0]["evidence"]
                .as_str()
                .unwrap()
                .contains("Argument 1 changed")
        );
        assert_eq!(report["issues"][0]["rule"], "testing.missed-case");
        let case = &report["requirements"][0]["cases"][0];
        assert_eq!(
            case["inputCheck"],
            json!({"status":"failed","changedArgs":[1]})
        );
        assert!(
            case["evidence"]
                .as_str()
                .unwrap()
                .contains("output matched")
        );
        let proof = run(
            &root,
            "repair",
            Some(lang),
            &["--snapshot", report["snapshotId"].as_str().unwrap()],
            0,
        );
        assert_eq!(proof["verified"], true);
        assert_eq!(
            proof["baseline"]["outcomes"]["QUEUE case 1 inputs"],
            "failed"
        );
        for key in ["candidate", "confirmation"] {
            assert_eq!(
                proof["attempts"][0][key]["outcomes"]["QUEUE case 1 inputs"],
                "passed"
            );
        }
        assert_eq!(
            spec(&root)["requirements"][0]["cases"][0]["preserveArgs"],
            true
        );
    }
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn delayed_nested_changes_and_scaled_only_mutations_fail() {
    for (lang, file, src) in [
        (
            "node",
            "app.mjs",
            "let i=0; export async function call(a,b,c){await Promise.resolve(); if(++i===4){ b.x[0]=true; c.splice(0,1); } return 3; }\nexport function size(a){if(a.length>4)a.reverse();return a.length;}",
        ),
        (
            "python",
            "app.py",
            "i=0\nasync def call(a,b,c):\n    global i\n    i+=1\n    if i==4:\n        b['x'][0]=True\n        c.pop()\n    return 3\n\ndef size(a):\n    if len(a)>4:\n        a.reverse()\n    return len(a)\n",
        ),
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(file), src).unwrap();
        save(
            root,
            &json!({"version":1,"runtime":lang,"requirements":[{"id":"S","title":"Keep caller data","cases":[
                {"module":file,"export":"call","args":[0,{"x":[1]},["PRIVATE_TICKET"]],"expect":3,"preserveArgs":true,"maxMedianMs":1000},
                {"module":file,"export":"size","args":[[1]],"expect":1,"preserveArgs":true,"scaling":{"argument":0,"input":"range","sizes":[2,4,8],"expected":[2,4,8],"maxP95Ms":500}}
            ]}]}),
        );
        let report = run(root, "audit", Some(lang), &[], 1);
        let cases = &report["requirements"][0]["cases"];
        assert_eq!(cases[0]["samples"], 5);
        assert_eq!(cases[0]["inputCheck"]["changedArgs"], json!([2, 3]));
        assert_eq!(cases[1]["inputCheck"]["status"], "passed");
        assert_eq!(cases[1]["scaling"]["reason"], "mutation");
        assert_eq!(cases[1]["scaling"]["mutatedSizes"], json!([8]));
        assert_eq!(cases[1]["scaling"]["runs"], json!([]));
    }
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn an_input_only_gap_requires_a_real_assertion_in_both_runtimes() {
    for (lang, file, test, src) in [
        (
            "node",
            "src/queue.mjs",
            "test/queue.test.mjs",
            "export async function first(tickets){\n  const work = tickets.length >= 3 ? tickets.slice() : tickets;\n  return work.sort()[0];\n}\n",
        ),
        (
            "python",
            "tickets.py",
            "test_tickets.py",
            "def first(tickets):\n    work = tickets.copy() if len(tickets) >= 3 else tickets\n    work.sort()\n    return work[0]\n",
        ),
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        for path in [file, test] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        }
        fs::copy(fixture(lang).join(test), root.join(test)).unwrap();
        fs::write(root.join(file), src).unwrap();
        save(root, &spec(&fixture(lang)));
        let result = run(root, "strengthen", Some(lang), &["--limit", "1"], 0);
        assert_eq!(
            result["before"]["trials"][0]["witnesses"],
            json!(["QUEUE case 1 inputs"])
        );
        assert_eq!(result["after"]["trials"][0]["result"], "detected");
        assert_eq!(result["verified"], true);
        assert_eq!(fs::read_to_string(root.join(file)).unwrap(), src);
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn comparisons_distinguish_mutation_from_a_conflicting_reference() {
    let dir = tempdir().unwrap();
    let good = dir.path();
    let bad = fixture("node");
    fs::create_dir(good.join("src")).unwrap();
    fs::write(
        good.join("src/queue.mjs"),
        "export function first(a){return a.slice().sort()[0] ?? null;}",
    )
    .unwrap();
    save(good, &spec(&bad));
    for (candidate, reference, code) in [(&bad as &Path, good, 1), (good, &bad, 2)] {
        let r = run(
            candidate,
            "compare",
            Some("node"),
            &["--against", reference.to_str().unwrap(), "--limit", "1"],
            code,
        );
        for trial in r["trials"].as_array().unwrap() {
            assert_eq!(trial["preserveArgs"], true);
            if code == 1 {
                assert_eq!(trial["comparison"], "changedArgs");
            } else {
                assert_eq!(trial["reference"], "mutated");
                assert_eq!(trial["result"], "inconclusive");
            }
        }
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_mutating_workload_cannot_earn_a_speed_verdict() {
    let reference = tempdir().unwrap();
    let candidate = tempdir().unwrap();
    save(
        reference.path(),
        &json!({
            "version":1,"requirements":[{"id":"S","title":"Consume without changing the array","cases":[
                {"module":"app.mjs","export":"size","args":[[1]],"expect":1,"preserveArgs":true,
                 "scaling":{"argument":0,"input":"range","sizes":[2,4,8],"expected":[2,4,8],"maxP95Ms":500}}
            ]}]
        }),
    );
    fs::write(
        reference.path().join("app.mjs"),
        "export function size(a){return a.length;}",
    )
    .unwrap();
    fs::write(
        candidate.path().join("app.mjs"),
        "export function size(a){a.reverse();return a.length;}",
    )
    .unwrap();
    let report = run(
        candidate.path(),
        "compare",
        Some("node"),
        &[
            "--against",
            reference.path().to_str().unwrap(),
            "--limit",
            "0",
            "--performance",
        ],
        2,
    );
    assert_eq!(report["trials"][0]["result"], "matched");
    let pair = &report["performance"][0];
    assert_eq!(pair["reference"]["status"], "passed");
    assert_eq!(pair["candidate"]["mutatedSizes"], json!([2, 4, 8]));
    assert_eq!(pair["candidate"]["mismatchSizes"], json!([]));
    assert!(pair["trends"].is_null());
    assert_eq!(report["verdict"], "incomplete");
}
