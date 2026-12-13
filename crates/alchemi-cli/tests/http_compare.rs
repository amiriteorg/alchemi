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

fn cli(op: &str, root: &Path, image: &str) -> Command {
    let (image, socket) = if image.is_empty() {
        (
            format!("sha256:{}", "0".repeat(64)),
            "/tmp/no-alchemi-engine.sock".into(),
        )
    } else {
        (
            std::env::var(image).unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    };
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op)
        .arg(root)
        .args(["--sandbox-image", &image, "--docker-socket", &socket]);
    cmd
}

fn run(cmd: &mut Command, exit: i32) -> String {
    let out = cmd.output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(exit), "{err} {text}");
    assert!(!err.contains("PRIVATE_"));
    if !cmd.get_args().any(|a| a == "spec") {
        assert!(!text.contains("PRIVATE_"));
    }
    if exit != 0 && cmd.get_args().any(|a| a == "spec") {
        assert!(text.is_empty());
    }
    text
}

fn report(cmd: &mut Command, exit: i32) -> Value {
    serde_json::from_str(&run(cmd.args(["--format", "json"]), exit)).unwrap()
}

const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const PY: &str = "ALCHEMI_PYTHON_IMAGE";

fn pair(image: &str) -> Command {
    let dir = fixture("rewrite-quote");
    let mut cmd = cli("compare", &dir.join("candidate"), image);
    cmd.arg("--against")
        .arg(dir.join("reference"))
        .arg("--spec")
        .arg(dir.join("acceptance.json"))
        .args(["--limit", "0"]);
    cmd
}

#[test]
fn api_mode_requires_scenarios_complete_pairing_and_no_private_export() {
    assert!(run(pair("").args(["--api", "--format", "spec"]), 2).is_empty());
    assert!(run(pair("").args(["--openapi", "PRIVATE_missing"]), 2).is_empty());
    assert!(run(pair("").args(["--api", "--snapshot", &"f".repeat(64)]), 2).is_empty());
    let tmp = tempdir().unwrap();
    let f = tmp.path().join("input.json");
    let dir = fixture("rewrite-quote");
    let mut cmd = cli("compare", &dir.join("candidate"), "");
    cmd.arg("--against")
        .arg(dir.join("reference"))
        .arg("--api")
        .arg("--spec")
        .arg(&f);
    fs::copy(fixture("shipping-node/alchemi.audit.json"), &f).unwrap();
    assert!(run(&mut cmd, 2).is_empty());
    let mut spec: Value =
        serde_json::from_slice(&fs::read(dir.join("acceptance.json")).unwrap()).unwrap();
    spec["requirements"][0]["api"][0]["steps"][0]["json"] = json!(9007199254740992_u64);
    fs::write(&f, spec.to_string()).unwrap();
    assert!(run(&mut cmd, 2).is_empty());
    fs::write(
        &f,
        json!({"openapi":"3.1.0","paths":{"/PRIVATE_ROUTE":{"get":{"responses":{"default":{}}}}}})
            .to_string(),
    )
    .unwrap();
    assert!(
        run(
            pair("")
                .arg("--openapi")
                .arg(&f)
                .args(["--handler", "quote.mjs:handler"]),
            2
        )
        .is_empty()
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn detects_a_missing_field_after_two_green_audits_without_exporting_it() {
    let dir = fixture("rewrite-quote");
    for side in ["candidate", "reference"] {
        let checked = report(
            cli("audit", &dir.join(side), NODE)
                .arg("--spec")
                .arg(dir.join("acceptance.json")),
            0,
        );
        assert_eq!(
            checked["requirements"][0]["api"][0]["steps"][1]["status"],
            "passed"
        );
    }
    let previous = report(&mut pair(NODE), 0);
    assert!(previous.get("http").is_none());
    assert!(previous["summary"].get("requests").is_none());
    let r = report(pair(NODE).arg("--api"), 1);
    assert_eq!(
        r["summary"],
        json!({"seeds":1,"generated":0,"requests":2,"matched":2,"changed":1,"inconclusive":0})
    );
    assert_eq!(r["snapshotId"], previous["snapshotId"]);
    assert_eq!(r["http"][0]["result"], "matched");
    let get = &r["http"][1];
    assert_eq!(get["comparison"], "fieldsRemoved");
    assert_eq!(get["result"], "changed");
    assert_eq!(get["reference"], json!({"state":"passed","status":200}));
    assert_eq!(get["candidate"], get["reference"]);
    let html = run(
        pair(NODE).args([
            "--api",
            "--format",
            "html",
            "--snapshot",
            r["snapshotId"].as_str().unwrap(),
            "--reference-snapshot",
            r["referenceSnapshotId"].as_str().unwrap(),
        ]),
        1,
    );
    for text in [r.to_string(), html] {
        assert!(
            !text.contains("currency")
                && !text.contains("EUR")
                && !text.contains("quantity")
                && !text.contains("/quote\"")
        );
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn openapi_can_stand_alone_and_rejects_stale_or_conflicting_references() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let old = root.join("old");
    let new = root.join("new");
    fs::create_dir(&old).unwrap();
    fs::create_dir(&new).unwrap();
    let source = fs::read_to_string(fixture("shipping-python/quote.py")).unwrap();
    let file = root.join("api.json");
    let doc = fs::read_to_string(fixture("reports/shipping-schema.openapi.json")).unwrap();
    fs::write(&file, &doc).unwrap();
    fs::write(old.join("quote.py"), &source).unwrap();
    fs::write(new.join("quote.py"), &source).unwrap();
    let check = || {
        let mut cmd = cli("compare", &new, PY);
        cmd.arg("--against")
            .arg(&old)
            .arg("--openapi")
            .arg(&file)
            .args(["--handler", "quote.py:application"]);
        cmd
    };
    let matched = report(&mut check(), 0);
    assert_eq!(matched["summary"]["matched"], 2);
    assert_eq!(matched["trials"], json!([]));
    let changed = source.replace("items >= 4", "items > 4");
    fs::write(new.join("quote.py"), &changed).unwrap();
    let diff = report(&mut check(), 1);
    assert_eq!(diff["http"][0]["candidate"]["state"], "conflict");
    assert_eq!(diff["http"][0]["comparison"], "value");
    assert_eq!(diff["http"][1]["result"], "matched");
    fs::write(old.join("quote.py"), changed).unwrap();
    let gap = report(&mut check(), 2);
    assert_eq!(gap["http"][0]["reference"]["state"], "conflict");
    assert_eq!(gap["http"][0]["result"], "inconclusive");
    assert_eq!(gap["verdict"], "incomplete");
    fs::write(&file, format!("{doc}\n")).unwrap();
    assert!(
        run(
            check().args(["--snapshot", gap["snapshotId"].as_str().unwrap()]),
            2
        )
        .is_empty()
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn sequence_requires_repeatable_results_and_a_valid_reference() {
    let tmp = tempdir().unwrap();
    let dir = fixture("rewrite-quote");
    let root = tmp.path();
    let spec = root.join("contract.json");
    let mut data: Value =
        serde_json::from_slice(&fs::read(dir.join("acceptance.json")).unwrap()).unwrap();
    data["requirements"][0]
        .as_object_mut()
        .unwrap()
        .remove("cases");
    fs::write(&spec, data.to_string()).unwrap();
    let check = || {
        let mut cmd = cli("compare", root, NODE);
        cmd.arg("--against")
            .arg(dir.join("reference"))
            .arg("--api")
            .arg("--spec")
            .arg(&spec);
        cmd
    };
    let source = fs::read_to_string(dir.join("reference/quote.mjs")).unwrap();
    let missing = report(&mut check(), 2);
    assert_eq!(missing["http"][0]["candidate"]["state"], "unavailable");
    for (code, exit, state, kind) in [
        (
            "res.writeHead(202).end(JSON.stringify(quote))",
            1,
            "conflict",
            json!("status"),
        ),
        (
            "res.writeHead(500).end(JSON.stringify(quote))",
            2,
            "conflict",
            Value::Null,
        ),
        (
            "res.writeHead(200,{'Content-Type':'text/plain'}).end(JSON.stringify(quote))",
            1,
            "conflict",
            json!("contentType"),
        ),
        (
            "res.end(JSON.stringify({...quote, stamp: Math.random()}))",
            2,
            "unstable",
            Value::Null,
        ),
        (
            "res.end(JSON.stringify({currency:quote.currency,total:quote.total}))",
            0,
            "passed",
            json!("same"),
        ),
    ] {
        fs::write(
            root.join("quote.mjs"),
            source.replace("res.end(JSON.stringify(quote))", code),
        )
        .unwrap();
        let r = report(&mut check(), exit);
        assert_eq!(r["http"][1]["comparison"], kind);
        assert_eq!(r["http"][1]["candidate"]["state"], state);
        assert_eq!(r["summary"]["inconclusive"], if exit == 2 { 2 } else { 0 });
    }
}

#[test]
#[ignore = "uses the pinned Node and browser images"]
fn comparison_report_focuses_the_changed_step_on_phone_and_desktop() {
    let dir = tempdir().unwrap();
    let html = run(pair(NODE).args(["--api", "--format", "html"]), 1);
    fs::write(dir.path().join("index.html"), html).unwrap();
    let journeys: Vec<_> = ["mobile", "desktop"]
        .into_iter()
        .map(|viewport| {
            json!({
                "page":"index.html","viewport":viewport,
                "steps":[{"action":"click","id":"review-changes"}],
                "expect":[{"id":"selection","text":"Showing 1 of 3 checks"},
                    {"id":"headline","text":"1 response changed"}]
            })
        })
        .collect();
    fs::write(
        dir.path().join("alchemi.audit.json"),
        json!({"version":1,"requirements":[
            {"id":"VIEW","title":"Review a changed HTTP response","journeys":journeys}
        ]})
        .to_string(),
    )
    .unwrap();
    let review = report(&mut cli("audit", dir.path(), "ALCHEMI_BROWSER_IMAGE"), 0);
    for row in review["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(row["accessibility"], json!([]));
        assert_eq!(row["blockedRequests"], 0);
        assert_eq!(row["overflowPx"], 0);
    }
}
