use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;
fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/specialists")
}
fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_"));
    }
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if code == 2 {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn citations_link_real_sites_and_skip_controls() {
    let root = sample();
    let result = run(&root, &["inspect", "--guard", "authorize"], 1);
    let rows = result["findings"].as_array().unwrap();
    assert_eq!(rows.len(), 8, "{result}");
    for (pass, source, line, caller, dest, target, definition, site) in [
        (
            "efficiency",
            "app.ts",
            3,
            "list",
            "logic.ts",
            "loadItem",
            1,
            2,
        ),
        (
            "simplification",
            "app.ts",
            6,
            "total",
            "logic.ts",
            "middle",
            7,
            8,
        ),
        (
            "security", "app.ts", 9, "register", "logic.ts", "save", 10, 10,
        ),
        (
            "apple",
            "View.swift",
            3,
            "update",
            "Worker.swift",
            "slowWork",
            3,
            4,
        ),
        (
            "apple",
            "Worker.swift",
            13,
            "refresh",
            "Worker.swift",
            "slowWork",
            3,
            4,
        ),
        (
            "efficiency",
            "prices.py",
            6,
            "load",
            "prices.py",
            "read",
            1,
            2,
        ),
        (
            "simplification",
            "prices.py",
            12,
            "outer",
            "prices.py",
            "middle",
            8,
            9,
        ),
        (
            "security",
            "routes.js",
            2,
            "app.put",
            "routes.js",
            "updateRecord",
            1,
            1,
        ),
    ] {
        let row = rows
            .iter()
            .find(|r| r["pass"] == pass && r["location"]["file"] == source)
            .unwrap();
        assert_eq!(row["location"]["file"], source);
        assert_eq!(row["location"]["startLine"], line);
        assert_eq!(row["location"]["symbol"], caller);
        assert_eq!(
            row["citations"][1],
            json!({"file":dest,"symbol":target,"definitionLine":definition,"line":site})
        );
        assert_eq!(row["layer"], "deterministic");
        assert!(row.get("patch").is_none());
    }
    assert_eq!(result["modelCalls"], 0);
    assert_eq!(
        run(&root, &["inspect", "--focus", "Worker.swift"], 1)["findings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        run(
            &root,
            &["inspect", "--pass", "apple", "--focus", "app.ts"],
            0
        )["findings"],
        json!([])
    );
    run(&root, &["inspect", "--focus", "missing.ts"], 2);
    run(&root, &["inspect", "--pass", "security"], 2);
    run(&root, &["inspect", "--guard", "a()"], 2);
}

#[test]
fn python_loop_and_wrapper_need_unambiguous_evidence() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("prices.py");
    let source = "def read(key):\n    return db.query(key)\ndef load(keys):\n    for key in keys:\n        read(key)\ndef middle(value):\n    return read(value)\ndef outer(value):\n    return middle(value)\n";
    fs::write(&file, source).unwrap();
    let report = run(dir.path(), &["inspect"], 1);
    assert_eq!(report["findings"].as_array().unwrap().len(), 2);
    fs::write(&file, format!("{source}def read(key):\n    return key\n")).unwrap();
    assert_eq!(run(dir.path(), &["inspect"], 0)["findings"], json!([]));
    fs::write(file, "def PRIVATE_BROKEN(").unwrap();
    run(dir.path(), &["inspect"], 2);
}

#[test]
fn arena_requires_all_four_passes() {
    let report = run(&sample(), &["arena", "run", "--specialists"], 0);
    assert_eq!(report["corpus"], "specialists-v1");
    assert_eq!(
        report["corpusId"],
        "257118ae58199ebacd2619eba8c5bb481a20e62e544e0cf50e6dd2321019f620"
    );
    assert_eq!(report["summary"]["matched"], 8);
    assert_eq!(report["summary"]["precision"], 1.0);
    assert_eq!(report["summary"]["recall"], 1.0);
    assert_eq!(report["rules"].as_object().unwrap().len(), 4);
}

#[test]
fn diff_follows_changed_callee_back_to_unchanged_caller() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for file in ["app.ts", "logic.ts", "Worker.swift"] {
        fs::copy(sample().join(file), root.join(file)).unwrap();
    }
    for args in [
        &["init", "-q"][..],
        &["add", "."],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let opts = ["inspect", "--diff", "HEAD", "--guard", "authorize"];
    assert_eq!(run(root, &opts, 0)["scope"], json!([]));
    let dest = root.join("logic.ts");
    fs::write(
        &dest,
        format!("// change\n{}", fs::read_to_string(&dest).unwrap()),
    )
    .unwrap();
    let report = run(root, &opts, 1);
    assert_eq!(report["scope"], json!(["logic.ts"]));
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 3);
    for hit in hits {
        assert_eq!(hit["citations"][0]["file"], "app.ts");
        assert_eq!(hit["citations"][1]["file"], "logic.ts");
    }
    run(
        root,
        &["inspect", "--diff", "HEAD", "--focus", "logic.ts"],
        2,
    );
}

#[test]
fn specialist_uses_the_mapped_source_for_an_emitted_import() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::copy(sample().join("logic.ts"), root.join("src/logic.ts")).unwrap();
    fs::write(root.join("app.mjs"),"import {loadItem} from './dist/logic.js';\nfunction list(ids){for(const id of ids) loadItem(id);}").unwrap();
    let args = ["inspect", "--pass", "efficiency"];
    assert_eq!(run(root, &args, 0)["findings"], json!([]));
    fs::copy(
        sample().join("../build-links/tsconfig.json"),
        root.join("tsconfig.json"),
    )
    .unwrap();
    let report = run(root, &args, 1);
    assert_eq!(
        report["findings"][0]["citations"][1]["file"],
        "src/logic.ts"
    );
}

#[test]
fn awaited_typed_routes_keep_guard_citations() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("routes.ts"),
        concat!(
            "function save() {}\n",
            "await router.post<typeof import('./types')>('/PRIVATE_ROUTE', save);\n",
            "class Api { async register() {\n",
            "  await router.post<typeof import('./types')>('/PRIVATE_ROUTE', save);\n",
            "  await router.post<typeof import('./types')>('/PRIVATE_CONTROL', authorize, save);\n",
            "} }",
        ),
    )
    .unwrap();
    let result = run(dir.path(), &["inspect", "--guard", "authorize"], 1);
    let rows = result["findings"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{result}");
    for (row, line) in rows.iter().zip([2, 4]) {
        assert_eq!(row["location"]["startLine"], line);
        assert_eq!(row["citations"][1]["symbol"], "save");
    }
}

#[test]
fn specialist_requires_an_explicit_workspace_dependency() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::copy(sample().join("logic.ts"), root.join("lib/logic.ts")).unwrap();
    fs::write(
        root.join("lib/package.json"),
        r#"{"name":"@shop/data","exports":{".":"./logic.ts"}}"#,
    )
    .unwrap();
    fs::write(root.join("app.ts"),"import {loadItem} from '@shop/data';\nfunction list(ids){for(const id of ids) loadItem(id);}").unwrap();
    let args = ["inspect", "--pass", "efficiency"];
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["lib"],"dependencies":{"@shop/data":"1.0.0"}}"#,
    )
    .unwrap();
    assert_eq!(run(root, &args, 0)["findings"], json!([]));
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["lib"],"dependencies":{"@shop/data":"workspace:*"}}"#,
    )
    .unwrap();
    let report = run(root, &args, 1);
    assert_eq!(
        report["findings"][0]["citations"][1]["file"],
        "lib/logic.ts"
    );
    assert_eq!(report["modelCalls"], 0);
}

#[test]
fn swift_contextual_identifiers_do_not_hide_an_apple_finding() {
    let dir = tempdir().unwrap();
    let source = include_str!("../../../fixtures/swift-context/Values.swift");
    let file = dir.path().join("Values.swift");
    let body = format!("{source}\n@MainActor\nfunc reload() {{\n    slowWork()\n}}\n");
    fs::write(&file, &body).unwrap();
    fs::write(
        dir.path().join("Worker.swift"),
        "import Foundation\nfunc slowWork() {\n    Thread.sleep(forTimeInterval: 0.1)\n}\n",
    )
    .unwrap();
    let result = run(dir.path(), &["inspect"], 1);
    assert_eq!(result["findings"].as_array().unwrap().len(), 1);
    let issue = &result["findings"][0];
    assert_eq!(issue["pass"], "apple");
    assert_eq!(issue["location"]["startLine"], source.lines().count() + 4);
    assert_eq!(
        issue["citations"][1],
        json!({"file":"Worker.swift","symbol":"slowWork","definitionLine":2,"line":3})
    );
    fs::write(&file, body.replace("as? NSNumber", "as?")).unwrap();
    run(dir.path(), &["inspect"], 2);
}

#[test]
fn xcodegen_apple_review_needs_the_target_source() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("Lib")).unwrap();
    fs::write(
        root.join("Lib/Worker.swift"),
        "import Foundation\nfunc slowWork() { Thread.sleep(forTimeInterval: 0.1) }",
    )
    .unwrap();
    fs::write(
        root.join("ViewTests.swift"),
        "@MainActor\nfunc update() { slowWork() }",
    )
    .unwrap();
    run(root, &["inspect"], 0);
    fs::write(root.join("project.yml"),"name: P\ntargets:\n  UI: {type: bundle.unit-test, platform: macOS, sources: [ViewTests.swift, Lib]}").unwrap();
    let result = run(root, &["inspect"], 1);
    let finding = &result["findings"][0];
    assert_eq!(finding["pass"], "apple");
    assert_eq!(finding["citations"][1]["file"], "Lib/Worker.swift");
}

#[test]
fn swift_static_main_actor_evidence_is_bound_to_the_exact_method() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let worker = root.join("Worker.swift");
    let hot = "enum Slow { static func work() { Thread.sleep(forTimeInterval: 0.1) } }";
    let cold = "enum Quick { static func work() {} }";
    fs::write(&worker, format!("{cold}\n{hot}")).unwrap();
    fs::write(
        root.join("View.swift"),
        "@MainActor\nfunc update() {\n Quick.work()\n Slow.work()\n}",
    )
    .unwrap();
    let report = run(root, &["inspect"], 1);
    let issues = report["findings"].as_array().unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0]["location"]["startLine"], 4);
    assert_eq!(
        issues[0]["citations"][1],
        json!({"file":"Worker.swift","symbol":"Slow.work","definitionLine":2,"line":2})
    );
    fs::write(
        &worker,
        format!("{cold}\n{hot}\nextension Slow {{ static func work(_ i: Int) {{}} }}"),
    )
    .unwrap();
    run(root, &["inspect"], 0);
    // Name and line alone cannot distinguish the two method bodies here.
    fs::write(&worker, format!("{cold}; {hot}")).unwrap();
    fs::write(
        root.join("View.swift"),
        "@MainActor\nfunc update() { Quick.work() }",
    )
    .unwrap();
    run(root, &["inspect"], 0);
}
