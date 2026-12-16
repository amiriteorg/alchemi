use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], ok: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let out = command
        .arg("test-plan")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(if ok { 0 } else { 2 }),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if !ok {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_"));
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["version"], 1);
    assert_eq!(data["behavior"], "unverified");
    if args.contains(&"--target") {
        assert_eq!(data["kind"], "changedTestPlan");
        for side in ["before", "after"] {
            assert_eq!(data[side]["snapshotId"].as_str().unwrap().len(), 64);
            assert_eq!(data[side]["behavior"], "unverified");
        }
    } else {
        assert_eq!(data["snapshotId"].as_str().unwrap().len(), 64);
    }
    data
}

#[test]
fn group_nearest_paths_and_account_for_every_requested_file() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for (name, body) in [
        ("price.ts", "import './api';"),
        ("api.ts", "import './price';"),
        ("order details.ts", "export const total = 4;"),
        ("orphan.ts", "export const x = 1;"),
        ("a.test.ts", "import './api';"),
        (
            "b.test.ts",
            "import './api';\nimport './order details';\nimport type {X} from './orphan';\nthrow Error('PRIVATE_BODY');",
        ),
        ("c.test.ts", "export {};"),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let args = [
        "--focus=price.ts",
        "--focus=order details.ts",
        "--focus=api.ts",
        "--focus=orphan.ts",
        "--focus=c.test.ts",
    ];
    let result = run(root, &args, true);
    let mut reversed = args;
    reversed.reverse();
    assert_eq!(result, run(root, &reversed, true));
    assert_eq!(result["unlinked"], json!(["orphan.ts"]));
    assert_eq!(
        result["tests"],
        json!([
            {"test":"b.test.ts","requested":false,"paths":[
                {"focus":"api.ts","steps":[{"file":"b.test.ts","line":1,"target":"api.ts","kind":"import"}]},
                {"focus":"order details.ts","steps":[{"file":"b.test.ts","line":2,"target":"order details.ts","kind":"import"}]},
                {"focus":"price.ts","steps":[{"file":"b.test.ts","line":1,"target":"api.ts","kind":"import"},{"file":"api.ts","line":1,"target":"price.ts","kind":"import"}]}
            ]},
            {"test":"c.test.ts","requested":true,"paths":[]}
        ])
    );
    let preferred = run(
        root,
        &[
            "--focus=a.test.ts",
            "--focus=api.ts",
            "--focus=order details.ts",
        ],
        true,
    );
    assert_eq!(preferred["tests"][0]["test"], "a.test.ts");
    assert_eq!(preferred["tests"][0]["requested"], true);
    assert_eq!(preferred["tests"][0]["paths"][0]["focus"], "api.ts");
    fs::write(root.join("a.test.ts"), "import './price';").unwrap();
    let direct = run(root, &args, true);
    assert_ne!(direct["snapshotId"], result["snapshotId"]);
    assert_eq!(direct["tests"][1]["test"], "a.test.ts");
    assert_eq!(
        direct["tests"][1]["paths"][0]["steps"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        run(root, &["--focus=c.test.ts"], true)["tests"][0]["requested"],
        true
    );
}

#[test]
fn commit_scope_rejects_bad_requests_and_never_uses_local_edits() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| local_git(root, args);
    fs::write(root.join("lib.py"), "v=2").unwrap();
    fs::write(root.join("test_lib.py"), "import lib").unwrap();
    fs::write(root.join("pyproject.toml"), "").unwrap();
    fs::write(root.join("only.d.ts"), "export {};").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    let sha = git(&["rev-parse", "HEAD"]);
    fs::write(root.join("test_lib.py"), "def invalid(").unwrap();
    let pinned = run(root, &["--head", "HEAD", "--focus=lib.py"], true);
    assert_eq!(pinned["headCommit"], sha);
    assert_eq!(pinned["tests"][0]["test"], "test_lib.py");
    run(root, &["--focus=lib.py"], false);
    fs::write(root.join("test_lib.py"), "").unwrap();
    assert_eq!(
        run(root, &["--focus=lib.py"], true)["unlinked"],
        json!(["lib.py"])
    );
    for args in [
        vec![],
        vec!["--focus=lib.py", "--focus=lib.py"],
        vec!["--focus=lib.py", "--focus=gone.py"],
        vec!["--focus=../lib.py"],
        vec!["--focus=pyproject.toml"],
        vec!["--focus=only.d.ts"],
        vec!["--head=missing", "--focus=lib.py"],
    ] {
        run(root, &args, false);
    }
}

#[test]
fn accounts_for_more_than_fifty_files_and_rejects_overflow() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut args = vec![];
    for n in 0..257 {
        let path = format!("f{n}.js");
        fs::write(root.join(&path), "export {};").unwrap();
        args.push(format!("--focus={path}"));
    }
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    assert_eq!(
        run(root, &args[..256], true)["unlinked"]
            .as_array()
            .unwrap()
            .len(),
        256
    );
    run(root, &args, false);
}

#[test]
fn rejects_partial_plans_when_paths_or_the_output_are_too_large() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("start.test.js"), "import './f0.js';").unwrap();
    for i in 0..=256 {
        fs::write(
            root.join(format!("f{i}.js")),
            format!("import './f{}.js';", i + 1),
        )
        .unwrap();
    }
    let report = run(root, &["--focus=f255.js"], true);
    assert_eq!(
        report["tests"][0]["paths"][0]["steps"]
            .as_array()
            .unwrap()
            .len(),
        256
    );
    run(root, &["--focus=f0.js", "--focus=f256.js"], false);
    let args: Vec<_> = (0..256).map(|i| format!("--focus=f{i}.js")).collect();
    run(
        root,
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        false,
    );
}

fn local_git(root: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd.current_dir(root).args(args).output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(root: &Path) -> String {
    local_git(root, &["add", "-A"]);
    local_git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture",
        ],
    );
    local_git(root, &["rev-parse", "HEAD"])
}

#[test]
fn comparison_replays_the_merge_base_with_native_links_and_deleted_tests() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    local_git(root, &["init", "-q"]);
    let scale = include_str!("../../../fixtures/swift-products/Scale.swift");
    let tests = include_str!("../../../fixtures/swift-products/ScaleTests.swift");
    fs::write(root.join("Scale.swift"), scale).unwrap();
    fs::write(root.join("ScaleTests.swift"), tests).unwrap();
    fs::write(root.join("lib.py"), "v=1").unwrap();
    fs::write(root.join("test_lib.py"), "import lib").unwrap();
    let base = commit(root);
    fs::write(root.join("target_only.py"), "def broken(").unwrap();
    let target = commit(root);
    local_git(root, &["checkout", "--detach", &base]);
    fs::write(
        root.join("Scale.swift"),
        format!("// PRIVATE_CHANGE\n{scale}"),
    )
    .unwrap();
    fs::write(root.join("lib.py"), "v=2").unwrap();
    fs::remove_file(root.join("test_lib.py")).unwrap();
    fs::write(root.join("test_new.py"), "def test_new(): pass").unwrap();
    fs::write(root.join("pyproject.toml"), "").unwrap();
    fs::write(root.join("only.d.ts"), "export {};").unwrap();
    let head = commit(root);
    fs::write(root.join("Scale.swift"), "func broken(").unwrap();
    let args = ["--target", &target, "--head", "HEAD"];
    let result = run(root, &args, true);
    assert_eq!(result["headCommit"], head);
    assert_eq!(result["targetCommit"], target);
    assert_eq!(result["baseCommit"], base);
    assert_eq!(
        result["changes"],
        json!([
            {"file":"Scale.swift","kind":"modified","traceable":true},
            {"file":"lib.py","kind":"modified","traceable":true},
            {"file":"only.d.ts","kind":"added","traceable":false},
            {"file":"pyproject.toml","kind":"added","traceable":false},
            {"file":"test_lib.py","kind":"removed","traceable":true},
            {"file":"test_new.py","kind":"added","traceable":true}
        ])
    );
    for (side, id, test) in [
        ("before", &base, "test_lib.py"),
        ("after", &head, "test_new.py"),
    ] {
        let manual = run(
            root,
            &[
                "--head",
                id,
                "--focus",
                "Scale.swift",
                "--focus",
                "lib.py",
                "--focus",
                test,
            ],
            true,
        );
        assert_eq!(result[side], manual);
        assert_eq!(
            manual["tests"][0]["paths"][0]["steps"][0]["kind"],
            "swiftCall"
        );
    }
    assert_eq!(result["before"]["unlinked"], json!([]));
    assert_eq!(result["after"]["unlinked"], json!(["lib.py"]));
    assert_eq!(result["before"]["tests"][1]["requested"], true);
    assert_eq!(result["after"]["tests"][1]["requested"], true);
    run(root, &["--target", &target], false);
    run(
        root,
        &["--target", &target, "--head", &head, "--focus=lib.py"],
        false,
    );
    run(root, &["--target", &head, "--head", &base], false);
    run(root, &["--target", "gone", "--head", &head], false);
    commit(root);
    run(root, &args, false);
    fs::write(root.join("Scale.swift"), scale).unwrap();
    let broken = local_git(root, &["rev-parse", "HEAD"]);
    commit(root);
    run(root, &["--target", &broken, "--head", "HEAD"], false);
}

#[test]
fn comparison_keeps_empty_sides_and_rejects_excess_changes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    local_git(root, &["init", "-q"]);
    fs::write(root.join("README.md"), "v1").unwrap();
    let base = commit(root);
    fs::write(root.join("README.md"), "v2").unwrap();
    commit(root);
    let args = ["--target", &base, "--head", "HEAD"];
    let empty = run(root, &args, true);
    assert_eq!(empty["changes"], json!([]));
    assert_eq!(empty["before"]["tests"], json!([]));
    assert_eq!(empty["after"]["unlinked"], json!([]));
    for n in 0..256 {
        fs::write(root.join(format!("file{n}.js")), "export {};").unwrap();
    }
    commit(root);
    assert_eq!(
        run(root, &args, true)["after"]["unlinked"]
            .as_array()
            .unwrap()
            .len(),
        256
    );
    fs::write(root.join("extra.js"), "export {};").unwrap();
    commit(root);
    run(root, &args, false);
}

fn inventory(root: &Path, head: &str, directory: Option<&str>, ok: bool) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.arg("test-inventory").arg(root).args(["--head", head]);
    if let Some(dir) = directory {
        cmd.args(["--directory", dir]);
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(if ok { 0 } else { 2 }),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_"));
    if !ok {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn inventory_keeps_committed_scope_and_never_imports_test_modules() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    local_git(root, &["init", "-q"]);
    for path in [
        "test.py",
        "tests/test_api.py",
        "tests/nested/db_test.py",
        "tests/__init__.py",
        "tests/conftest.py",
        "tests/helper.py",
        "tests/nested/.local/test_hidden.py",
        "tests/.hidden_test.py",
        "tests2/testSample.py",
        "tests/test_ui.js",
        "src/app.py",
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), "print('PRIVATE_source')").unwrap();
    }
    let head = commit(root);
    let id = run(
        root,
        &["--head", &head, "--focus", "tests/test_api.py"],
        true,
    );
    fs::remove_file(root.join("tests/test_api.py")).unwrap();
    fs::write(root.join("tests/test_dirty.py"), "").unwrap();
    let all = inventory(root, "HEAD", None, true);
    assert_eq!(
        all,
        json!({"version":1,"kind":"pythonTestInventory","snapshotId":id["snapshotId"],
        "headCommit":head,"behavior":"unverified","directory":null,"total":4,
        "tests":["test.py","tests/nested/db_test.py","tests/test_api.py","tests2/testSample.py"]})
    );
    let tests = inventory(root, &head, Some("tests"), true);
    assert_eq!(tests["directory"], "tests");
    assert_eq!(tests["snapshotId"], all["snapshotId"]);
    assert_eq!(
        tests["tests"],
        json!(["tests/nested/db_test.py", "tests/test_api.py"])
    );
    assert_eq!(inventory(root, &head, Some("src"), true)["total"], 0);
    for invalid in [
        "",
        "../tests",
        "/tests",
        "tests/",
        "tests/nested/.local",
        "missing",
        "tests/test_api.py",
    ] {
        inventory(root, &head, Some(invalid), false);
    }
    inventory(root, "--help", None, false);
    inventory(root, "missing", None, false);
}

#[test]
fn inventory_rejects_oversize_sets_without_emitting_a_partial_list() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    local_git(root, &["init", "-q"]);
    for group in ["first", "second"] {
        fs::create_dir(root.join(group)).unwrap();
        for n in 0..1200 {
            fs::write(
                root.join(format!("{group}/test_{}_{n}.py", "a".repeat(215))),
                "",
            )
            .unwrap();
        }
    }
    let head = commit(root);
    inventory(root, &head, None, false);
    assert_eq!(inventory(root, &head, Some("first"), true)["total"], 1200);
}
