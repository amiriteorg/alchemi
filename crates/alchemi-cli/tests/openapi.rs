use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn fixture(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(file)
}
fn source() -> String {
    fs::read_to_string(fixture("reports/shipping.openapi.json")).unwrap()
}
fn doc() -> Value {
    serde_json::from_str(&source()).unwrap()
}

fn run(root: &Path, op: &str, text: &str, flags: &[&str], execute: bool, code: i32) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("openapi.json");
    fs::write(&file, text).unwrap();
    let python = root.join("quote.py").exists();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op)
        .arg(root)
        .arg("--openapi")
        .arg(file)
        .arg("--handler")
        .arg(if python {
            "quote.py:application"
        } else {
            "src/quote.mjs:handler"
        })
        .args(flags);
    if execute {
        let key = if python {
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
    let stdout = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(code), "{err} {stdout}");
    assert!(!err.contains("PRIVATE_"));
    if !flags.contains(&"--draft") {
        assert!(
            !stdout.contains("PRIVATE_")
                && !stdout.contains("/zones/")
                && !stdout.contains("\"items\"")
        );
    }
    stdout
}

fn preview(data: &str) -> Value {
    let output = run(
        &fixture("shipping-node"),
        "audit",
        data,
        &["--format", "json"],
        false,
        2,
    );
    serde_json::from_str(&output).unwrap()
}

#[test]
fn additive_source_lines_static_gaps_and_document_identity() {
    let result = preview(&source());
    assert_eq!(result["summary"]["unverified"], 3);
    assert_eq!(result["requirements"][0]["id"], "SMALL");
    assert_eq!(
        result["openapi"]["entries"][0],
        json!({"line":7,"method":"POST","examples":2,"pathIndex":1,"requirementId":"OAS-1-POST"})
    );
    assert_eq!(result["openapi"]["entries"][1]["line"], 36);
    assert_eq!(
        result["requirements"][1]["api"][1]["steps"][0]["expectedStatus"],
        422
    );
    let changed = preview(&source().replace("PRIVATE_SERVER", "PRIVATE_OTHER"));
    assert_ne!(changed["snapshotId"], result["snapshotId"]);
    assert_eq!(changed["requirements"], result["requirements"]);
    let mut gaps = doc();
    gaps["paths"]["/PRIVATE_uncovered"] =
        json!({"get":{"responses":{"200":{"description":"PRIVATE_RESPONSE"}}}});
    let gaps = preview(&gaps.to_string());
    assert_eq!(gaps["requirements"].as_array().unwrap().len(), 4);
    assert_eq!(gaps["openapi"]["entries"][0]["examples"], 0);
    assert!(gaps["openapi"]["entries"][0]["gap"].is_string());
    assert_eq!(gaps["openapi"]["entries"][1]["examples"], 2);
    assert_eq!(gaps["requirements"][1]["status"], "unverified");
    let text = run(&fixture("shipping-node"), "audit", &source(), &[], false, 2);
    assert!(text.contains("2 of 2 operations with examples") && text.contains("OpenAPI line 7"));
}

#[test]
fn private_draft_pairs_by_name_encodes_parameters_preserves_null_and_never_uses_servers() {
    let mut data = doc();
    data["openapi"] = json!("3.0.4");
    data["paths"]["/zones/{zone}"]["parameters"][0]["example"] = json!("a/b ?Å");
    data["paths"]["/zones/{zone}"]["get"]["parameters"][0]["example"] = json!("x + y&limit=1");
    data["paths"]["/quote"]["post"]["requestBody"]["content"]["application/json"]["examples"]["empty"]
        ["value"] = Value::Null;
    data["components"]["examples"]["Free"]["value"] = Value::Null;
    let draft: Value = serde_json::from_str(&run(
        &fixture("shipping-python"),
        "audit",
        &data.to_string(),
        &["--draft"],
        false,
        0,
    ))
    .unwrap();
    assert_eq!(draft["runtime"], "python");
    let api = &draft["requirements"][0]["api"];
    assert_eq!(api[0]["steps"][0]["json"], json!({"items":4}));
    assert_eq!(
        api[0]["steps"][0]["expect"],
        json!({"status":200,"json":null})
    );
    assert_eq!(api[1]["steps"][0].get("json"), Some(&Value::Null));
    assert_eq!(
        api[1]["steps"][0]["expect"],
        json!({"status":422,"json":{"error":"empty"}})
    );
    assert_eq!(
        draft["requirements"][1]["api"][0]["steps"][0]["path"],
        "/zones/a%2Fb%20%3F%C3%85?unit=x%20%2B%20y%26limit%3D1"
    );
    assert!(!draft.to_string().contains("PRIVATE_"));
}

#[test]
fn missing_ambiguous_and_external_examples_never_select_a_passing_subset() {
    let mut foreign = doc();
    foreign["components"]["examples"]["Free"] =
        json!({"externalValue":"https://example.invalid/PRIVATE_URL"});
    let mut mismatch = doc();
    mismatch["paths"]["/quote"]["post"]["responses"]["422"]["content"]["application/json"]["examples"] =
        json!({"other":{"value":null}});
    let mut duplicate = doc();
    duplicate["paths"]["/quote"]["post"]["requestBody"]["content"]["application/json"]["examples"]
        ["empty"]["value"] = json!({"items":4});
    let mut secured = doc();
    secured["security"] = json!([{"token":[]}]);
    let mut remote = doc();
    remote["paths"]["/quote"]["post"]["requestBody"] = json!({"$ref":"file:///PRIVATE_FILE"});
    for input in [foreign, mismatch, duplicate, secured, remote] {
        let r = preview(&input.to_string());
        assert_eq!(r["openapi"]["entries"][0]["examples"], 0);
        assert!(r["requirements"][1].get("api").is_none());
    }
    let x = json!({"openapi":"3.1.1","paths":{"/remove":{"delete":{"responses":{"204":{"description":"Done"}}},"head":{"responses":{"200":{}}}}}});
    let r = preview(&x.to_string());
    assert_eq!(
        r["requirements"][1]["api"][0]["steps"][0]["expectsJson"],
        false
    );
    assert_eq!(r["openapi"]["entries"][1]["examples"], 0);
}

#[test]
fn invalid_structure_duplicates_and_overflow_abort_without_partial_output() {
    let paths: serde_json::Map<_, _> = (0..33)
        .map(|i| {
            (
                format!("/{i}"),
                json!({"get":{"responses":{"200":{"content":{"application/json":{"example":i}}}}}}),
            )
        })
        .collect();
    for data in [
        source().replace("3.1.0", "2.0.0"),
        source().replace("\"items\": 4", "\"items\": 4, \"items\": 5"),
        source().replace("\"post\": {", r#""p\u006fst":{}, "post":{"#),
        json!({"openapi":"3.1.0","paths":{"/PRIVATE_ROUTE":{"$ref":"https://example.invalid"}}})
            .to_string(),
        json!({"openapi":"3.1.0","paths":{}}).to_string(),
        json!({"openapi":"3.1.0","paths":paths}).to_string(),
    ] {
        assert!(
            run(
                &fixture("shipping-node"),
                "audit",
                &data,
                &["--format", "json"],
                false,
                2
            )
            .is_empty()
        );
    }
}

#[test]
#[ignore = "uses pinned Node and Python images"]
fn independent_examples_find_a_gap_reproduce_the_fix_and_reject_stale_proof() {
    let root = fixture("shipping-node");
    let json = ["--format", "json"];
    let result: Value =
        serde_json::from_str(&run(&root, "audit", &source(), &json, true, 1)).unwrap();
    assert_eq!(result["checks"][0]["suite"]["passed"], 2);
    assert_eq!(result["issues"][0]["rule"], "testing.missed-api");
    assert_eq!(
        result["requirements"][1]["api"][0]["steps"][0]["mismatches"],
        json!(["json"])
    );
    let file = root.join("src/quote.mjs");
    let original = fs::read(&file).unwrap();
    let pinned = [
        "--format",
        "json",
        "--snapshot",
        result["snapshotId"].as_str().unwrap(),
    ];
    let proof: Value =
        serde_json::from_str(&run(&root, "repair", &source(), &pinned, true, 0)).unwrap();
    assert_eq!(proof["verified"], true);
    assert_eq!(
        proof["attempts"][0]["resolved"],
        json!(["OAS-1-POST api 1 step 1"])
    );
    assert_eq!(proof["attempts"][0]["confirmation"]["verdict"], "passed");
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(
        run(
            &root,
            "repair",
            &format!("{}\n", source()),
            &pinned,
            true,
            2
        )
        .is_empty()
    );
    let mut data = doc();
    data["paths"]["/PRIVATE_GAP"] = json!({"post":{"responses":{"default":{}}}});
    assert!(
        run(
            &root,
            "repair",
            &data.to_string(),
            &["--format", "patch"],
            true,
            2
        )
        .is_empty()
    );
    let python = fixture("shipping-python");
    let success: Value =
        serde_json::from_str(&run(&python, "audit", &source(), &json, true, 0)).unwrap();
    assert_eq!(success["summary"]["passed"], 3);
    let gap: Value =
        serde_json::from_str(&run(&python, "audit", &data.to_string(), &json, true, 2)).unwrap();
    assert_eq!(gap["verdict"], "incomplete");
    assert_eq!(gap["summary"]["passed"], 3);
    assert_eq!(gap["summary"]["unverified"], 1);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_documented_boundary_can_drive_a_verified_regression_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in ["alchemi.audit.json", "src/quote.mjs", "test/quote.test.mjs"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        let data = fs::read_to_string(fixture("shipping-node").join(file)).unwrap();
        fs::write(root.join(file), data.replace("items > 4", "items >= 4")).unwrap();
    }
    let proof: Value = serde_json::from_str(&run(
        root,
        "strengthen",
        &source(),
        &["--format", "json", "--limit", "1"],
        true,
        0,
    ))
    .unwrap();
    assert_eq!(proof["verified"], true);
    assert_eq!(
        proof["tests"][0]["witnesses"],
        json!(["OAS-1-POST api 1 step 1"])
    );
    assert_eq!(proof["tests"][0]["controls"][1]["status"], "failed");
    assert_eq!(proof["replays"][0]["controls"][1]["status"], "passed");
}
