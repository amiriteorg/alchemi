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
fn opt_in_is_private_and_bound_to_the_contract() {
    let dir = site();
    let root = dir.path();
    let list = root.join("scope.md");
    let source = fs::read_to_string(fixture("checklists/restore.md"))
        .unwrap()
        .replace("Spring notes", "PRIVATE_sample");
    fs::write(&list, &source).unwrap();
    let path = list.to_str().unwrap();
    let mut draft = parse(run(
        root,
        "audit",
        &["--checklist", path, "--draft"],
        false,
        0,
    ));
    let fill = &draft["requirements"][0]["journeys"][0]["steps"][0];
    assert_eq!(fill["verifyOnReload"], true);
    assert_eq!(fill["value"], "PRIVATE_sample");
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
    for j in report["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(
            j["reloadChecks"],
            json!([{"step":1,"distinctStart":"unverified","beforeReload":"unverified","afterReload":"unverified"}])
        );
    }
    draft["requirements"][0]["journeys"][0]["steps"][0]["verifyOnReload"] = json!(false);
    let ordinary = parse(audit(root, &draft, false, 2));
    assert_ne!(ordinary["snapshotId"], report["snapshotId"]);
    assert!(
        ordinary["requirements"][0]["journeys"][0]
            .get("reloadChecks")
            .is_none()
    );
    fs::write(
        &list,
        source.replace("verify on reload", "verify on refresh"),
    )
    .unwrap();
    assert!(run(root, "audit", &["--checklist", path, "--draft"], false, 2).is_empty());
}

#[test]
fn reject_ambiguous_checks_and_invalid_flags() {
    let dir = site();
    let fill = json!({"action":"fill","id":"title","value":"PRIVATE_input","verifyOnReload":true});
    let expect = json!([{"id":"message","text":"ok"}]);
    let invalid =
        |steps| assert!(audit(dir.path(), &document(steps, expect.clone()), false, 2).is_empty());
    for flag in [Value::Null, json!("false"), json!(1)] {
        let mut step = fill.clone();
        step["verifyOnReload"] = flag;
        invalid(json!([step]));
    }
    invalid(json!([{"action":"click","id":"save","verifyOnReload":true}]));
    invalid(json!([{"action":"fill","id":"title","value":"  ","verifyOnReload":true}]));
    invalid(json!([fill,{"action":"fill","id":"title","value":"other"}]));
    let steps: Vec<_> = (1..=5)
        .map(|i| {
            let mut step = fill.clone();
            step["id"] = json!(i.to_string());
            step
        })
        .collect();
    invalid(json!(steps));
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn working_indicator_still_loses_the_value_in_both_views() {
    let dir = site();
    let root = dir.path();
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(["apply", "--unidiff-zero"])
            .arg(fixture("checklists/draft.patch"))
            .status()
            .unwrap()
            .success()
    );
    let list = fixture("checklists/restore.md");
    let path = list.to_str().unwrap();
    let out = parse(run(
        root,
        "audit",
        &["--checklist", path, "--format", "json"],
        true,
        1,
    ));
    let views = out["requirements"][0]["journeys"].as_array().unwrap();
    assert_eq!(views.len(), 2);
    for j in views {
        assert_eq!(
            j["transition"]["checks"][0],
            json!({"assertion":1,"reference":"@1","before":"passed","after":"passed","withoutAction":"passed"})
        );
        assert_eq!(
            j["reloadChecks"],
            json!([{"step":1,"distinctStart":"passed","beforeReload":"passed","afterReload":"failed"}])
        );
        assert_eq!(j["mismatches"], json!([]));
    }
    let text = run(
        root,
        "audit",
        &["--checklist", path, "--format", "text"],
        true,
        1,
    );
    assert!(text.contains("After reload Failed"));
    assert!(text.contains("Failed reload check at line 7"));
    let bad = root.join("fake.patch");
    fs::write(
        &bad,
        "--- a/draft.mjs\n+++ b/draft.mjs\n@@ -4 +4 @@\n-\n+title.value = \"Spring notes\";\n",
    )
    .unwrap();
    assert!(
        run(
            root,
            "repair",
            &[
                "--checklist",
                path,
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
fn one_reload_checks_multiple_fields_exactly_and_rejects_defaults_and_cleared_edits() {
    let dir = site();
    let root = dir.path();
    let page = fs::read_to_string(root.join("index.html"))
        .unwrap()
        .replace("<input ", "<input id=\"title\" ")
        .replace(
            "<button>",
            "<label>Body<textarea id=\"body\"></textarea></label><button>",
        )
        .replace("<output ", "<output id=\"message\" ");
    fs::write(root.join("index.html"), page).unwrap();
    let steps = json!([
        {"action":"fill","id":"title","value":"PRIVATE_edit  1","verifyOnReload":true},
        {"action":"fill","id":"body","value":"PRIVATE_notes","verifyOnReload":true},
        {"action":"click","id":"save"}
    ]);
    let doc = document(steps, json!([{"id":"message","text":"Saved"}]));
    let js = r#"
const field=document.querySelector("input"), notes=document.querySelector("textarea"),button=document.querySelector("button");
button.id="save";
field.value=sessionStorage.title??"";
notes.value=sessionStorage.body??"";
button.onclick=()=>{
  sessionStorage.title=field.value;
  sessionStorage.body=notes.value;
};
"#;
    let check = |script: &str, code| {
        fs::write(root.join("draft.mjs"), script).unwrap();
        let reply = parse(audit(root, &doc, true, code));
        reply["requirements"][0]["journeys"][0]["reloadChecks"].clone()
    };
    let good = check(js, 0);
    assert_eq!(good[0]["afterReload"], "passed");
    assert_eq!(good[1]["afterReload"], "passed");
    let partial = check(
        &js.replace("title=field.value", "title=field.value.replace('  ',' ')"),
        1,
    );
    assert_eq!(partial[0]["afterReload"], "failed");
    assert_eq!(partial[1]["afterReload"], "passed");
    let cleared = check(
        &js.replace("body=notes.value;", "body=notes.value;notes.value='';"),
        1,
    );
    assert_eq!(cleared[1]["beforeReload"], "failed");
    assert_eq!(cleared[1]["afterReload"], "passed");
    let default = check(&format!("{js}\nnotes.value='PRIVATE_notes';"), 1);
    assert_eq!(default[1]["distinctStart"], "failed");
    let hidden = check(
        &format!("{js}\nif(sessionStorage.body)notes.style.opacity='0';"),
        1,
    );
    assert_eq!(hidden[1]["afterReload"], "failed");
    let moved = check(
        &format!("{js}\nbutton.addEventListener('click',()=>history.pushState(null,'','#other'));"),
        1,
    );
    assert_eq!(moved[0]["beforeReload"], "failed");
    assert_eq!(moved[0]["afterReload"], "unverified");
    let stopped = check(&js.replace("button.id=\"save\";", ""), 1);
    assert_eq!(stopped[0]["distinctStart"], "unverified");
    assert_eq!(stopped[1]["afterReload"], "unverified");
}

#[test]
fn restart_is_an_explicit_stronger_contract_with_no_static_credit() {
    let dir = site();
    let root = dir.path();
    let list = fixture("checklists/restart.md");
    let path = list.to_str().unwrap();
    let mut draft = parse(run(
        root,
        "audit",
        &["--checklist", path, "--draft"],
        false,
        0,
    ));
    let fill = &draft["requirements"][0]["journeys"][0]["steps"][0];
    assert_eq!(fill["verifyOnRestart"], true);
    assert!(fill.get("verifyOnReload").is_none());
    let report = parse(run(
        root,
        "audit",
        &["--checklist", path, "--format", "json"],
        false,
        2,
    ));
    assert_eq!(
        report["checklist"]["entries"][0]["scenarios"][0]["steps"][0]["verifyOnRestart"],
        true
    );
    for j in report["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(j["reloadChecks"][0]["afterRestart"], "unverified");
        assert_eq!(j["status"], "unverified");
    }
    let snapshot = parse(audit(root, &draft, false, 2))["snapshotId"].clone();
    let step = &mut draft["requirements"][0]["journeys"][0]["steps"][0];
    step["verifyOnReload"] = json!(true);
    assert!(audit(root, &draft, false, 2).is_empty());
    draft["requirements"][0]["journeys"][0]["steps"][0]["verifyOnRestart"] = json!(false);
    assert_ne!(parse(audit(root, &draft, false, 2))["snapshotId"], snapshot);
    for bad in [Value::Null, json!("true"), json!(0)] {
        let doc = document(
            json!([{"action":"fill","id":"title","value":"PRIVATE_input","verifyOnRestart":bad}]),
            json!([{"id":"message","text":"ok"}]),
        );
        assert!(audit(root, &doc, false, 2).is_empty());
    }
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn session_storage_passes_reload_but_fails_a_new_browser_visit() {
    let dir = site();
    let root = dir.path();
    fs::copy(fixture("checklists/session.mjs"), root.join("draft.mjs")).unwrap();
    let list = fixture("checklists/restart.md");
    let path = list.to_str().unwrap();
    let text = run(
        root,
        "audit",
        &["--checklist", path, "--format", "text"],
        true,
        1,
    );
    assert_eq!(
        text.matches("After reload Passed   After restart Failed")
            .count(),
        2
    );
    assert_eq!(text.matches("Failed restart check at line 7").count(), 2);
    assert!(!text.contains("Spring notes"));
    let html = run(
        root,
        "audit",
        &["--checklist", path, "--format", "html"],
        true,
        1,
    );
    assert!(html.contains("After restart") && !html.contains("Spring notes"));
    assert!(html.contains(include_str!("../../../assets/icon.svg").trim()));
    assert!(!html.contains("<image ") && html.contains("default-src 'none'"));
}

#[test]
#[ignore = "uses the pinned isolated browser"]
fn restart_checks_are_selective_isolated_and_still_offline() {
    let dir = site();
    let root = dir.path();
    let page = fs::read_to_string(root.join("index.html"))
        .unwrap()
        .replace(
            "<button>",
            "<label>Body<textarea id=\"body\"></textarea></label><button>",
        );
    fs::write(root.join("index.html"), page).unwrap();
    let doc = document(
        json!([
            {"action":"fill","label":"Title","value":"PRIVATE_one","verifyOnRestart":true},
            {"action":"fill","id":"body","value":"PRIVATE_two","verifyOnReload":true},
            {"action":"click","role":"button","name":"Save draft"}
        ]),
        json!([{"role":"status","text":"Saved"}]),
    );
    let js = r#"
const field=document.querySelector("input"), notes=document.querySelector("textarea");
field.value=localStorage.title??"";
notes.value=sessionStorage.body??"";
document.querySelector("button").onclick=()=>{
  localStorage.title=field.value;
  sessionStorage.body=notes.value;
};
if(field.value && !notes.value) {
  import("./restart.mjs");
}
"#;
    fs::write(root.join("draft.mjs"), js).unwrap();
    let check = |script: &str, code| {
        fs::write(root.join("restart.mjs"), script).unwrap();
        let reply = parse(audit(root, &doc, true, code));
        reply["requirements"][0]["journeys"][0].clone()
    };
    let good = check("", 0);
    assert_eq!(good["reloadChecks"][0]["afterRestart"], "passed");
    assert_eq!(good["reloadChecks"][1]["afterReload"], "passed");
    assert!(good["reloadChecks"][1].get("afterRestart").is_none());
    assert!(
        good["loadedAssets"]
            .as_array()
            .unwrap()
            .contains(&json!("restart.mjs"))
    );
    let blocked = check("fetch('/PRIVATE_missing').catch(()=>{});", 2);
    assert_eq!(blocked["blockedRequests"], 1);
    assert_eq!(blocked["status"], "unverified");
    let broken = check("throw Error('PRIVATE_error');", 1);
    assert_eq!(broken["pageErrors"], 1);
    assert_eq!(broken["status"], "failed");
    let moved = check("history.replaceState(null,'','#PRIVATE_route');", 1);
    assert_eq!(moved["reloadChecks"][0]["afterRestart"], "failed");
}
