use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], code: i32) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("scan")
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .current_dir(root)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn scan(root: &Path, args: &[&str], code: i32) -> Value {
    serde_json::from_slice(&run(root, args, code).stdout).unwrap()
}

#[test]
fn three_projects_match_exactly_and_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for (project, file, rule, line) in [
        (
            "checkout",
            "checkout.test.js",
            "alchemi.quality.focused-test",
            1,
        ),
        ("profile", "avatar.tsx", "alchemi.accessibility.img-alt", 3),
        ("math", "sum.ts", "alchemi.quality.debugger", 3),
    ] {
        let path = root.join(project);
        let report = scan(&path, &["--format", "json"], 1);
        assert_eq!(report.as_array().unwrap().len(), 1);
        let f = &report[0];
        assert_eq!(f["ruleId"], rule);
        assert_eq!(f["location"]["file"], file);
        assert_eq!(f["location"]["startLine"], line);
        assert_eq!(f["layer"], "deterministic");
        assert!(f.get("patch").is_none());
        assert_eq!(report, scan(&path, &[], 1));
        let sarif = scan(&path, &["--format", "sarif"], 1);
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["runs"][0]["results"][0]["partialFingerprints"]["alchemi/v1"],
            f["id"]
        );
    }
}

#[test]
fn clean_examples_and_ignored_paths() {
    let root = tempdir().unwrap();
    let dir = root.path();
    fs::write(
        dir.join("app.jsx"),
        r#"const text="debugger;"; /* test.only() */
        const img=<img {...props} />; const icon=<Icon/>; const label=<img alt="Logo"/>;"#,
    )
    .unwrap();
    fs::create_dir(dir.join("node_modules")).unwrap();
    fs::write(dir.join("node_modules/lib.js"), "debugger;").unwrap();
    fs::write(dir.join(".gitignore"), "build.js\n").unwrap();
    fs::write(dir.join("build.js"), "debugger;").unwrap();
    assert_eq!(scan(dir, &[], 0), serde_json::json!([]));
}

#[test]
fn fingerprints_survive_edits_and_distinguish_duplicates() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("two #1.js");
    fs::write(&file, "debugger; debugger;").unwrap();
    let a = scan(dir.path(), &[], 1);
    assert_eq!(a.as_array().unwrap().len(), 2);
    assert_ne!(a[0]["id"], a[1]["id"]);
    fs::write(file, "// comment\n\ndebugger;\n debugger;").unwrap();
    let b = scan(dir.path(), &[], 1);
    for i in 0..2 {
        assert_eq!(a[i]["id"], b[i]["id"]);
    }
    let report = scan(dir.path(), &["--format", "sarif"], 1);
    assert_eq!(
        report["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "two%20%231.js"
    );
}

#[test]
fn config_and_parse_errors_are_explicit() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("file.js"), "debugger;").unwrap();
    let cfg = root.join(".alchemi.toml");
    fs::write(&cfg, "disabled_rules = ['alchemi.quality.debugger']").unwrap();
    assert_eq!(scan(root, &[], 0), serde_json::json!([]));
    for config in [
        "disbled_rules = []",
        "disabled_rules = ['typo']",
        "invalid = ",
    ] {
        fs::write(&cfg, config).unwrap();
        assert!(run(root, &[], 2).stdout.is_empty());
    }
    fs::remove_file(cfg).unwrap();
    fs::write(root.join("bad.ts"), "const = ;").unwrap();
    assert!(run(root, &[], 2).stdout.is_empty());
}

#[test]
fn diff_includes_staged_unstaged_and_new_files() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .env_remove("GIT_COMMON_DIR")
                .env_remove("GIT_OBJECT_DIRECTORY")
                .current_dir(root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["init", "-q"]);
    for f in ["same", "staged", "modified", "deleted"] {
        fs::write(root.join(format!("{f}.js")), "debugger;").unwrap();
    }
    git(&[
        "add",
        "--",
        "same.js",
        "staged.js",
        "modified.js",
        "deleted.js",
    ]);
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
    assert_eq!(scan(root, &["--diff", "HEAD"], 0), serde_json::json!([]));
    fs::remove_file(root.join("deleted.js")).unwrap();
    for f in ["staged", "modified", "new"] {
        fs::write(root.join(format!("{f}.js")), "\ndebugger;").unwrap();
    }
    git(&["add", "staged.js"]);
    let found = scan(root, &["--diff", "HEAD"], 1);
    let paths: Vec<_> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["location"]["file"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["modified.js", "new.js", "staged.js"]);
    assert!(run(root, &["--diff", "bogus"], 2).stdout.is_empty());
    assert!(run(root, &["--diff=--help"], 2).stdout.is_empty());
}

#[test]
fn rejects_oversized_and_non_utf8_sources() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("app.ts");
    for bytes in [vec![b' '; 2 * 1024 * 1024 + 1], vec![0xff, 0xff]] {
        fs::write(&file, bytes).unwrap();
        assert!(run(dir.path(), &[], 2).stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn skips_source_links_and_rejects_linked_config() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let external = tempdir().unwrap();
    let file = external.path().join("external.js");
    fs::write(&file, "debugger;").unwrap();
    symlink(&file, dir.path().join("link.js")).unwrap();
    symlink(external.path(), dir.path().join("sub")).unwrap();
    assert_eq!(scan(dir.path(), &[], 0), serde_json::json!([]));
    symlink(&file, dir.path().join(".alchemi.toml")).unwrap();
    assert!(run(dir.path(), &[], 2).stdout.is_empty());
}
