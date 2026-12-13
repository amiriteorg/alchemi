use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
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
fn explicit_null_survives_and_ambiguous_or_impossible_contracts_are_rejected() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let base = json!({"module":"lib.js","export":"reserve","args":[0]});
    let contract = |cases: Value| json!({"version":1,"requirements":[{"id":"R","title":"Reserve","cases":cases}]});
    let mut regular = base.clone();
    regular["expect"] = Value::Null;
    let mut raised = base.clone();
    raised["expectError"] = json!("RangeError");
    save(root, &contract(json!([regular])));
    let normal = run(root, "audit", None, &[], 2);
    assert!(
        normal["requirements"][0]["cases"][0]
            .get("errorCheck")
            .is_none()
    );
    let mut expandable = spec(&fixture("distinct-node"));
    let mut error = raised.clone();
    error["args"] = json!([-1]);
    expandable["requirements"][0]["cases"]
        .as_array_mut()
        .unwrap()
        .extend([regular.clone(), error.clone()]);
    save(root, &expandable);
    let export = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(root)
        .arg("--expand-cases")
        .output()
        .unwrap();
    assert!(export.status.success());
    let expanded: Value = serde_json::from_slice(&export.stdout).unwrap();
    assert_eq!(expanded["requirements"][0]["cases"][1], regular);
    assert_eq!(expanded["requirements"][0]["cases"][2], error);

    save(root, &contract(json!([raised])));
    let checked = run(root, "audit", None, &[], 2);
    assert_ne!(normal["snapshotId"], checked["snapshotId"]);
    let case = &checked["requirements"][0]["cases"][0];
    assert_eq!(case["status"], "unverified");
    assert_eq!(
        case["errorCheck"],
        json!({"expected":"RangeError","observed":null})
    );
    for fields in [
        json!({}),
        json!({"expectError":null}),
        json!({"expectError":{"RangeError":null}}),
        json!({"expectError":"other"}),
        json!({"expectError":"ValueError"}),
        json!({"expectError":"PRIVATE_CUSTOM"}),
        json!({"expectError":"TypeError","expect":null}),
        json!({"expectError":"RangeError","maxMedianMs":2}),
    ] {
        let mut case = base.clone();
        case.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        save(root, &contract(json!([case])));
        assert!(run(root, "audit", None, &[], 2).is_null());
    }
    for conflict in [
        regular,
        json!({"module":"lib.js","export":"reserve","args":[0],"expectError":"TypeError"}),
    ] {
        save(root, &contract(json!([raised, conflict])));
        assert!(run(root, "audit", None, &[], 2).is_null());
    }
}

#[test]
fn documented_rejections_are_data_and_remain_attached_to_the_promise() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for (lang, head, tail, class) in [
        (
            "js",
            "import { reserve } from './booking.mjs';",
            "// => throws",
            "RangeError",
        ),
        (
            "python",
            "from booking import reserve",
            "# => raises",
            "ValueError",
        ),
    ] {
        for name in [
            class,
            "PRIVATE_CUSTOM",
            "TypeError('PRIVATE_CALL')",
            "other",
        ] {
            fs::write(root.join("README.md"),format!("## Requirements\n- Reject empty orders\n  ~~~{lang}\n  {head}\n  reserve(0) {tail} {name}\n  ~~~")).unwrap();
            let audit = run(root, "audit", None, &["--promises"], 2);
            let req = &audit["requirements"][0];
            assert_eq!(req["id"], "PROMISE-L2");
            assert_eq!(req["status"], "unverified");
            if name == class {
                assert_eq!(req["cases"][0]["errorCheck"]["expected"], class);
                assert_eq!(audit["examples"]["entries"][0]["exampleLines"], json!([5]));
            } else {
                assert_eq!(audit["examples"]["entries"][0]["unsupportedLine"], 5);
                assert_eq!(req["cases"], json!([]));
            }
        }
    }
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn only_the_actual_call_can_establish_an_exact_error_class() {
    for lang in ["node", "python"] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let node = lang == "node";
        let module = if node { "lib.mjs" } else { "lib.py" };
        let broken = if node { "broken.mjs" } else { "broken.py" };
        let error = if node { "RangeError" } else { "ValueError" };
        fs::write(
            root.join(broken),
            if node {
                "throw new TypeError('PRIVATE_IMPORT');"
            } else {
                "raise TypeError('PRIVATE_IMPORT')"
            },
        )
        .unwrap();
        fs::write(root.join(module),if node {r#"
export async function exact(x) { throw new RangeError("PRIVATE_MESSAGE"); }
export const wrong = x => { throw new TypeError("PRIVATE_MESSAGE"); };
export const custom = x => { class PRIVATE_CUSTOM extends RangeError {} throw new PRIVATE_CUSTOM(); };
export const named = x => { throw {name:"RangeError", message:"PRIVATE_MESSAGE"}; };
export const accepted = x => "RangeError";
export const changed = x => { x.pop(); throw new RangeError(); };
export const empty = x => null;
export class Invalid {}
"#} else {r#"
class Awaitable:
    def __await__(self):
        if False:
            yield
        return 12
def deferred(x):
    return Awaitable()
async def exact(x):
    raise ValueError("PRIVATE_MESSAGE")
def wrong(x):
    raise TypeError("PRIVATE_MESSAGE")
def custom(x):
    class PRIVATE_CUSTOM(ValueError):
        pass
    raise PRIVATE_CUSTOM()
def named(x):
    raise RuntimeError("ValueError")
def accepted(x):
    return "ValueError"
def changed(x):
    x.pop()
    raise ValueError()
def empty(x):
    return None
def Invalid(x, missing):
    raise TypeError("PRIVATE_MESSAGE")
"#}).unwrap();
        let mut cases:Vec<_>=["exact","wrong","custom","named","accepted","changed","absent","Invalid","broken"].iter().map(|name|
            json!({"module":module,"export":name,"args":[["PRIVATE_ARG"]],"expectError":error})).collect();
        cases[5]["preserveArgs"] = json!(true);
        cases[7]["expectError"] = json!("TypeError");
        cases[8]["expectError"] = json!("TypeError");
        cases[8]["module"] = json!(broken);
        cases.push(json!({"module":module,"export":"empty","args":[0],"expect":null}));
        cases.push(json!({"module":module,"export":"exact","args":[0],"expect":null}));
        if !node {
            cases.push(
                json!({"module":module,"export":"deferred","args":[0],"expectError":"ValueError"}),
            );
            cases.push(json!({"module":module,"export":"deferred","args":[1],"expect":12}));
        }
        save(
            root,
            &json!({"version":1,"runtime":lang,"requirements":[{"id":"R","title":"Errors","cases":cases}]}),
        );
        let out = run(root, "audit", Some(lang), &[], 1);
        let rows = out["requirements"][0]["cases"].as_array().unwrap();
        assert_eq!(rows[0]["status"], "passed");
        assert_eq!(rows[9]["status"], "passed");
        assert_eq!(rows[10]["status"], "failed");
        if !node {
            assert_eq!(rows[11]["errorCheck"]["observed"], "returned");
            assert_eq!(rows[11]["status"], "failed");
            assert_eq!(rows[12]["status"], "passed");
        }
        for (i, seen) in [error, "TypeError", "other", "other", "returned", error]
            .iter()
            .enumerate()
        {
            assert_eq!(rows[i]["errorCheck"]["observed"], *seen, "{lang} {i}");
        }
        assert_eq!(rows[5]["inputCheck"]["changedArgs"], json!([1]));
        for row in &rows[1..9] {
            assert_eq!(row["status"], "failed", "{row}");
        }
        for row in &rows[6..9] {
            assert_eq!(row["samples"], 0);
            assert!(row["errorCheck"]["observed"].is_null());
        }
    }
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn missed_rejections_require_a_reproduced_fix_and_a_real_regression_test() {
    for lang in ["node", "python"] {
        let bad = fixture(&format!("seats-{lang}"));
        let node = lang == "node";
        let file = if node {
            "src/booking.mjs"
        } else {
            "booking.py"
        };
        let test = if node {
            "test/booking.test.mjs"
        } else {
            "test_booking.py"
        };
        let source = fs::read_to_string(bad.join(file)).unwrap();
        let audit = run(&bad, "audit", Some(lang), &[], 1);
        assert_eq!(audit["checks"][0]["suite"]["passed"], 2);
        assert_eq!(
            audit["requirements"][1]["cases"][1]["errorCheck"]["observed"],
            "returned"
        );
        assert!(
            audit["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["rule"] == "testing.missed-case")
        );
        let repair = run(&bad, "repair", Some(lang), &[], 0);
        assert_eq!(repair["verified"], true);
        let attempt = &repair["attempts"][0];
        assert_eq!(attempt["resolved"], json!(["MINIMUM case 2"]));
        for key in ["candidate", "confirmation"] {
            assert_eq!(attempt[key]["outcomes"]["MINIMUM case 2"], "passed");
        }
        assert_eq!(fs::read_to_string(bad.join(file)).unwrap(), source);

        let dir = tempdir().unwrap();
        let good = dir.path();
        for path in [file, test, "alchemi.audit.json"] {
            fs::create_dir_all(good.join(path).parent().unwrap()).unwrap();
            fs::copy(bad.join(path), good.join(path)).unwrap();
        }
        fs::write(good.join(file), source.replace("seats < 0", "seats <= 0")).unwrap();
        let compare = |project: &Path, reference: &Path, exit| {
            run(
                project,
                "compare",
                Some(lang),
                &["--against", reference.to_str().unwrap(), "--limit", "0"],
                exit,
            )
        };
        let result = compare(&bad, good, 1);
        assert_eq!(result["trials"][1]["comparison"], "same");
        assert_eq!(result["trials"][2]["comparison"], "accepted");
        assert_eq!(compare(good, &bad, 2)["trials"][2]["reference"], "conflict");
        let wrong = tempdir().unwrap();
        fs::create_dir_all(wrong.path().join(file).parent().unwrap()).unwrap();
        let correct = fs::read_to_string(good.join(file)).unwrap();
        fs::write(
            wrong.path().join(file),
            correct.replace(if node { "RangeError" } else { "ValueError" }, "TypeError"),
        )
        .unwrap();
        let changed = compare(wrong.path(), good, 1);
        assert_eq!(changed["trials"][2]["comparison"], "errorClass");
        let strengthened = run(good, "strengthen", Some(lang), &[], 0);
        assert_eq!(strengthened["verified"], true);
        assert_eq!(strengthened["before"]["summary"]["confirmedGaps"], 1);
        assert_eq!(strengthened["after"]["summary"]["survived"], 0);
        let generated = &strengthened["tests"][0];
        assert_eq!(generated["witnesses"], json!(["MINIMUM case 2"]));
        let controls = generated["controls"].as_array().unwrap();
        assert_eq!(controls.len(), 2);
        assert!(controls.iter().all(|c| c["suite"]["failed"] == 1));
        assert!(!good.join(generated["file"].as_str().unwrap()).exists());
    }
}
