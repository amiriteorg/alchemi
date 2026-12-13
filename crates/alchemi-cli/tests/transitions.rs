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
    for f in ["index.html", "draft.mjs"] {
        fs::copy(fixture("save-draft").join(f), dir.path().join(f)).unwrap();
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
fn parse(data: String) -> Value {
    serde_json::from_str(&data).unwrap()
}
fn document(steps: Value, expect: Value) -> Value {
    json!({"version":1,"requirements":[{"id":"TEST","title":"Test","journeys":[{
        "page":"index.html","viewport":"desktop","steps":steps,"expect":expect
    }]}]})
}
fn audit(root: &Path, doc: &Value, live: bool, code: i32) -> String {
    fs::write(root.join("alchemi.audit.json"), doc.to_string()).unwrap();
    run(root, "audit", &["--format", "json"], live, code)
}

#[test]
fn conversion_preserves_answers_only_in_the_explicit_draft_and_binds_the_snapshot() {
    let dir = site();
    let root = dir.path();
    let list = root.join("scope.md");
    let source = fs::read_to_string(fixture("checklists/draft.md"))
        .unwrap()
        .replace("Unsaved", "PRIVATE_initial")
        .replace("Saved", "PRIVATE_final");
    fs::write(&list, source).unwrap();
    let path = list.to_str().unwrap();
    let draft = parse(run(
        root,
        "audit",
        &["--checklist", path, "--draft"],
        false,
        0,
    ));
    let expected = &draft["requirements"][0]["journeys"][0]["expect"][0];
    assert_eq!(expected["from"], "PRIVATE_initial");
    assert_eq!(expected["text"], "PRIVATE_final");
    for fmt in ["html", "text", "json"] {
        run(
            root,
            "audit",
            &["--checklist", path, "--format", fmt],
            false,
            2,
        );
    }
    let report = parse(audit(root, &draft, false, 2));
    let t = &report["requirements"][0]["journeys"][0]["transition"];
    assert_eq!(t["step"], 2);
    assert_eq!(t["checks"][0]["before"], "unverified");
    assert_eq!(t["checks"][0]["after"], "unverified");
    assert_eq!(t["checks"][0]["withoutAction"], "unverified");
    assert!(t["controlMs"].is_null());
    let changed = parse(
        draft
            .to_string()
            .replace("PRIVATE_initial", "PRIVATE_other"),
    );
    assert_ne!(
        parse(audit(root, &changed, false, 2))["snapshotId"],
        report["snapshotId"]
    );
}

#[test]
fn controls_use_slots_and_cannot_be_silently_disabled() {
    let dir = site();
    let click = json!([{"action":"click","id":"start"}]);
    let change = json!([{"id":"state","from":"not yet","text":"done"}]);
    for bad in [
        Value::Null,
        json!(" "),
        json!(" done  "),
        json!(1),
        json!("a".repeat(2049)),
    ] {
        let mut expect = change.clone();
        expect[0]["from"] = bad;
        assert!(audit(dir.path(), &document(click.clone(), expect), false, 2).is_empty());
    }
    for steps in [json!([]), json!([{"action":"waitFor","id":"state"}])] {
        assert!(audit(dir.path(), &document(steps, change.clone()), false, 2).is_empty());
    }
    let mut doc = document(click, change);
    let journey = doc["requirements"][0]["journeys"][0].clone();
    doc["requirements"][0]["journeys"] = json!(vec![journey.clone(); 16]);
    assert!(!audit(dir.path(), &doc, false, 2).is_empty());
    doc["requirements"][0]["journeys"] = json!(vec![journey; 17]);
    assert!(audit(dir.path(), &doc, false, 2).is_empty());
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn a_dead_button_passes_the_original_example_but_fails_both_controlled_journeys() {
    let dir = site();
    let root = dir.path();
    let spec = fixture("checklists/draft.json");
    let list = fixture("checklists/draft.md");
    let baseline = parse(run(
        root,
        "audit",
        &[
            "--spec",
            spec.to_str().unwrap(),
            "--checklist",
            list.to_str().unwrap(),
            "--format",
            "json",
        ],
        true,
        1,
    ));
    let r = &baseline["requirements"];
    assert_eq!(r[0]["status"], "passed");
    assert!(r[0]["journeys"][0].get("transition").is_none());
    for j in r[1]["journeys"].as_array().unwrap() {
        assert_eq!(j["mismatches"], json!([]));
        assert_eq!(j["status"], "failed");
        let t = &j["transition"];
        assert_eq!(
            t["checks"][0],
            json!({"assertion":1,"reference":"@1","before":"failed","after":"passed","withoutAction":"failed"})
        );
        assert!(t["controlMs"].as_u64().unwrap() >= 100);
    }
    let text = run(
        root,
        "audit",
        &["--checklist", list.to_str().unwrap(), "--format", "text"],
        true,
        1,
    );
    assert!(text.contains("Failed assertion at line 9"));
    let bad = root.join("noop.patch");
    fs::write(&bad,"--- a/draft.mjs\n+++ b/draft.mjs\n@@ -5 +5 @@\n-save.addEventListener(\"click\", () => {});\n+save.addEventListener(\"click\", () => { state.textContent = \"Saved\"; });\n").unwrap();
    assert!(
        run(
            root,
            "repair",
            &[
                "--checklist",
                list.to_str().unwrap(),
                "--patch",
                bad.to_str().unwrap(),
                "--format",
                "patch"
            ],
            true,
            1
        )
        .is_empty()
    );
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn a_timer_can_produce_both_expected_values_and_still_fail_without_the_click() {
    let dir = site();
    let p = dir.path();
    let script = r#"const state=document.querySelector("output");
    document.querySelector("input").addEventListener("input",()=>{
        state.textContent="PRIVATE_before";
        setTimeout(()=>{state.textContent="PRIVATE_after";state.id="ready";},550);
    });"#;
    fs::write(p.join("draft.mjs"), script).unwrap();
    let doc = document(
        json!([
            {"action":"fill","label":"Title","value":"PRIVATE_input"},
            {"action":"click","role":"button","name":"Save draft"},
            {"action":"waitFor","id":"ready"}
        ]),
        json!([
            {"role":"heading","text":"Draft editor"},
            {"role":"status","from":"PRIVATE_before","text":"PRIVATE_after"}
        ]),
    );
    let a = parse(audit(p, &doc, true, 1));
    let t = &a["requirements"][0]["journeys"][0]["transition"];
    assert_eq!(t["step"], 2);
    assert_eq!(
        t["checks"],
        json!([{"assertion":2,"reference":"@2","before":"passed","after":"passed","withoutAction":"failed"}])
    );
    assert!(
        a["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["rule"] == "browser.control")
    );
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn id_based_changes_share_a_control_and_an_unavailable_replay_never_passes() {
    let dir = site();
    let root = dir.path();
    let html = fs::read_to_string(root.join("index.html"))
        .unwrap()
        .replace("<output ", "<output id=\"state\" ")
        .replace("<button>", "<button id=\"save\">");
    fs::write(root.join("index.html"), html).unwrap();
    let working = r#"const save=document.querySelector("button");
        save.onclick=()=>{save.textContent="PRIVATE_done";document.querySelector("output").textContent="PRIVATE_next";};"#;
    fs::write(root.join("draft.mjs"), working).unwrap();
    let mut doc = document(
        json!([{"action":"click","id":"save"}]),
        json!([
            {"id":"state","from":"Saved","text":"PRIVATE_next"},
            {"id":"save","from":"Save draft","text":"PRIVATE_done"}
        ]),
    );
    let verified = parse(audit(root, &doc, true, 0));
    let checks = &verified["requirements"][0]["journeys"][0]["transition"]["checks"];
    for i in [0, 1] {
        for phase in ["before", "after", "withoutAction"] {
            assert_eq!(checks[i][phase], "passed");
        }
    }
    // A runtime error in the control prevents a pass even when the main run succeeds.
    let with_error = format!(
        r#"{working}
        const timer=setTimeout(()=>{{throw Error("PRIVATE_control");}},400);
        save.addEventListener("click",()=>{{clearTimeout(timer);setTimeout(()=>{{save.id="ready";}},550);}});"#
    );
    fs::write(root.join("draft.mjs"), with_error).unwrap();
    let j = &mut doc["requirements"][0]["journeys"][0];
    j["steps"] = json!([{"action":"click","id":"save"},{"action":"waitFor","id":"ready"}]);
    j["expect"].as_array_mut().unwrap().pop();
    let incomplete = parse(audit(root, &doc, true, 2));
    let j = &incomplete["requirements"][0]["journeys"][0];
    assert_eq!(j["status"], "unverified");
    assert_eq!(j["transition"]["checks"][0]["withoutAction"], "unverified");
}
