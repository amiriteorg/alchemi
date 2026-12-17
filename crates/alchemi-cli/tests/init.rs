use alchemi_core::Config;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn preview_and_create_mixed_project_without_running_its_scripts() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("app/Client.xcodeproj")).unwrap();
    for file in [
        "Cargo.toml",
        "app/tsconfig.json",
        "requirements-dev.txt",
        "pyproject.toml",
        "app/Package.swift",
        "app/Podfile",
    ] {
        fs::write(root.join(file), "PRIVATE_CONTENT").unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"touch ran"}}"#,
    )
    .unwrap();
    fs::write(root.join("client.ts"), "debugger;").unwrap();
    let config = root.join(".alchemi.toml");
    let preview = run(root, &["init", "--dry-run"], 0);
    assert!(!config.exists());
    assert!(!preview.contains("PRIVATE_CONTENT"));
    let mixed = include_str!("../../../fixtures/init/mixed.toml");
    assert_eq!(
        Config::parse(&preview).unwrap().stacks,
        Config::parse(mixed).unwrap().stacks
    );
    assert!(preview.contains("telemetry = false") && preview.contains("network = \"off\""));
    run(root, &["init", "."], 0);
    assert_eq!(fs::read_to_string(&config).unwrap(), preview);
    run(root, &["scan"], 1);
    fs::write(&config, mixed).unwrap();
    run(root, &["init"], 2);
    assert_eq!(run(root, &["init", "--dry-run"], 0), preview);
    assert_eq!(run(root, &["scan"], 0).trim(), "[]");
    assert!(!root.join("ran").exists());
}

#[test]
fn respect_ignores_skip_generated_trees_and_recognize_workspaces() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".gitignore"), "private/\n").unwrap();
    for folder in [
        "private",
        "node_modules",
        "dist",
        "target",
        "Pods",
        ".build",
        ".venv",
        "vendor",
    ] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("Package.swift"), "").unwrap();
    }
    fs::write(root.join("Fake.xcodeproj"), "").unwrap();
    assert!(run(root, &["init", "--dry-run"], 0).contains("stacks = []"));
    fs::create_dir(root.join("App.xcworkspace")).unwrap();
    fs::write(root.join("requirements.txt"), "").unwrap();
    assert!(
        run(root, &["init", "--dry-run"], 0).contains(r#"stacks = ["python", "xcode-project"]"#)
    );
    run(root, &["init", "requirements.txt"], 2);
    run(root, &["init", "missing"], 2);
}

#[cfg(unix)]
#[test]
fn never_follow_links_or_replace_a_dangling_config() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let root = dir.path();
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("Package.swift"), "").unwrap();
    symlink(outside.path(), root.join("redirect")).unwrap();
    symlink("redirect/Package.swift", root.join("Package.swift")).unwrap();
    symlink("redirect/destination", root.join(".alchemi.toml")).unwrap();
    assert!(run(root, &["init", "--dry-run"], 0).contains("stacks = []"));
    for path in ["redirect", "redirect/", "redirect/."] {
        run(root, &["init", path], 2);
        assert!(!outside.path().join(".alchemi.toml").exists());
    }
    run(root, &["init"], 2);
    assert!(root.join(".alchemi.toml").is_symlink());
    assert!(!outside.path().join("destination").exists());
    assert!(!outside.path().join(".alchemi.toml").exists());
}

#[test]
fn strict_versions_reject_mixed_or_unsafe_settings() {
    let dir = tempdir().unwrap();
    for invalid in [
        "version = 2\nproject = []",
        "version = 2\nprivacy = [false]",
        "version = 2\nsandbox = ['off']",
        "version = 2\n[project]\nstacks = ['python', 'python']",
        "version = 2\n[project]\nstacks = [{rust = {}}]",
        "version = 3",
        "version = '2'",
        "[project]\nstacks = []",
        "version = 2\ndisabled_rules = []",
        "version = 2\nextra = []",
        "version = 2\n[project]\nstack = []",
        "version = 2\n[project]\nstacks = ['unknown']",
        "version = 2\n[project]\ndisabled_rules = ['typo']",
        "version = 2\n[privacy]\ntelemetry = true",
        "version = 2\n[privacy]\nextra = false",
        "version = 2\n[sandbox]\nnetwork = 'on'",
        "version = 2\n[sandbox]\nimage = 'local'",
        "version = 2\n[test]\ncommands = ['echo bad']",
    ] {
        eprintln!("rejecting {invalid:?}");
        fs::write(dir.path().join(".alchemi.toml"), invalid).unwrap();
        assert!(run(dir.path(), &["scan"], 2).is_empty());
    }
}

#[test]
#[cfg(unix)]
fn path_discovery_never_invokes_tools_or_includes_local_paths_in_config() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    let tool = root.join("cargo");
    fs::write(&tool, "#!/bin/sh\necho called > ran\n").unwrap();
    fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .env("PATH", root)
        .args(["init", "--dry-run"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8(output.stderr).unwrap().contains("cargo"));
    assert!(
        !String::from_utf8(output.stdout)
            .unwrap()
            .contains(root.to_str().unwrap())
    );
    assert!(!root.join("ran").exists());
}

#[test]
fn jest_globals_are_bounded_versioned_and_order_independent() {
    let parse =
        |settings: &str| Config::parse(&format!("version=2\n[project.jest_globals]\n{settings}"));
    assert!(Config::parse("[project.jest_globals]\ncontext='describe'").is_err());
    assert!(Config::parse("version=2\n[project]\njest_globals=[]").is_err());
    for invalid in [
        "it='fit'",
        "describe='test'",
        "require='it'",
        "fdescribe='fit'",
        "fit='it'",
        "test='describe'",
        "a='only'",
        "a='b'\nb='test'",
        "a='test'\na='it'",
        "a=2",
        "'x.y'='fit'",
        "''='it'",
        "0a='it'",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
    assert!(parse(&format!("{}='test'", "a".repeat(129))).is_err());
    let mut entries: Vec<_> = (0..32).map(|i| format!("name{i}='test'")).collect();
    assert!(parse(&entries.join("\n")).is_ok());
    entries.push("tooMany='fit'".into());
    assert!(parse(&entries.join("\n")).is_err());
    let empty = parse("").unwrap();
    assert!(empty.same_policy(&Config::default()));
    assert_eq!(empty.jest_identity(), None);
    let first = parse("context='describe'\n'$check2'='fdescribe'").unwrap();
    let reordered = parse("'$check2'='fdescribe'\ncontext='describe'").unwrap();
    assert!(first.same_policy(&reordered));
    assert_eq!(first.jest_identity(), reordered.jest_identity());
    assert!(!first.same_policy(&empty));
}
