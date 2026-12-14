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
    assert_eq!(data["snapshotId"].as_str().unwrap().len(), 64);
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
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(root).args(args).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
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
