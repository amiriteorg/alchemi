use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn run(root: &Path, op: &str, flags: &[&str], image: Option<&str>, code: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(root).args(flags);
    if let Some(key) = image {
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
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    assert!(!err.contains("PRIVATE_"));
    text
}

#[test]
fn checklist_combines_without_replacing_and_never_credits_a_checkbox() {
    let root = fixture("audit-store");
    let checklist = fixture("checklists/shipping.md");
    let spec = fixture("checklists/basic-shipping.json");
    let flags = [
        "--format",
        "json",
        "--spec",
        spec.to_str().unwrap(),
        "--checklist",
        checklist.to_str().unwrap(),
    ];
    let report: Value = serde_json::from_str(&run(&root, "audit", &flags, None, 2)).unwrap();
    assert_eq!(report["summary"]["unverified"], 2);
    assert_eq!(
        report["requirements"][0]["cases"][0]["module"],
        "src/cart.mjs"
    );
    assert_eq!(
        report["requirements"][1]["cases"][0]["status"],
        "unverified"
    );
    let entries = &report["checklist"]["entries"];
    assert_eq!(entries[0]["kind"], "linked");
    assert_eq!(entries[1]["kind"], "added");
    assert_eq!(entries[1]["exampleLines"], serde_json::json!([10]));
    let old: Value = serde_json::from_str(&run(&root, "audit", &flags[..4], None, 2)).unwrap();
    assert!(old.get("checklist").is_none());
    assert_ne!(old["snapshotId"], report["snapshotId"]);
    let draft: Value = serde_json::from_str(&run(
        &root,
        "audit",
        &["--draft", "--checklist", checklist.to_str().unwrap()],
        None,
        0,
    ))
    .unwrap();
    assert_eq!(draft["requirements"][0]["cases"], serde_json::json!([]));
    assert_eq!(draft["requirements"][1]["cases"][0]["expect"], 50);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("alchemi.audit.json"), draft.to_string()).unwrap();
    assert!(run(temp.path(), "audit", &[], None, 2).contains("POST-2"));
}

const TABLE: &str = "| Module | Export | Args | Expect |\n| --- | --- | --- | --- |\n";

#[test]
fn ambiguous_titles_and_changed_promises_never_inherit_tests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("review.md");
    fs::write(root.join("alchemi.audit.json"),r#"{"version":1,"requirements":[
      {"id":"A","title":"Old","cases":[{"module":"index.js","export":"run","args":[],"expect":true}]},
      {"id":"B","title":"Same"},{"id":"C","title":"Same"},{"id":"D","title":"Match"}
    ]}"#).unwrap();
    let flags = ["--format", "json", "--checklist", path.to_str().unwrap()];
    fs::write(
        &path,
        "- [x] `A` Updated\n- Same\n- Match\n- `BRIEF-001` New\n",
    )
    .unwrap();
    let a: Value = serde_json::from_str(&run(root, "audit", &flags, None, 2)).unwrap();
    let e = &a["checklist"]["entries"];
    assert_eq!(e[0]["kind"], "changed");
    assert_eq!(e[0]["requestedId"], "A");
    assert_eq!(e[0]["requirementId"], "BRIEF-002");
    assert_eq!(e[1]["kind"], "ambiguous");
    assert_eq!(e[2]["requirementId"], "D");
    assert_eq!(a["requirements"][0]["cases"].as_array().unwrap().len(), 1);
    assert_eq!(a["requirements"][4]["cases"], serde_json::json!([]));
    assert_eq!(a["summary"]["unverified"], 7);
    let html = run(
        root,
        "audit",
        &["--format", "html", flags[2], flags[3]],
        None,
        2,
    );
    assert!(html.contains("Acceptance checklist"));
    let text = run(root, "audit", &flags[2..], None, 2);
    assert!(text.contains("Wording differs from A") && text.contains("Multiple titles matched"));
    let old_id = a["snapshotId"].clone();
    fs::write(
        &path,
        "- [ ] `A` Updated\n- Same\n- Match\n- `BRIEF-001` New\n",
    )
    .unwrap();
    let b: Value = serde_json::from_str(&run(root, "audit", &flags, None, 2)).unwrap();
    assert_eq!(a["requirements"], b["requirements"]);
    assert_ne!(old_id, b["snapshotId"]);
}

#[test]
fn invalid_checklists_cannot_silently_drop_promises_or_override_the_contract() {
    let root = fixture("audit-store");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.md");
    let flags = ["--checklist", path.to_str().unwrap()];
    for bad in [
        "# Empty",
        "- Good\n1. Unparsed promise",
        "- Good\n```\n- Ignore\n```",
        "- [ ]",
        "- `bad id` Title",
        "- `one` A\n- `one` B",
        "- Same\n- Same",
        "- `POST-2` Free shipping starts at $50\n- Free shipping starts at $50",
        "- Good\n| module | export | args | ignored |",
        "- Good\n|a|b|c|d|",
        &format!("- Good\n{TABLE}"),
        &format!("- Good\n{TABLE}| a.js | run | 2 | 4 |"),
        &format!("- Good\n{TABLE}| a.js | run | [1] | PRIVATE_BAD |"),
        &format!("- Good\n{TABLE}| ../a.js | run | [] | false |"),
        &format!("- Good\n{TABLE}| a.py | run | [] | false |"),
        &format!(
            "- Good\n{TABLE}{}",
            "| a.js | run | [] | null |\n".repeat(30)
        ),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(run(&root, "audit", &flags, None, 2).is_empty(), "{bad}");
    }
    fs::write(&path, "- Valid\n").unwrap();
    assert!(
        run(
            &root,
            "audit",
            &["--brief", flags[1], flags[0], flags[1]],
            None,
            2
        )
        .is_empty()
    );
    let module = dir.path().join("index.mjs");
    fs::write(&module, "- Do not copy this into the sandbox").unwrap();
    assert!(
        run(
            dir.path(),
            "audit",
            &["--checklist", module.to_str().unwrap()],
            None,
            2
        )
        .is_empty()
    );
}

const NODE: Option<&str> = Some("ALCHEMI_SANDBOX_IMAGE");

#[test]
#[ignore = "uses the pinned Node runtime"]
fn checklist_recovers_omitted_behavior_and_binds_the_repair_to_the_review() {
    let root = fixture("audit-store");
    let spec = fixture("checklists/basic-shipping.json");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shipping.md");
    let flags = [
        "--spec",
        spec.to_str().unwrap(),
        "--checklist",
        path.to_str().unwrap(),
        "--format",
        "json",
    ];
    assert!(run(&root, "audit", &flags[..2], NODE, 0).contains("PASSED"));
    let full = fs::read_to_string(fixture("checklists/shipping.md")).unwrap();
    fs::write(&path, full.split('|').next().unwrap()).unwrap();
    let missing: Value = serde_json::from_str(&run(&root, "audit", &flags, NODE, 2)).unwrap();
    assert_eq!(missing["summary"]["unverified"], 1);
    let mut patch = flags;
    patch[5] = "patch";
    assert!(run(&root, "repair", &patch, NODE, 2).is_empty());
    fs::write(&path, &full).unwrap();
    let fail: Value = serde_json::from_str(&run(&root, "audit", &flags, NODE, 1)).unwrap();
    assert_eq!(fail["issues"][0]["rule"], "testing.missed-case");
    assert!(!fail.to_string().contains("received 55"));
    let mut bound = patch.to_vec();
    bound.extend(["--snapshot", fail["snapshotId"].as_str().unwrap()]);
    assert!(run(&root, "repair", &bound, NODE, 0).contains("subtotal >= 50"));
    fs::write(&path, full.replace("[x]", "[ ]")).unwrap();
    assert!(run(&root, "repair", &bound, NODE, 2).is_empty());
    let mut more = flags.to_vec();
    more.extend(["--snapshot", fail["snapshotId"].as_str().unwrap()]);
    assert!(run(&root, "challenge", &more, NODE, 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Python runtime"]
fn standalone_python_table_is_executable_and_keeps_provided_values_private() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("echo.py"), "def echo(value):\n    return value\n").unwrap();
    let path = root.join("brief.md");
    fs::write(&path,format!("# Behavior\n- [ ] `ECHO` Round-trip JSON\n{TABLE}| echo.py | echo | [{{\"a\":[\"PRIVATE_TEST\",false]}}] | {{\"a\":[\"PRIVATE_TEST\",false]}} |\n| echo.py | echo | [null] | null |")).unwrap();
    let flags = ["--checklist", path.to_str().unwrap(), "--format", "json"];
    let result = run(root, "audit", &flags, Some("ALCHEMI_PYTHON_IMAGE"), 0);
    assert!(!result.contains("PRIVATE_"));
    let a: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(a["runtime"], "python");
    assert_eq!(a["contract"], "checklist");
    assert_eq!(
        a["checklist"]["entries"][0]["exampleLines"],
        serde_json::json!([5, 6])
    );
    assert_eq!(a["requirements"][0]["cases"][1]["status"], "passed");
}

#[test]
fn same_merged_examples_from_a_different_contract_have_distinct_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("review.md");
    fs::write(
        &path,
        format!("- `A` Echo\n{TABLE}| a.js | run | [1] | 1 |"),
    )
    .unwrap();
    let spec = root.join("alchemi.audit.json");
    let report = || -> Value {
        serde_json::from_str(&run(
            root,
            "audit",
            &["--checklist", path.to_str().unwrap(), "--format", "json"],
            None,
            2,
        ))
        .unwrap()
    };
    fs::write(&spec, r#"{"version":1,"requirements":[]}"#).unwrap();
    let added = report();
    fs::write(
        &spec,
        r#"{"version":1,"requirements":[{"id":"A","title":"Echo"}]}"#,
    )
    .unwrap();
    let linked = report();
    assert_eq!(added["requirements"], linked["requirements"]);
    assert_eq!(added["checklist"]["id"], linked["checklist"]["id"]);
    assert_ne!(added["snapshotId"], linked["snapshotId"]);
}
