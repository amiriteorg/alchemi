mod parts;

use parts::{Repo, command, finish};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{args:?} {err}");
    assert!(
        !err.contains("PRIVATE_") && !String::from_utf8_lossy(&output.stdout).contains("PRIVATE_")
    );
    if code == 2 {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

fn sample(root: &Path) -> Value {
    fs::write(
        root.join("inventory.ts"),
        include_str!("../../../fixtures/rule-compiler/inventory.mjs"),
    )
    .unwrap();
    run(root, &["inspect", "--pass", "efficiency"], 1)
}

fn git(root: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn accepted_sites_compile_to_a_standalone_layer_one_rule() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let review = sample(root);
    let id = review["snapshotId"].as_str().unwrap();
    let rows = review["findings"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let a = rows[0]["id"].as_str().unwrap();
    let b = rows[1]["id"].as_str().unwrap();
    let mut args = vec![
        "rules",
        "compile",
        "--snapshot",
        id,
        "--accept",
        b,
        "--accept",
        a,
    ];
    let rule = run(root, &args, 0);
    assert_eq!(rows[0]["promotableToRule"], true);
    assert!(!root.join(".alchemi").exists());
    assert_eq!(rule["pattern"]["symbol"], "loadStock");
    args.swap(5, 7);
    args.push("--install");
    assert_eq!(run(root, &args, 0), rule);
    run(root, &args, 2);
    assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 2);
    fs::remove_file(root.join("inventory.ts")).unwrap();
    fs::write(root.join("baseline.test.js"), "const baseline = 1;").unwrap();
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "rules",
        ],
    );
    let repeat = include_str!("../../../fixtures/rule-compiler/repeat.ts.txt");
    fs::write(root.join("repeat.ts"), repeat).unwrap();
    assert_eq!(run(root, &["inspect"], 0)["findings"], json!([]));
    let found = run(root, &["scan", "--diff", "HEAD"], 1);
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["ruleId"], rule["id"]);
    assert_eq!(found[0]["layer"], "deterministic");
    assert_eq!(found[0]["location"]["startLine"], 2);
    let sarif = run(
        root,
        &[
            "scan",
            "--format",
            "sarif",
            "--include-source-hashes",
            "--report-version",
            "2",
        ],
        1,
    );
    let result = &sarif["runs"][0]["results"][0];
    assert_eq!(result["partialFingerprints"]["alchemi/v1"], found[0]["id"]);
    assert_eq!(result["properties"]["category"], "efficiency");
    fs::write(root.join("repeat.ts"), format!("// moved\n{repeat}")).unwrap();
    assert_eq!(run(root, &["scan"], 1)[0]["id"], found[0]["id"]);
    let file = root
        .join(".alchemi/rules")
        .join(format!("{}.json", rule["id"].as_str().unwrap()));
    let mut changed = rule.clone();
    changed["tests"]["negative"] = json!("PRIVATE_untrusted");
    fs::write(&file, changed.to_string()).unwrap();
    run(root, &["rules", "test"], 2);
    run(root, &["scan"], 2);
    fs::remove_file(file).unwrap();
    assert_eq!(run(root, &["scan"], 0), json!([]));

    // Removing policy in a candidate must not turn a repeat into a clean PR.
    let live = run(root, &["review", "--format", "json"], 1);
    assert_eq!(
        live["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
            .count(),
        1
    );
    let head = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8(head.stdout).unwrap();
    let replay = run(root, &["inventory", "--head", head.trim(), "--working"], 1);
    assert!(
        replay["working"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
    );
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "repeat without rules",
        ],
    );
    let out = tempfile::tempdir().unwrap();
    let bundle = out.path().join("ci");
    let status = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(["ci", "--base", "HEAD~1", "--head", "HEAD", "--output"])
        .arg(&bundle)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    let report: Value =
        serde_json::from_slice(&fs::read(bundle.join("review.json")).unwrap()).unwrap();
    assert_eq!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
            .count(),
        1
    );
    assert_eq!(report["behavior"], "unverified");
}

#[test]
fn stale_duplicate_mixed_or_unknown_confirmations_never_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("other.ts"),
        "function lookup(x){return fetch(x)} function visit(xs){for(const x of xs) lookup(x)}",
    )
    .unwrap();
    let review = sample(root);
    let id = review["snapshotId"].as_str().unwrap();
    let rows = review["findings"].as_array().unwrap();
    let a = rows[0]["id"].as_str().unwrap();
    let b = rows[1]["id"].as_str().unwrap();
    let c = rows[2]["id"].as_str().unwrap();
    let base = [
        "rules",
        "compile",
        "--install",
        "--snapshot",
        id,
        "--accept",
        a,
    ];
    for tail in [
        vec![],
        vec!["--accept", a],
        vec!["--accept", c],
        vec!["--accept", &"0".repeat(64)],
        vec!["--postmortem", "../bad"],
    ] {
        run(root, &[base.as_slice(), &tail].concat(), 2);
    }
    fs::write(root.join("other.ts"), "// changed").unwrap();
    run(root, &[base.as_slice(), &["--accept", b]].concat(), 2);
    assert!(!root.join(".alchemi").exists());
}

#[test]
fn incident_rules_generalize_to_new_owners_and_keep_counterexamples_clean() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/specialists");
    for (file, pass, symbol, repeat, control) in [
        (
            "prices.py",
            "simplification",
            "middle",
            "def later(x):\n    return middle(x)\n",
            "def later(x):\n    return middle(x + 1)\n",
        ),
        (
            "prices.py",
            "efficiency",
            "read",
            "def later(xs):\n    for x in xs:\n        read(x)\n",
            "def later(x):\n    read(x)\n",
        ),
        (
            "Worker.swift",
            "apple",
            "slowWork",
            "@MainActor\nfunc later() { slowWork() }\n",
            "func later() { slowWork() }\n@MainActor\nfunc other() { Service.slowWork() }\n",
        ),
        (
            "routes.js",
            "security",
            "updateRecord",
            "router.post('/PRIVATE_RECORD', updateRecord);",
            "router.post('/PRIVATE_RECORD', authorize, updateRecord);",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join(file);
        fs::copy(sample.join(file), &path).unwrap();
        let guard = if pass == "security" {
            vec!["--guard", "authorize"]
        } else {
            vec![]
        };
        let report = run(
            root,
            &[&["inspect", "--pass", pass][..], &guard].concat(),
            1,
        );
        let id = report["findings"][0]["id"].as_str().unwrap();
        let snapshot = report["snapshotId"].as_str().unwrap();
        if pass == "security" {
            run(
                root,
                &[
                    "rules",
                    "compile",
                    "--snapshot",
                    snapshot,
                    "--accept",
                    id,
                    "--postmortem",
                    "INC-42",
                    "--guard",
                    "different",
                ],
                2,
            );
        }
        let rule = run(
            root,
            &[
                &[
                    "rules",
                    "compile",
                    "--install",
                    "--snapshot",
                    snapshot,
                    "--accept",
                    id,
                    "--postmortem",
                    "INC-42",
                ][..],
                &guard,
            ]
            .concat(),
            0,
        );
        assert_eq!(rule["pattern"]["symbol"], symbol);
        fs::write(&path, control).unwrap();
        git(root, &["init", "-q"]);
        git(root, &["add", "."]);
        git(
            root,
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-qm",
                "control",
            ],
        );
        fs::write(&path, repeat).unwrap();
        let change = run(root, &["review", "--format", "json"], 1);
        assert!(
            change["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["rule"] == rule["id"]),
            "{change}"
        );
        let found = run(root, &["scan", "--report-version", "2"], 1);
        assert_eq!(found["findings"][0]["ruleId"], rule["id"]);
        fs::write(&path, control).unwrap();
        assert_eq!(run(root, &["scan"], 0), json!([]));
    }
}

#[cfg(unix)]
#[test]
fn installation_and_scan_reject_symlinked_directories() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let outside = tempfile::tempdir().unwrap();
    let inspect = sample(root);
    symlink(outside.path(), root.join(".alchemi")).unwrap();
    run(
        root,
        &[
            "rules",
            "compile",
            "--install",
            "--accept",
            inspect["findings"][0]["id"].as_str().unwrap(),
            "--snapshot",
            inspect["snapshotId"].as_str().unwrap(),
            "--postmortem",
            "INC-2",
        ],
        2,
    );
    run(root, &["scan"], 2);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn swift_static_rules_preserve_the_owner_and_leave_existing_direct_rules_narrow() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("View.swift");
    let source = "enum Slow { static func work() { Thread.sleep(forTimeInterval: 1) } }\n@MainActor\nfunc reload() { Slow.work() }";
    fs::write(&file, source).unwrap();
    let report = run(root, &["inspect"], 1);
    let issue = &report["findings"][0];
    assert_eq!(issue["promotableToRule"], true);
    let rule = run(
        root,
        &[
            "rules",
            "compile",
            "--snapshot",
            report["snapshotId"].as_str().unwrap(),
            "--accept",
            issue["id"].as_str().unwrap(),
            "--postmortem",
            "INC-56",
            "--install",
        ],
        0,
    );
    assert_eq!(
        rule["pattern"],
        json!({"language":"swift","shape":"main-actor-static-call","symbol":"Slow.work"})
    );
    assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 2);
    for code in [
        "@MainActor\nfunc view() { Quick.work() }",
        "@MainActor\nfunc view() { work() }",
        "func view() { Slow.work() }",
        "@MainActor\nfunc view(_ Slow: Other) { Slow.work() }",
    ] {
        fs::write(&file, code).unwrap();
        assert_eq!(run(root, &["scan"], 0), json!([]));
    }
    fs::write(&file, "@MainActor\nfunc view() { Slow.work() }").unwrap();
    assert_eq!(run(root, &["scan"], 1)[0]["ruleId"], rule["id"]);
}

/// Make the only finding of an inspection a local rule.
fn install(root: &Path) -> Value {
    let report = run(root, &["inspect"], 1);
    let args = ["rules", "compile", "--install", "--postmortem", "INC-1"];
    let snapshot = ["--snapshot", report["snapshotId"].as_str().unwrap()];
    let accept = ["--accept", report["findings"][0]["id"].as_str().unwrap()];
    run(root, &[&args[..], &snapshot, &accept].concat(), 0)
}

#[test]
fn a_file_that_does_not_parse_is_a_finding_next_to_those_of_local_rules() {
    let web = include_str!("../../../fixtures/rule-compiler/inventory.mjs");
    // An ordinary finding in a file does not keep the local rules from it.
    let loops = include_str!("../../../fixtures/rule-compiler/repeat.ts.txt");
    let loops = format!("{loops}debugger;\n");
    let slow = "enum Slow { static func work() { Thread.sleep(forTimeInterval: 1) } }\n@MainActor\nfunc reload() { Slow.work() }\n";
    let repeat = "@MainActor\nfunc view() { Slow.work() }\n";
    for (kind, seen, again) in [("ts", web, &*loops), ("swift", slow, repeat)] {
        let [first, old, new, repeated] =
            ["seen", "old", "new", "repeat"].map(|stem| format!("{stem}.{kind}"));
        let repo = Repo::new(&[(&first, seen), ("a.test.ts", "test('a', () => {});\n")]);
        let rule = install(repo.path());
        // Neither rule reads Rust or a manifest.
        let rust = ("old.rs", "fn main() { let x = ; }\n");
        repo.commit(&[(&first, ""), rust, ("package.json", "{")]);
        assert_eq!(run(repo.path(), &["scan"], 0), json!([]), "{kind}");
        let broken = "func class = {\n";
        let base = repo.commit(&[(&old, broken)]);
        repo.commit(&[(&new, broken), (&repeated, again)]);
        let mut review = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        review.args(["review", "--format", "json", "--head", "HEAD", "--base"]);
        review.arg(&base);
        let (code, review, _) = finish(review, None);
        assert_eq!(code, 2);
        let review: Value = serde_json::from_str(&review).unwrap();
        assert_eq!(review["unparsed"], json!([new, "old.rs", old]));
        let decision = repo.gate(&["--base", &base]);
        for list in [&review["findings"], &decision["tasks"]] {
            let list = list.as_array().unwrap().iter();
            let places = list
                .filter(|f| f["rule"] == rule["id"] || f["rule"] == "syntax.parse")
                .map(|f| json!([f["rule"], f["file"], f["line"]]));
            assert_eq!(
                places.collect::<Vec<_>>(),
                [
                    json!(["syntax.parse", new, 1]),
                    json!([rule["id"], repeated, 2])
                ]
            );
        }
    }
}
