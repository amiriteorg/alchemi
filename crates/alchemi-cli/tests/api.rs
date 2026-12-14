use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audit-api")
}
fn cli(root: &Path, op: &str, flags: &[&str], runtime: Option<&str>, exit: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(flags);
    if let Some(key) = runtime {
        cmd.args([
            "--sandbox-image",
            &std::env::var(key).unwrap(),
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        ]);
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(exit), "{err} {text}");
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    text
}
const NODE: Option<&str> = Some("ALCHEMI_SANDBOX_IMAGE");
const PYTHON: Option<&str> = Some("ALCHEMI_PYTHON_IMAGE");
const JSON: &[&str] = &["--format", "json"];
fn audit(root: &Path, runtime: Option<&str>, code: i32) -> Value {
    serde_json::from_str(&cli(root, "audit", JSON, runtime, code)).unwrap()
}
fn spec(root: &Path, api: Value, runtime: &str) {
    let data = json!({"version":1,"runtime":runtime,"requirements":[{"id":"API","title":"Verify requests","api":api}]});
    fs::write(root.join("alchemi.audit.json"), data.to_string()).unwrap();
}
fn scenario(path: &str) -> Value {
    json!({"module":"app.mjs","export":"handler","steps":[{"method":"GET","path":path,"expect":{"status":200,"json":null}}]})
}

#[test]
fn static_scenarios_are_unverified_even_with_a_checked_title() {
    let report = audit(&fixture(), None, 2);
    let s = &report["requirements"][0]["api"][0];
    assert_eq!(s["status"], "unverified");
    assert_eq!(s["steps"][0]["method"], "GET");
    assert!(s["steps"][0]["actualStatus"].is_null());
    assert_eq!(report["summary"]["unverified"], 1);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    spec(root, json!([scenario("/PRIVATE_PATH")]), "node");
    let a = audit(root, None, 2);
    assert_eq!(a["requirements"][0]["status"], "unverified");
    spec(root, json!([scenario("/PRIVATE_OTHER")]), "node");
    assert_ne!(a["snapshotId"], audit(root, None, 2)["snapshotId"]);
    let text = cli(root, "audit", &[], None, 2);
    assert!(text.contains("API 1") && !text.contains("Add a function example"));
}

#[test]
fn contract_rejects_nonlocal_paths_arbitrary_requests_and_partial_assertions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let invalid = |value| {
        spec(root, value, "node");
        assert!(cli(root, "audit", JSON, None, 2).is_empty());
    };
    for path in [
        "https://example.invalid",
        "//example.invalid",
        "/bad\r\nheader",
        "bad",
        "/a#b",
        "/a\\b",
    ] {
        invalid(json!([scenario(path)]));
    }
    for (field, val) in [
        ("method", json!("UNKNOWN")),
        ("json", json!(null)),
        ("headers", json!({})),
        ("expect", json!({"status":200})),
        ("expect", json!({"status":200,"empty":false})),
        ("expect", json!({"status":204,"json":null})),
        ("expect", json!({"status":199,"json":false})),
        ("expect", json!({"status":200,"json":null,"empty":true})),
        ("expect", json!({"status":200,"json":null,"other":true})),
    ] {
        let mut s = scenario("/");
        s["steps"][0][field] = val;
        invalid(json!([s]));
    }
    for (field, val) in [
        ("module", json!("../private.js")),
        ("module", json!("app.py")),
        ("steps", json!([])),
        ("steps", json!(vec![scenario("/")["steps"][0].clone(); 9])),
        ("command", json!("PRIVATE_COMMAND")),
    ] {
        let mut s = scenario("/");
        s[field] = val;
        invalid(json!([s]));
    }
    invalid(json!(vec![scenario("/"); 33]));
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn valid_http_codes_can_hide_a_lost_update_and_a_verified_repair_restores_it() {
    let root = fixture();
    let src = root.join("src/cart.mjs");
    let original = fs::read_to_string(&src).unwrap();
    let a = audit(&root, NODE, 1);
    assert_eq!(a["checks"][0]["status"], "passed");
    assert_eq!(a["requirements"][0]["cases"][0]["status"], "passed");
    let steps = &a["requirements"][0]["api"][0]["steps"];
    assert_eq!(steps[1]["actualStatus"], 204);
    assert_eq!(steps[2]["actualStatus"], 200);
    assert_eq!(steps[2]["mismatches"], json!(["json"]));
    assert_eq!(steps[4]["actualStatus"], 422);
    assert_eq!(steps[5]["status"], "failed");
    assert_eq!(a["issues"][0]["rule"], "testing.missed-api");
    let proof: Value = serde_json::from_str(&cli(&root, "repair", JSON, NODE, 0)).unwrap();
    assert_eq!(proof["verified"], true);
    let attempt = &proof["attempts"][0];
    assert_eq!(attempt["files"], json!(["src/cart.mjs"]));
    assert_eq!(
        attempt["resolved"],
        json!(["CART api 1 step 3", "CART api 1 step 6"])
    );
    for field in ["candidate", "confirmation"] {
        assert_eq!(attempt[field]["outcomes"]["CART api 1 step 6"], "passed");
    }
    assert_eq!(fs::read_to_string(src).unwrap(), original);
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn transport_errors_are_unverified_and_redirects_are_never_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("app.mjs"),
        r#"
export function handler(req,res) {
  console.log("PRIVATE_LOG");
  if (req.url === "/PRIVATE_REDIRECT") return res.writeHead(302,{Location:"/next"}).end();
  if (req.url === "/too-big") return res.end("a".repeat(16385));
  if (req.url === "/hang") return;
  if (req.url === "/closed") return req.socket.destroy();
  res.writeHead(200,{"content-type":"text/plain"}).end("null");
}
"#,
    )
    .unwrap();
    let mut redirect = scenario("/PRIVATE_REDIRECT");
    redirect["steps"][0]["expect"] = json!({"status":302,"empty":true});
    spec(root, json!([redirect, scenario("/next")]), "node");
    let report = audit(root, NODE, 1);
    let api = &report["requirements"][0]["api"];
    assert_eq!(api[0]["status"], "passed");
    assert_eq!(api[1]["steps"][0]["mismatches"], json!(["contentType"]));
    spec(
        root,
        json!([scenario("/too-big"), scenario("/hang"), scenario("/closed")]),
        "node",
    );
    let incomplete = audit(root, NODE, 2);
    for (i, detail) in ["16 KiB", "timed out", "connection"].iter().enumerate() {
        assert!(
            incomplete["requirements"][0]["api"][i]["evidence"]
                .as_str()
                .unwrap()
                .contains(detail)
        );
    }
    for s in incomplete["requirements"][0]["api"].as_array().unwrap() {
        assert_eq!(s["status"], "unverified");
        assert!(s["steps"][0]["actualStatus"].is_null());
    }
}

#[test]
#[ignore = "uses the pinned Python runtime"]
fn wsgi_sequences_preserve_state_within_each_scenario_and_start_clean_between_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("app.py"),
        r#"
import json

value = None

def app(env,respond):
    global value
    print('PRIVATE_LOG')
    if env['REQUEST_METHOD'] == 'POST':
        value = json.loads(env['wsgi.input'].read(int(env['CONTENT_LENGTH'])))
        respond('201 Created',[('Content-Type','application/vnd.example+json; charset=UTF-8')])
    elif env['REQUEST_METHOD'] == 'DELETE':
        value = None
        respond('204 No Content',[])
        return []
    else:
        respond('200 OK',[('Content-Type','application/json')])
    return [json.dumps(value).encode('utf-8')]
"#,
    )
    .unwrap();
    let item = json!({"name":"PRIVATE_INPUT","counts":[1,null,true]});
    let scenario = json!({"module":"app.py","export":"app","steps":[
        {"method":"GET","path":"/value?user=PRIVATE_USER","expect":{"status":200,"json":null}},
        {"method":"POST","path":"/value","json":item,"expect":{"status":201,"json":item}},
        {"method":"GET","path":"/value","expect":{"status":200,"json":item}}
    ]});
    let mut second = scenario.clone();
    second["steps"][1]["json"] = Value::Null;
    second["steps"][1]["expect"]["json"] = Value::Null;
    second["steps"][2] =
        json!({"method":"DELETE","path":"/value","expect":{"status":204,"empty":true}});
    spec(root, json!([scenario, second]), "python");
    let a = audit(root, PYTHON, 0);
    assert_eq!(
        a["requirements"][0]["api"][1]["steps"][1]["actualStatus"],
        201
    );
    assert_eq!(a["summary"]["passed"], 1);
    let mut bad = scenario;
    bad["steps"][2]["expect"] = json!({"status":202,"json":"PRIVATE_EXPECTATION"});
    spec(root, json!([bad]), "python");
    let a = audit(root, PYTHON, 1);
    assert_eq!(
        a["requirements"][0]["api"][0]["steps"][2]["mismatches"],
        json!(["status", "json"])
    );
    assert_eq!(a["issues"][0]["rule"], "api.response");
    assert!(cli(root, "audit", &["--format", "html"], PYTHON, 1).contains("apiView"));
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn http_regression_test_catches_the_reservation_mutation_after_repair() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in [
        "alchemi.audit.json",
        "package.json",
        "src/handler.mjs",
        "src/cart.mjs",
        "test/cart.test.mjs",
    ] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(fixture().join(file), target).unwrap();
    }
    fs::write(
        root.join("test/cart-http.test.mjs"),
        include_str!("data/cart-http.test.mjs"),
    )
    .unwrap();
    let red = audit(root, NODE, 1);
    assert_eq!(red["checks"][0]["status"], "failed");
    let file = root.join("src/cart.mjs");
    let fixed = fs::read_to_string(&file)
        .unwrap()
        .replace("quantity < 4", "quantity <= 4");
    fs::write(&file, fixed).unwrap();
    let green = audit(root, NODE, 0);
    assert_eq!(green["checks"][0]["status"], "passed");
    let result: Value = serde_json::from_str(&cli(
        root,
        "challenge",
        &["--format", "json", "--limit", "1"],
        NODE,
        0,
    ))
    .unwrap();
    assert_eq!(result["trials"][0]["file"], "src/cart.mjs");
    assert_eq!(result["trials"][0]["result"], "detected");
    for run in result["trials"][0]["runs"].as_array().unwrap() {
        assert_eq!(run["test"], "failed");
        assert_eq!(
            run["mismatches"],
            json!(["CART api 1 step 3", "CART api 1 step 6"])
        );
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn module_collision_wsgi_loads_only_the_requested_handler() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("http")).unwrap();
    fs::write(root.join("http/value.py"), "payload = b'null'\n").unwrap();
    fs::write(
        root.join("http/app.py"),
        r#"from .value import payload
import http.client
def handler(env, respond):
    respond('200 OK', [('Content-Type','application/json')])
    return [payload]
"#,
    )
    .unwrap();
    let mut s = scenario("/PRIVATE_PATH");
    s["module"] = json!("http/app.py");
    spec(root, json!([s]), "python");
    assert_eq!(
        audit(root, PYTHON, 0)["requirements"][0]["api"][0]["status"],
        "passed"
    );
    fs::write(root.join("http/value.py"), "payload = b'false'\n").unwrap();
    let mismatch = audit(root, PYTHON, 1);
    assert_eq!(
        mismatch["requirements"][0]["api"][0]["steps"][0]["mismatches"],
        json!(["json"])
    );
}
