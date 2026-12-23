//! A finding keeps its identity across line moves, renames and branches.
//! A different finding of the same kind never inherits it.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn command(p: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(p);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

fn git(p: &Path, args: &[&str]) {
    let identity = [
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
    ];
    assert!(
        command(p, "git")
            .args(identity)
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

fn write(p: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        fs::create_dir_all(p.join(name).parent().unwrap()).unwrap();
        fs::write(p.join(name), text).unwrap();
    }
}

/// (new findings as rule and line, existing, resolved)
fn change(
    before: &[(&str, &str)],
    after: &[(&str, &str)],
) -> (Vec<(String, String, u64)>, u64, u64) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    write(p, before);
    git(p, &["init", "-q"]);
    git(p, &["add", "."]);
    git(p, &["commit", "-qm", "base"]);
    for (name, _) in before {
        fs::remove_file(p.join(name)).unwrap();
    }
    write(p, after);
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "head"]);
    let out = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["review", ".", "--base", "HEAD~1", "--head", "HEAD"])
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        matches!(out.status.code(), Some(0 | 1)),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = report["findings"].as_array().unwrap();
    (
        list.iter()
            .map(|f| {
                (
                    f["rule"].as_str().unwrap().to_owned(),
                    f["file"].as_str().unwrap().to_owned(),
                    f["line"].as_u64().unwrap(),
                )
            })
            .collect(),
        report["existing"].as_u64().unwrap(),
        report["resolved"].as_u64().unwrap(),
    )
}

fn catches(name: &str, body: &str) -> String {
    format!("export function {name}() {{\n  try {{\n    {body}();\n  }} catch {{}}\n}}\n")
}

fn fixed(name: &str, body: &str) -> String {
    format!("export function {name}() {{\n  {body}();\n}}\n")
}

const TEST: (&str, &str) = ("a.test.ts", "import './a';\nimport './b';\n");

#[test]
fn a_replacement_at_another_site_is_new() {
    let before = [catches("load", "read"), fixed("save", "write")].concat();
    let after = [fixed("load", "read"), catches("save", "write")].concat();
    let (new, existing, resolved) = change(&[TEST, ("a.ts", &before)], &[TEST, ("a.ts", &after)]);
    assert_eq!(new, [("quality.empty-catch".into(), "a.ts".into(), 7)]);
    assert_eq!((existing, resolved), (0, 1));

    let python = |a: &str, b: &str| {
        format!(
            "def load():\n    try:\n        read()\n    except OSError:\n        {a}\n\ndef save():\n    try:\n        write()\n    except OSError:\n        {b}\n"
        )
    };
    let test = ("test_a.py", "import a\n");
    let (new, existing, resolved) = change(
        &[test, ("a.py", &python("pass", "raise"))],
        &[test, ("a.py", &python("raise", "pass"))],
    );
    assert_eq!(new, [("quality.empty-catch".into(), "a.py".into(), 10)]);
    assert_eq!((existing, resolved), (0, 1));

    let rust = |a: &str, b: &str| {
        format!(
            "#[test]\nfn load() {{\n    {a}\n    assert!(ok());\n}}\n#[test]\nfn save() {{\n    {b}\n    assert!(ok());\n}}\n"
        )
    };
    let (skip, keep) = ("if !ready() { return; }", "assert!(ready());");
    let (new, existing, resolved) = change(
        &[("src/lib.rs", &rust(skip, keep))],
        &[("src/lib.rs", &rust(keep, skip))],
    );
    assert_eq!(
        new,
        [("testing.early-success".into(), "src/lib.rs".into(), 8)]
    );
    assert_eq!((existing, resolved), (0, 1));
}

#[test]
fn a_focused_test_swapped_for_another_is_new() {
    let suite = |a: &str, b: &str| {
        format!(
            "import './a';\ntest{a}('first', () => {{\n  check();\n}});\ntest{b}('second', () => {{\n  check();\n}});\n"
        )
    };
    let source = ("a.ts", "export const a = 1;\n");
    let (new, existing, resolved) = change(
        &[source, ("a.test.ts", &suite(".only", ""))],
        &[source, ("a.test.ts", &suite("", ".only"))],
    );
    assert_eq!(
        new,
        [("alchemi.quality.focused-test".into(), "a.test.ts".into(), 5)]
    );
    assert_eq!((existing, resolved), (0, 1));
}

#[test]
fn moves_renames_and_nearby_edits_stay_existing() {
    let original = [catches("load", "read"), fixed("save", "write")].concat();
    for (label, after) in [
        ("shifted", format!("// one\n// two\n\n{original}")),
        (
            "reordered",
            [fixed("save", "write"), catches("load", "read")].concat(),
        ),
        (
            "renamed function",
            [catches("fetchAll", "read"), fixed("save", "write")].concat(),
        ),
        (
            "edited body",
            [catches("load", "readTwice"), fixed("save", "write")].concat(),
        ),
        (
            "indented",
            original
                .replace("  try {", "    try {")
                .replace("  } catch", "    } catch"),
        ),
        (
            "commented",
            original.replace("catch {}", "catch {} // ignored"),
        ),
    ] {
        let (mut new, existing, resolved) =
            change(&[TEST, ("a.ts", &original)], &[TEST, ("a.ts", &after)]);
        // Renaming an exported function does remove a public name.
        new.retain(|f| f.0 != "change.removed-export");
        assert_eq!(
            (new.len(), existing, resolved),
            (0, 1, 0),
            "{label} {new:?}"
        );
    }
}

#[test]
fn code_moved_to_another_file_keeps_its_finding() {
    let load = catches("load", "read");
    let save = fixed("save", "write");
    let (new, existing, resolved) = change(
        &[
            TEST,
            ("a.ts", &[load.clone(), save.clone()].concat()),
            ("b.ts", "export const b = 1;\n"),
        ],
        &[
            TEST,
            ("a.ts", &save),
            ("b.ts", &format!("export const b = 1;\n{load}")),
        ],
    );
    // The export did leave a.ts, so that is reported. The old defect is not.
    assert_eq!(new, [("change.removed-export".into(), "a.ts".into(), 1)]);
    assert_eq!((existing, resolved), (1, 0));

    // A copy leaves the original in place, so the copy is new.
    let (new, existing, resolved) = change(
        &[TEST, ("a.ts", &load), ("b.ts", "export const b = 1;\n")],
        &[
            TEST,
            ("a.ts", &load),
            ("b.ts", &format!("export const b = 1;\n{load}")),
        ],
    );
    assert_eq!(new, [("quality.empty-catch".into(), "b.ts".into(), 5)]);
    assert_eq!((existing, resolved), (1, 0));
}

#[test]
fn identical_sites_in_one_function_are_counted_once_each() {
    let twice = "export function load() {\n  try {\n    read();\n  } catch {}\n  try {\n    read();\n  } catch {}\n}\n";
    let once = "export function load() {\n  read();\n  try {\n    read();\n  } catch {}\n}\n";
    let (new, existing, resolved) = change(&[TEST, ("a.ts", twice)], &[TEST, ("a.ts", once)]);
    assert_eq!((new.len(), existing, resolved), (0, 1, 1), "{new:?}");
    let (new, existing, resolved) = change(&[TEST, ("a.ts", once)], &[TEST, ("a.ts", twice)]);
    assert_eq!((new.len(), existing, resolved), (1, 1, 0), "{new:?}");
}

#[test]
fn whole_file_findings_follow_the_file_and_not_its_first_line() {
    let (new, existing, resolved) = change(
        &[("a.ts", "export const a = 1;\n")],
        &[(
            "a.ts",
            "// header\nexport const a = 2;\nexport const b = 1;\n",
        )],
    );
    assert_eq!((new.len(), existing, resolved), (0, 1, 0), "{new:?}");
    let (new, existing, resolved) = change(
        &[("a.ts", "export const a = 1;\n")],
        &[("renamed.ts", "export const a = 1;\n")],
    );
    assert!(new.iter().all(|f| f.0 != "testing.no-import"), "{new:?}");
    assert_eq!((existing, resolved), (1, 0));
}
