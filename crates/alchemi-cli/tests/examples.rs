use serde_json::{Value, json};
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

const NODE: Option<&str> = Some("ALCHEMI_SANDBOX_IMAGE");
const PYTHON: Option<&str> = Some("ALCHEMI_PYTHON_IMAGE");

fn report(root: &Path, docs: &Path, runtime: Option<&str>, exit: i32) -> Value {
    let output = run(
        root,
        "audit",
        &["--examples", docs.to_str().unwrap(), "--format", "json"],
        runtime,
        exit,
    );
    assert!(!output.contains("PRIVATE_"));
    serde_json::from_str(&output).unwrap()
}

#[test]
fn no_json_needed_and_existing_drafts_are_unchanged() {
    let root = fixture("documented-pricing");
    let docs = root.join("README.md");
    let old: Value = serde_json::from_str(&run(&root, "audit", &["--draft"], None, 0)).unwrap();
    assert_eq!(old["requirements"], json!([]));
    let path = docs.to_str().unwrap();
    let draft = run(&root, "audit", &["--examples", path, "--draft"], None, 0);
    let parsed: Value = serde_json::from_str(&draft).unwrap();
    assert_eq!(
        parsed["requirements"][0]["cases"][1],
        json!({"module":"src/price.mjs","export":"price","args":[10],"expect":40})
    );
    let preview = report(&root, &docs, None, 2);
    assert_eq!(preview["contract"], "examples");
    assert_eq!(
        preview["examples"]["entries"][0]["exampleLines"],
        json!([9, 10, 11])
    );
    assert_eq!(preview["summary"]["unverified"], 1);
    assert_eq!(preview["requirements"][0]["cases"][1]["samples"], 0);
    let text = run(&root, "audit", &["--examples", path], None, 2);
    assert!(text.contains("documentation line 10"));
    let tmp = tempfile::tempdir().unwrap();
    let spec = tmp.path().join("cases.json");
    fs::write(&spec, draft).unwrap();
    let converted: Value = serde_json::from_str(&run(
        &root,
        "audit",
        &["--spec", spec.to_str().unwrap(), "--format", "json"],
        None,
        2,
    ))
    .unwrap();
    assert_eq!(preview["requirements"], converted["requirements"]);
    assert_ne!(preview["snapshotId"], converted["snapshotId"]);
    assert!(converted.get("examples").is_none());
}

#[test]
fn unsupported_blocks_keep_their_own_unverified_requirements() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("README.md");
    let text = "PRIVATE_TITLE\n~~~js\nimport {f} from './a.js'\nf(1) // => 2\n~~~\n~~~js\nimport {f} from './a.js'\nf(1) // => 2\nf(PRIVATE_EXPRESSION) // => 0\n~~~";
    fs::write(&path, text).unwrap();
    let a = report(root, &path, None, 2);
    assert_eq!(
        a["examples"]["entries"][1],
        json!({"line":6,"requirementId":"DOC-L6","exampleLines":[],"unsupportedLine":9})
    );
    assert_eq!(a["requirements"][1]["cases"], json!([]));
    fs::write(&path, text.replace("PRIVATE_TITLE", "PRIVATE_EDIT")).unwrap();
    let b = report(root, &path, None, 2);
    assert_ne!(a["snapshotId"], b["snapshotId"]);
    assert_eq!(a["requirements"], b["requirements"]);
    fs::write(
        root.join("alchemi.audit.json"),
        r#"{"version":1,"requirements":[{"id":"DOC-L2","title":"Collision"}]}"#,
    )
    .unwrap();
    assert!(
        run(
            root,
            "audit",
            &["--examples", path.to_str().unwrap()],
            None,
            2
        )
        .is_empty()
    );
}

#[test]
fn documents_cannot_override_a_runtime_or_become_runtime_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let document = root.join("README.md");
    let js = "~~~js\nimport { f } from './a.js'\nf(0) // => 0\n~~~\n";
    for input in [
        "plain text",
        "~~~python",
        &format!("{js}~~~py\nfrom m import f\nassert f(0)==0\n~~~"),
        &js.repeat(33),
    ] {
        fs::write(&document, input).unwrap();
        assert!(
            run(
                root,
                "audit",
                &["--examples", document.to_str().unwrap()],
                None,
                2
            )
            .is_empty()
        );
    }
    let file = root.join("bad.mjs");
    fs::write(&file, js).unwrap();
    assert!(
        run(
            root,
            "audit",
            &["--examples", file.to_str().unwrap()],
            None,
            2
        )
        .is_empty()
    );
    fs::write(&document, js).unwrap();
    assert!(
        run(
            &fixture("python-library"),
            "audit",
            &["--examples", document.to_str().unwrap()],
            None,
            2
        )
        .is_empty()
    );
    let root = fixture("audit-store");
    let checklist = fixture("checklists/shipping.md");
    let report: Value = serde_json::from_str(&run(
        &root,
        "audit",
        &[
            "--checklist",
            checklist.to_str().unwrap(),
            "--examples",
            document.to_str().unwrap(),
            "--format",
            "json",
        ],
        None,
        2,
    ))
    .unwrap();
    assert_eq!(report["requirements"].as_array().unwrap().len(), 3);
    assert_eq!(
        report["checklist"]["entries"][1]["exampleLines"],
        json!([10])
    );
    assert_eq!(report["examples"]["entries"][0]["exampleLines"], json!([3]));
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_readme_catches_a_missed_threshold_and_binds_the_repair() {
    let root = fixture("documented-pricing");
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("published.md");
    fs::copy(root.join("README.md"), &docs).unwrap();
    let result = report(&root, &docs, NODE, 1);
    assert_eq!(result["checks"][0]["status"], "passed");
    assert_eq!(result["issues"][0]["rule"], "testing.missed-case");
    let cases = &result["requirements"][0]["cases"];
    assert_eq!(cases[0]["status"], "passed");
    assert_eq!(cases[1]["status"], "failed");
    assert_eq!(cases[2]["status"], "passed");
    assert!(cases[1]["evidence"].as_str().unwrap().contains("line 10"));
    assert!(!result.to_string().contains("Expected 40"));
    let flags = [
        "--examples",
        docs.to_str().unwrap(),
        "--snapshot",
        result["snapshotId"].as_str().unwrap(),
        "--format",
        "json",
    ];
    let proof: Value = serde_json::from_str(&run(&root, "repair", &flags, NODE, 0)).unwrap();
    assert_eq!(proof["verified"], true);
    assert_eq!(proof["attempts"][0]["resolved"], json!(["DOC-L6 case 2"]));
    assert!(
        fs::read_to_string(root.join("src/price.mjs"))
            .unwrap()
            .contains("members > 10")
    );
    let original = fs::read_to_string(&docs).unwrap();
    fs::write(&docs, format!("{original}\n")).unwrap();
    for op in ["repair", "challenge"] {
        assert!(run(&root, op, &flags, NODE, 2).is_empty());
    }
}

#[test]
#[ignore = "uses the pinned Python image"]
fn python_prompts_are_additive_and_unsupported_blocks_prevent_a_pass() {
    let root = fixture("python-library");
    let docs = root.join("README.md");
    let result = report(&root, &docs, PYTHON, 0);
    assert_eq!(result["checks"][0]["suite"]["passed"], 2);
    assert_eq!(result["requirements"][0]["id"], "LOAN");
    assert_eq!(result["requirements"][1]["cases"][1]["status"], "passed");
    let tmp = tempfile::tempdir().unwrap();
    let original = fs::read_to_string(&docs).unwrap();
    let extra = tmp.path().join("examples.md");
    fs::write(&extra,format!("{original}\n~~~python\nfrom library.checkout import quote\nassert quote(7) == {{'fee':0}}\nprint('PRIVATE_TEXT')\n~~~")).unwrap();
    let result = report(&root, &extra, PYTHON, 2);
    assert_eq!(result["summary"]["passed"], 2);
    assert_eq!(result["summary"]["unverified"], 1);
    assert_eq!(result["requirements"][2]["cases"], json!([]));
    let inferred = report(tmp.path(), &extra, None, 2);
    assert_eq!(inferred["runtime"], "python");
}

#[test]
#[ignore = "uses the pinned Node image with native TypeScript support"]
fn typescript_calls_match_nested_literals_and_do_not_receive_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Returning a different value when the Markdown file exists verifies the snapshot boundary.
    fs::write(
        root.join("echo.mts"),
        r#"import { existsSync } from 'node:fs';
export function echo(input: string[]) {
  return existsSync("README.md") ? null : { values: input };
}
"#,
    )
    .unwrap();
    let docs = root.join("README.md");
    fs::write(
        &docs,
        r#"~~~typescript
import assert from "node:assert/strict";
import { echo } from "./echo.mts";
assert.deepStrictEqual(echo(["PRIVATE_INPUT"]), {"values":["PRIVATE_INPUT"]});
~~~
"#,
    )
    .unwrap();
    let result = report(root, &docs, NODE, 0);
    assert_eq!(result["requirements"][0]["cases"][0]["samples"], 1);
    assert_eq!(result["examples"]["entries"][0]["exampleLines"], json!([4]));
}
