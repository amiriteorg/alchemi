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
fn tickets() -> String {
    fs::read_to_string(fixture("checklists/tickets.md")).unwrap()
}
fn copy_site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for file in ["index.html", "price.mjs", "checkout.mjs", "style.css"] {
        fs::copy(fixture("audit-browser").join(file), dir.path().join(file)).unwrap();
    }
    dir
}
fn run(root: &Path, op: &str, list: &Path, args: &[&str], live: bool, code: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op)
        .arg(root)
        .arg("--checklist")
        .arg(list)
        .args(args);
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
fn read(text: String) -> Value {
    serde_json::from_str(&text).unwrap()
}

#[test]
fn one_bullet_can_add_table_cases_and_multiple_scenarios_without_replacing_existing_checks() {
    let root = fixture("audit-browser");
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("brief.md");
    let table = "| Module | Export | Args | Expect |\n| --- | --- | --- | --- |\n| price.mjs | total | [4] | 48 |\n";
    let mut brief = tickets().replace("  ```journey", &format!("{table}\n  ```journey"));
    brief.push_str(
        r#"
  ```journey
  Given I open "index.html" on mobile
  When I fill "quantity" with "PRIVATE_\u0031"
  And I press "Enter"
  And I wait for "amount"
  Then "amount" shows "PRIVATE_answer"
  And "calculate" shows "PRIVATE_\"label\""
  ```
"#,
    );
    fs::write(&list, brief).unwrap();
    let draft = read(run(&root, "audit", &list, &["--draft"], false, 0));
    let j = &draft["requirements"][0]["journeys"];
    assert_eq!(j.as_array().unwrap().len(), 3);
    assert_eq!(j[2]["steps"][0]["value"], "PRIVATE_1");
    assert_eq!(j[2]["expect"][1]["text"], "PRIVATE_\"label\"");
    let audit = read(run(&root, "audit", &list, &["--format", "json"], false, 2));
    let r = &audit["requirements"][0];
    assert_eq!(r["cases"].as_array().unwrap().len(), 2);
    assert_eq!(r["journeys"].as_array().unwrap().len(), 5);
    assert_eq!(r["status"], "unverified");
    let e = &audit["checklist"]["entries"][0];
    assert_eq!(e["exampleLines"], json!([7]));
    assert_eq!(e["scenarios"][0]["firstJourney"], 3);
    assert_eq!(e["scenarios"][1]["firstJourney"], 5);
    assert_eq!(e["scenarios"][1]["steps"][2]["action"], "waitFor");
    assert_eq!(e["scenarios"][1]["assertions"][1]["id"], "calculate");
    for fmt in ["html", "text"] {
        run(&root, "audit", &list, &["--format", fmt], false, 2);
    }
    fs::write(&list, "- [x] A promise without examples").unwrap();
    let plain = read(run(&root, "audit", &list, &["--format", "json"], false, 2));
    assert!(plain["checklist"]["entries"][0].get("scenarios").is_none());
}

#[test]
fn reject_ambiguous_partial_and_unbounded_scenarios_without_printing_values() {
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("brief.md");
    let root = fixture("audit-browser");
    for (old, new) in [
        ("index.html", "../index.html"),
        ("index.html", "https://example.invalid/page.html"),
        ("on desktop and mobile", "on tablet"),
        ("Then", "And"),
        ("Then \"amount\" shows \"$36\"", ""),
        ("And I click", "When I click"),
        ("And I click", "And I press"),
        ("When I fill", "When I run"),
        ("When I fill", "And I fill"),
        ("$36\"\n  ```", "$36\""),
        ("$36\"\n  ```", "$36\"\nAnd I click \"a\"\n```"),
        ("$36\"\n  ```", "$36\"\nAnd \"amount\" shows \"x\"\n```"),
        ("\"3\"", "\"PRIVATE_input\" + code()"),
        ("\"3\"", "\"PRIVATE_raw"),
        ("```journey", "```js"),
    ] {
        let text = tickets().replace(old, new);
        assert_ne!(text, tickets());
        fs::write(&list, text).unwrap();
        assert!(run(&root, "audit", &list, &["--draft"], false, 2).is_empty());
    }
    let block = tickets().split_once("  ```journey").unwrap().1.to_owned();
    for text in [
        format!("- A\n{}", format!("```journey{block}").repeat(17)),
        tickets().replace(
            "  Then",
            &format!("{}Then", "And I click \"a\"\n".repeat(15)),
        ),
        tickets().replace(
            "\"$36\"\n  ```",
            &format!(
                "\"$36\"\n{}```",
                (1..9)
                    .map(|i| format!("And \"a{i}\" shows \"x\"\n"))
                    .collect::<String>()
            ),
        ),
    ] {
        fs::write(&list, text).unwrap();
        assert!(run(&root, "audit", &list, &["--draft"], false, 2).is_empty());
    }
}

#[test]
#[ignore = "uses the pinned browser image"]
fn a_standalone_checklist_tests_the_form_and_layout_and_pins_both_during_repair() {
    let site = copy_site();
    let root = site.path();
    let external = tempfile::tempdir().unwrap();
    let list = external.path().join("brief.md");
    fs::write(&list, tickets()).unwrap();
    let a = read(run(root, "audit", &list, &["--format", "json"], true, 1));
    let j = &a["requirements"][0]["journeys"];
    assert_eq!(j[0]["mismatches"], json!(["amount"]));
    assert_eq!(j[1]["overflowPx"], 130);
    assert_eq!(
        a["checklist"]["entries"][0]["scenarios"][0]["assertions"][0]["line"],
        9
    );
    let args = [
        "--snapshot",
        a["snapshotId"].as_str().unwrap(),
        "--format",
        "json",
    ];
    fs::write(&list, tickets().replace("[x]", "[ ]")).unwrap();
    assert!(run(root, "repair", &list, &args, true, 2).is_empty());
    fs::write(&list, tickets()).unwrap();
    let proof = read(run(root, "repair", &list, &args, true, 0));
    assert_eq!(proof["verified"], true);
    let last = proof["attempts"].as_array().unwrap().last().unwrap();
    assert_eq!(
        last["resolved"],
        json!(["TICKETS journey 1", "TICKETS journey 2"])
    );
    for which in ["candidate", "confirmation"] {
        assert_eq!(last[which]["verdict"], "passed");
        assert_eq!(
            last[which]["outcomes"],
            json!({"TICKETS journey 1":"passed","TICKETS journey 2":"passed"})
        );
    }
    for file in ["checkout.mjs", "style.css"] {
        assert_eq!(
            fs::read(root.join(file)).unwrap(),
            fs::read(fixture("audit-browser").join(file)).unwrap()
        );
    }
}

#[test]
#[ignore = "renders the real report in isolated Chromium"]
fn a_stopped_action_leaves_assertions_unrun_and_the_report_can_be_audited_itself() {
    let site = copy_site();
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("brief.md");
    fs::write(
        &list,
        tickets()
            .replace("calculate", "missing")
            .replace("desktop and mobile", "desktop"),
    )
    .unwrap();
    let text = run(site.path(), "audit", &list, &["--format", "text"], true, 1);
    assert!(text.contains("Failed action at line 8 (click)"));
    assert!(!text.contains("Failed assertion"));
    let html = run(site.path(), "audit", &list, &["--format", "html"], true, 1);
    fs::write(dir.path().join("index.html"), html).unwrap();
    fs::write(
        &list,
        r#"- Review the results
```journey
Given I open "index.html" on desktop and mobile
When I click "view-checks-TICKETS"
Then "scenario-line-6" shows "Checklist line 6 / index.html"
```"#,
    )
    .unwrap();
    let results = read(run(
        dir.path(),
        "audit",
        &list,
        &["--format", "json"],
        true,
        0,
    ));
    for j in results["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(j["blockedRequests"], 0);
        assert_eq!(j["overflowPx"], 0);
        assert_eq!(j["accessibility"], json!([]));
    }
}
