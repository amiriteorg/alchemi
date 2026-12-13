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
fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for f in ["index.html", "booking.mjs"] {
        fs::copy(fixture("studio-booking").join(f), dir.path().join(f)).unwrap();
    }
    dir
}
fn run(root: &Path, op: &str, args: &[&str], live: bool, code: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(args);
    if live {
        cmd.arg("--sandbox-image")
            .arg(std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    }
    let out = cmd.output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!err.contains("PRIVATE_"));
    if !args.contains(&"--draft") {
        assert!(!text.contains("PRIVATE_"));
    }
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    text
}
fn check(root: &Path, steps: Value, expect: Value, live: bool, code: i32) -> Value {
    let spec = json!({"version":1,"requirements":[{"id":"TEST","title":"Review","journeys":[{
        "page":"index.html","viewport":"desktop","steps":steps,"expect":expect
    }]}]});
    fs::write(root.join("alchemi.audit.json"), spec.to_string()).unwrap();
    let text = run(root, "audit", &["--format", "json"], live, code);
    if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    }
}

#[test]
fn old_ids_are_stable_and_semantic_drafts_round_trip_without_leaking_names() {
    let root = site();
    let p = root.path();
    let a = check(
        p,
        json!([{"action":"fill","id":"name","value":"PRIVATE_input"}]),
        json!([{"id":"result","text":"PRIVATE_value"}]),
        false,
        2,
    );
    assert!(
        a["requirements"][0]["journeys"][0]
            .get("selectors")
            .is_none()
    );
    fs::remove_file(p.join("alchemi.audit.json")).unwrap();
    let file = p.join("scope.md");
    let brief = fs::read_to_string(fixture("checklists/booking.md"))
        .unwrap()
        .replace("Hours", "PRIVATE_label")
        .replace("Preview cost", "PRIVATE_button")
        .replace("Estimate", "PRIVATE_status")
        .replace("$72", "PRIVATE_expect");
    fs::write(&file, &brief).unwrap();
    let draft = run(
        p,
        "audit",
        &["--checklist", file.to_str().unwrap(), "--draft"],
        false,
        0,
    );
    let parsed: Value = serde_json::from_str(&draft).unwrap();
    let j = &parsed["requirements"][0]["journeys"][0];
    assert_eq!(j["steps"][0]["label"], "PRIVATE_label");
    assert_eq!(j["steps"][1]["role"], "button");
    assert_eq!(j["expect"][0]["name"], "PRIVATE_status");
    assert_eq!(j["expect"][0]["text"], "PRIVATE_expect");
    fs::write(p.join("alchemi.audit.json"), draft).unwrap();
    let read = || -> Value {
        serde_json::from_str(&run(p, "audit", &["--format", "json"], false, 2)).unwrap()
    };
    let a = read();
    let j = &a["requirements"][0]["journeys"][0];
    assert_eq!(j["selectors"]["steps"][0], json!({"by":"label"}));
    assert_eq!(j["status"], "unverified");
    fs::write(
        p.join("alchemi.audit.json"),
        parsed.to_string().replace("PRIVATE_label", "PRIVATE_other"),
    )
    .unwrap();
    assert_ne!(a["snapshotId"], read()["snapshotId"]);
    fs::remove_file(p.join("alchemi.audit.json")).unwrap();
    for format in ["text", "html", "json"] {
        run(
            p,
            "audit",
            &["--checklist", file.to_str().unwrap(), "--format", format],
            false,
            2,
        );
    }
}

#[test]
fn inconsistent_ambiguous_and_unknown_selector_syntax_is_rejected() {
    let root = site();
    let p = root.path();
    for step in [
        json!({"action":"click","role":"button"}),
        json!({"action":"click","role":"button","name":""}),
        json!({"action":"click","role":"button","name":"PRIVATE_  label"}),
        json!({"action":"click","role":"button","id":"ok","name":"PRIVATE_name"}),
        json!({"action":"fill","label":"PRIVATE_label","id":"name","value":"x"}),
        json!({"action":"fill","label":"a","value":"x","selector":"PRIVATE_"}),
        json!({"action":"press","label":"a","key":"Tab"}),
        json!({"action":"waitFor","role":"notarole"}),
        json!({"action":"click","label":"f".repeat(257)}),
        json!({"action":"click","label":"PRIVATE_\ntext"}),
    ] {
        assert!(
            check(
                p,
                json!([step]),
                json!([{"role":"heading","text":"x"}]),
                false,
                2
            )
            .is_null(),
            "{step}"
        );
    }
    for expect in [
        json!([{"id":"@1","text":"no"}]),
        json!([{"id":"a","label":"b","text":"no"}]),
        json!([{"role":"heading","text":"no","extra":true}]),
        json!([{"name":"PRIVATE_","text":"no"}]),
        json!([{"role":"status","text":"a"},{"role":"status","text":"b"}]),
    ] {
        assert!(
            check(p, json!([]), expect.clone(), false, 2).is_null(),
            "{expect}"
        );
    }
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn a_site_without_ids_can_be_verified_and_repaired_on_both_viewports() {
    let root = site();
    let p = root.path();
    let list = fixture("checklists/booking.md");
    let args = ["--checklist", list.to_str().unwrap(), "--format", "json"];
    let audit: Value = serde_json::from_str(&run(p, "audit", &args, true, 1)).unwrap();
    for j in audit["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(j["completedSteps"], 3);
        assert_eq!(j["mismatches"], json!(["@1"]));
        assert_eq!(j["selectors"]["assertions"], json!([{"by":"status"}]));
    }
    let input = fs::read_to_string(p.join("booking.mjs")).unwrap();
    let fixed: Value = serde_json::from_str(&run(
        p,
        "repair",
        &[
            "--checklist",
            list.to_str().unwrap(),
            "--format",
            "json",
            "--snapshot",
            audit["snapshotId"].as_str().unwrap(),
        ],
        true,
        0,
    ))
    .unwrap();
    assert_eq!(fixed["verified"], true);
    let last = fixed["attempts"].as_array().unwrap().last().unwrap();
    for run in ["candidate", "confirmation"] {
        assert_eq!(
            last[run]["outcomes"],
            json!({"QUOTE journey 1":"passed","QUOTE journey 2":"passed"})
        );
    }
    assert_eq!(input, fs::read_to_string(p.join("booking.mjs")).unwrap());
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn exact_matching_distinguishes_ambiguous_missing_hidden_and_wrong_text() {
    let root = site();
    let p = root.path();
    let file = p.join("index.html");
    let original = fs::read_to_string(&file)
        .unwrap()
        .replace("Hours", "PRIVATE_hours")
        .replace("Preview cost", "PRIVATE_save")
        .replace("Estimate", "PRIVATE_total")
        .replace("$24", "PRIVATE_result");
    let steps = json!([{"action":"fill","label":"PRIVATE_hours","value":"3"},
        {"action":"click","role":"button","name":"PRIVATE_save"}]);
    let expected = json!([{"role":"status","name":"PRIVATE_total","text":"PRIVATE_result"}]);
    for (replacement, reason) in [
        ("<button>PRIVATE_save</button></form>", "ambiguous"),
        ("</form>", "missing"),
    ] {
        let html = if reason == "missing" {
            original.replace("PRIVATE_save", "PRIVATE_save extra")
        } else {
            original.replace("</form>", replacement)
        };
        fs::write(&file, html).unwrap();
        let a = check(p, steps.clone(), expected.clone(), true, 1);
        let j = &a["requirements"][0]["journeys"][0];
        assert_eq!(j["selectors"]["steps"][1]["problem"], reason);
        assert_eq!(j["completedSteps"], 1);
        assert_eq!(j["mismatches"], json!([]));
        assert!(j["selectors"]["assertions"][0].get("problem").is_none());
    }
    let duplicate =
        r#"<output role="status" aria-label="PRIVATE_total">PRIVATE_result</output></main>"#;
    for (html, reason) in [
        (original.replace("</main>", duplicate), "ambiguous"),
        (
            original.replace("<output ", "<output style=\"opacity:0\" "),
            "unavailable",
        ),
        (
            original.replace("PRIVATE_total", "PRIVATE_other"),
            "missing",
        ),
    ] {
        fs::write(&file, html).unwrap();
        let a = check(p, json!([]), expected.clone(), true, 1);
        let j = &a["requirements"][0]["journeys"][0];
        assert_eq!(j["selectors"]["assertions"][0]["problem"], reason);
        assert_eq!(j["mismatches"], json!(["@1"]));
    }
    fs::write(
        &file,
        original
            .replace("PRIVATE_result", "$24")
            .replace("</form>", "<button>PRIVATE_save extra</button></form>"),
    )
    .unwrap();
    let script = p.join("booking.mjs");
    fs::write(
        &script,
        fs::read_to_string(&script)
            .unwrap()
            .replace("hours.defaultValue", "hours.value"),
    )
    .unwrap();
    let a = check(p, steps, json!([{"role":"status","text":"$72"}]), true, 0);
    assert_eq!(a["verdict"], "passed");
}

#[test]
#[ignore = "uses the isolated browser against a real offline report"]
fn report_can_be_reviewed_by_name_with_mixed_id_and_role_assertions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let list = fixture("checklists/booking.md");
    let html = run(
        &fixture("studio-booking"),
        "audit",
        &["--checklist", list.to_str().unwrap(), "--format", "html"],
        false,
        2,
    );
    fs::write(root.join("index.html"), html).unwrap();
    let audit = check(
        root,
        json!([
            {"action":"click","role":"button","name":"View checks for QUOTE"}
        ]),
        json!([
            {"id":"scenario-line-6","text":"Checklist line 6 / index.html"},
            {"role":"heading","name":"Acceptance checklist","text":"Acceptance checklist"}
        ]),
        true,
        0,
    );
    let journey = &audit["requirements"][0]["journeys"][0];
    assert_eq!(
        journey["selectors"]["assertions"],
        json!([{"by":"id"},{"by":"heading"}])
    );
    assert_eq!(journey["accessibility"], json!([]));
    assert_eq!(journey["blockedRequests"], 0);
}
