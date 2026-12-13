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
fn document() -> Value {
    serde_json::from_slice(&fs::read(fixture("reports/shipping-schema.openapi.json")).unwrap())
        .unwrap()
}
fn run(
    root: &Path,
    op: &str,
    doc: Option<&Value>,
    flags: &[&str],
    execute: bool,
    code: i32,
) -> String {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(flags);
    let python = root.join("quote.py").exists();
    if let Some(doc) = doc {
        let file = dir.path().join("openapi.json");
        fs::write(&file, doc.to_string()).unwrap();
        cmd.arg("--openapi")
            .arg(file)
            .arg("--handler")
            .arg(if python {
                "quote.py:application"
            } else {
                "src/quote.mjs:handler"
            });
    }
    if execute {
        let image = if python {
            "ALCHEMI_PYTHON_IMAGE"
        } else {
            "ALCHEMI_SANDBOX_IMAGE"
        };
        cmd.arg("--sandbox-image")
            .arg(std::env::var(image).unwrap())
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
                && !stdout.contains("FreeQuote")
        );
    }
    stdout
}

const JSON: &[&str] = &["--format", "json"];
fn audit(root: &Path, doc: Option<&Value>, execute: bool, code: i32) -> Value {
    serde_json::from_str(&run(root, "audit", doc, JSON, execute, code)).unwrap()
}

fn step(expect: Value) -> Value {
    json!({"method":"GET","path":"/PRIVATE_ROUTE","expect":expect})
}
fn contract(steps: Value) -> Value {
    json!({"version":1,"requirements":[{"id":"ORDERS","title":"Check order responses",
        "api":[{"module":"index.mjs","export":"handler","steps":steps}]}]})
}

#[test]
fn legacy_nullability_maps_to_explicit_null_and_contracts_round_trip() {
    let root = fixture("shipping-node");
    let mut doc = document();
    doc["openapi"] = json!("3.0.4");
    let media = &mut doc["paths"]["/zones/{zone}"]["get"]["responses"]["200"]["content"]["application/json"];
    *media = json!({"schema":{"nullable":true,"type":"integer","minimum":1,"exclusiveMinimum":true},"example":null});
    let raw = run(&root, "audit", Some(&doc), &["--draft"], false, 0);
    let draft: Value = serde_json::from_str(&raw).unwrap();
    let expect = &draft["requirements"][1]["api"][0]["steps"][0]["expect"];
    assert_eq!(expect.get("json"), Some(&Value::Null));
    assert_eq!(expect["schema"]["type"], json!(["integer", "null"]));
    assert_eq!(expect["schema"]["exclusiveMinimum"], 1);
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("alchemi.audit.json"), raw).unwrap();
    let result = audit(tmp.path(), None, false, 2);
    for (i, exact) in [false, true].iter().enumerate() {
        let s = &result["requirements"][i]["api"][0]["steps"][0];
        assert_eq!(
            s["schemaCheck"],
            json!({"exact":exact,"status":"unverified"})
        );
        assert!(s["actualStatus"].is_null());
    }
}

#[test]
fn contradictory_or_unsupported_openapi_constraints_are_visible_gaps() {
    let root = fixture("shipping-python");
    let before = audit(&root, Some(&document()), false, 2);
    assert_eq!(before["openapi"]["entries"][0]["schemaChecks"], 1);
    for schema in [
        json!({"type":"object","properties":{"minimum":{"type":"integer","minimum":5}}}),
        json!({"type":"object","required":["PRIVATE_NAME"]}),
        json!({"type":"object","oneOf":[{}]}),
        json!({"type":"string","format":"PRIVATE_FORMAT"}),
        json!({"$ref":"https://example.invalid/PRIVATE_URL"}),
        json!({"$ref":"#/components/schemas/Loop"}),
        json!({"type":"array","minItems":3,"maxItems":2}),
        json!({"type":"object","nullable":true}),
    ] {
        let mut doc = document();
        doc["components"]["schemas"]["Loop"] =
            json!({"type":"array","items":{"$ref":"#/components/schemas/Loop"}});
        doc["paths"]["/zones/{zone}"]["get"]["responses"]["200"]["content"]["application/json"]["schema"] =
            schema;
        let result = audit(&root, Some(&doc), false, 2);
        assert_ne!(before["snapshotId"], result["snapshotId"]);
        let entry = &result["openapi"]["entries"][1];
        assert!(entry["gap"].is_string());
        assert_eq!(entry["examples"], 0);
        assert_eq!(result["requirements"][2]["status"], "unverified");
        assert!(result["requirements"][2].get("api").is_none());
    }
}

#[test]
fn manual_schemas_refuse_ambiguous_or_invalid_contracts() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("alchemi.audit.json");
    for expect in [
        json!({"status":200,"schema":null}),
        json!({"status":204,"schema":{"type":"null"}}),
        json!({"status":200,"empty":true,"schema":{"type":"null"}}),
        json!({"status":200,"json":null,"schema":{"type":"string"}}),
        json!({"status":200,"schema":{"type":"object","required":["a","a"]}}),
        json!({"status":200,"schema":{"type":"array","items":{"type":"number","minimum":"PRIVATE_BOUND"}}}),
        json!({"status":200,"schema":{"type":"string","enum":[true,true]}}),
        json!({"status":200,"schema":{"type":"integer","maximum":9007199254740992_u64}}),
        json!({"status":200,"schema":{"type":"object","properties":{"PRIVATE_KEY":{"type":"string","pattern":"x"}}}}),
        json!({"status":200,"schema":{"$ref":"#/components/schemas/X"}}),
    ] {
        fs::write(&file, contract(json!([step(expect)])).to_string()).unwrap();
        assert!(run(tmp.path(), "audit", None, JSON, false, 2).is_empty());
    }
    let text = contract(json!([step(
        json!({"status":200,"schema":{"type":"integer","minimum":1}})
    )]))
    .to_string();
    fs::write(
        &file,
        text.replace("\"minimum\":1", "\"minimum\":3,\"minimum\":1"),
    )
    .unwrap();
    assert!(run(tmp.path(), "audit", None, JSON, false, 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Node and Python images"]
fn an_incorrect_success_response_blocks_an_audit_and_a_repair_must_satisfy_both_checks() {
    let node = fixture("shipping-node");
    let doc = document();
    let result = audit(&node, Some(&doc), true, 1);
    assert_eq!(result["checks"][0]["suite"]["passed"], 2);
    let post = &result["requirements"][1]["api"][0]["steps"][0];
    assert_eq!(post["actualStatus"], 200);
    assert_eq!(post["mismatches"], json!(["schema"]));
    assert_eq!(
        post["schemaCheck"],
        json!({"status":"failed","exact":false,
        "violation":{"rule":"maximum","at":[{"property":1}]}})
    );
    assert_eq!(
        result["requirements"][2]["api"][0]["steps"][0]["schemaCheck"],
        json!({"status":"passed","exact":true})
    );
    let pin = [
        "--format",
        "json",
        "--snapshot",
        result["snapshotId"].as_str().unwrap(),
    ];
    let proof: Value =
        serde_json::from_str(&run(&node, "repair", Some(&doc), &pin, true, 0)).unwrap();
    assert_eq!(proof["verified"], true);
    assert_eq!(
        proof["attempts"][0]["resolved"],
        json!(["OAS-1-POST api 1 step 1"])
    );
    assert_eq!(proof["attempts"][0]["confirmation"]["verdict"], "passed");
    let mut revised = doc.clone();
    revised["components"]["schemas"]["FreeQuote"]["properties"]["shipping"]["maximum"] = json!(5);
    assert!(run(&node, "repair", Some(&revised), &pin, true, 2).is_empty());
    let python = fixture("shipping-python");
    assert_eq!(audit(&python, Some(&doc), true, 0)["summary"]["passed"], 3);
    let media = &mut revised["paths"]["/zones/{zone}"]["get"]["responses"]["200"]["content"]["application/json"];
    media["example"]["minimum"] = json!(5);
    let diff = audit(&python, Some(&revised), true, 1);
    let get = &diff["requirements"][2]["api"][0]["steps"][0];
    assert_eq!(get["mismatches"], json!(["json"]));
    assert_eq!(get["schemaCheck"]["status"], "passed");
    revised["paths"]["/zones/{zone}"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["properties"]["minimum"]["maximum"] = json!(4);
    let gap = audit(&python, Some(&revised), true, 2);
    assert_eq!(gap["verdict"], "incomplete");
    assert_eq!(gap["summary"]["unverified"], 1);
}

#[test]
#[ignore = "uses the pinned Node image"]
fn nested_dynamic_responses_are_checked_without_exporting_names_or_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("index.mjs"),
        r#"
        import {randomUUID} from "node:crypto";
        let i=0;
        export function handler(req,res) {
            const rows=[
              JSON.stringify({PRIVATE_LIST:[{PRIVATE_ID:randomUUID()}]}),
              JSON.stringify({PRIVATE_LIST:[{PRIVATE_ID:randomUUID()},{PRIVATE_ID:"short"}]}),
              JSON.stringify({PRIVATE_LIST:[{PRIVATE_FIELD:"PRIVATE_BODY"}]}),
              JSON.stringify({PRIVATE_EXTRA:true,PRIVATE_LIST:[]}),
              '{"PRIVATE_LIST":false,"PRIVATE_LIST":[]}',
              'null',
              'false',
            ];
            res.writeHead(200,{"content-type":"application/json"});
            res.end(rows[i++]);
        }"#,
    )
    .unwrap();
    let schema = json!({"type":"object","additionalProperties":false,"required":["PRIVATE_LIST"],"properties":{
        "PRIVATE_LIST":{"type":"array","items":{"type":"object","required":["PRIVATE_ID"],"properties":{
            "PRIVATE_ID":{"type":"string","minLength":36,"maxLength":36}
        }}}
    }});
    let mut steps = vec![step(json!({"status":200,"schema":schema})); 5];
    steps.push(step(
        json!({"status":200,"json":null,"schema":{"type":["string","null"]}}),
    ));
    steps.push(step(
        json!({"status":200,"json":null,"schema":{"type":["string","null"]}}),
    ));
    fs::write(
        root.join("alchemi.audit.json"),
        contract(json!(steps)).to_string(),
    )
    .unwrap();
    let result = audit(root, None, true, 1);
    let rows = &result["requirements"][0]["api"][0]["steps"];
    assert_eq!(rows[0]["status"], "passed");
    assert_eq!(
        rows[1]["schemaCheck"]["violation"],
        json!({"rule":"minLength","at":[{"property":1},{"item":2},{"property":1}]})
    );
    assert_eq!(
        rows[2]["schemaCheck"]["violation"]["at"][2],
        json!({"required":1})
    );
    assert_eq!(
        rows[3]["schemaCheck"]["violation"]["rule"],
        "additionalProperties"
    );
    assert_eq!(rows[4]["schemaCheck"]["violation"]["rule"], "invalidJson");
    assert_eq!(rows[5]["status"], "passed");
    assert_eq!(rows[6]["mismatches"], json!(["schema", "json"]));
    let text = run(root, "audit", None, &[], true, 1);
    assert!(text.contains("minLength / property 1 / item 2 / property 1"));
}

#[test]
#[ignore = "uses the pinned Node image"]
fn only_an_explicit_example_can_freeze_a_schema_response() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in ["alchemi.audit.json", "src/quote.mjs", "test/quote.test.mjs"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        let data = fs::read_to_string(fixture("shipping-node").join(file)).unwrap();
        fs::write(root.join(file), data.replace("items > 4", "items >= 4")).unwrap();
    }

    let strengthen = |input: &Value, code| -> Value {
        serde_json::from_str(&run(
            root,
            "strengthen",
            Some(input),
            &["--format", "json", "--limit", "1"],
            true,
            code,
        ))
        .unwrap()
    };
    let mut doc = document();
    let report = strengthen(&doc, 1);
    assert_eq!(report["before"]["summary"]["confirmedGaps"], 1);
    assert_eq!(report["verified"], false);
    assert_eq!(report["tests"], json!([]));
    assert!(report["diffId"].is_null());
    doc["paths"]["/quote"]["post"]["responses"]["200"]["content"]["application/json"]["example"] =
        json!({"shipping":0});
    let proof = strengthen(&doc, 0);
    assert_eq!(proof["verified"], true);
    assert_eq!(
        proof["tests"][0]["witnesses"],
        json!(["OAS-1-POST api 1 step 1"])
    );
    for i in 0..2 {
        assert_eq!(proof["tests"][0]["controls"][i]["status"], "failed");
        assert_eq!(proof["replays"][0]["controls"][i]["status"], "passed");
    }
}
