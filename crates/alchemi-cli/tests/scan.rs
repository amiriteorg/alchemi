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

#[test]
fn imports_reports_without_disclosing_raw_fields() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let args = [
        "--gitleaks-report",
        "reports/gitleaks.json",
        "--semgrep-report",
        "reports/semgrep.json",
        "--osv-report",
        "reports/osv.json",
    ];
    let result = run(&dir, &args, 1);
    assert!(!String::from_utf8_lossy(&result.stdout).contains("PRIVATE_"));
    assert!(result.stderr.is_empty());
    let data: Value = serde_json::from_slice(&result.stdout).unwrap();
    let rows = data.as_array().unwrap();
    assert_eq!(rows.len(), 6);
    let get = |id: &str| rows.iter().find(|f| f["ruleId"] == id).unwrap();
    assert_eq!(get("gitleaks.example-token")["severity"], "high");
    assert_eq!(get("semgrep.example.focused-test")["severity"], "medium");
    assert_eq!(get("osv.TEST-ADVISORY-1")["category"], "security");
    assert!(
        rows.windows(2)
            .all(|p| p[0]["location"]["file"].as_str() <= p[1]["location"]["file"].as_str())
    );
    let mut args = args.to_vec();
    args.extend(["--format", "sarif"]);
    let report = scan(&dir, &args, 1);
    assert_eq!(report["runs"][0]["results"].as_array().unwrap().len(), 6);
    assert!(!report.to_string().contains("PRIVATE_"));
}

#[test]
fn rejects_broken_incomplete_and_out_of_scope_reports_without_partial_results() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("app.ts"), "debugger;").unwrap();
    for (flag, report) in [
        (
            "--semgrep-report",
            r#"{"results":[],"errors":[{"message":"PRIVATE_VALUE"}]}"#,
        ),
        ("--semgrep-report", r#"{"results":[]}"#),
        ("--gitleaks-report", r#"[{"Secret":"PRIVATE_VALUE"}]"#),
        (
            "--gitleaks-report",
            r#"[{"File":"../app.ts","StartLine":1,"EndLine":1,"RuleID":"example"}]"#,
        ),
        (
            "--gitleaks-report",
            r#"[{"File":"absent.ts","StartLine":1,"EndLine":1,"RuleID":"example"}]"#,
        ),
        (
            "--gitleaks-report",
            r#"[{"File":"app.ts","StartLine":0,"EndLine":1,"RuleID":"example"}]"#,
        ),
        ("--osv-report", r#"{"results":[{}]}"#),
        ("--osv-report", "PRIVATE_VALUE"),
    ] {
        fs::write(root.join("input.json"), report).unwrap();
        let out = run(root, &[flag, "input.json"], 2);
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("PRIVATE_VALUE"));
    }
}

#[test]
fn diff_filters_imported_results_and_handles_absolute_paths() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["init", "-q"]);
    fs::write(root.join("unchanged.txt"), "content").unwrap();
    git(&["add", "unchanged.txt"]);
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
    fs::write(root.join("changed.txt"), "content").unwrap();
    let input = serde_json::json!([
        {"File":root.join("changed.txt"),"StartLine":1,"EndLine":1,"RuleID":"example"},
        {"File":"unchanged.txt","StartLine":1,"EndLine":1,"RuleID":"example"}
    ]);
    fs::write(root.join("input.json"), input.to_string()).unwrap();
    let data = scan(
        &root,
        &["--diff", "HEAD", "--gitleaks-report", "input.json"],
        1,
    );
    assert_eq!(data.as_array().unwrap().len(), 1);
    assert_eq!(data[0]["location"]["file"], "changed.txt");
}

#[test]
fn unavailable_compiler_is_not_a_clean_scan() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let output = run(&root, &["--typescript", "absent.js"], 2);
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("compiler"));
}

#[test]
fn report_ids_distinguish_repetitions_and_survive_line_shifts() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("notes.txt"), "one\ntwo\nthree\n").unwrap();
    let report = |offset: usize| {
        let hit = |line: usize| serde_json::json!({"File":"notes.txt","RuleID":"example","StartLine":line,"EndLine":line});
        let data = serde_json::json!([hit(2 + offset), hit(1 + offset)]);
        fs::write(root.join("report.json"), data.to_string()).unwrap();
        scan(root, &["--gitleaks-report", "report.json"], 1)
    };
    let a = report(0);
    let b = report(1);
    assert_ne!(a[0]["id"], a[1]["id"]);
    assert_eq!(a[0]["location"]["startLine"], 1);
    for i in 0..2 {
        assert_eq!(a[i]["id"], b[i]["id"]);
    }
}

#[test]
fn imports_reject_excluded_and_symlinked_targets() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let report = root.join("report.json");
    fs::write(
        &report,
        r#"[{"File":"private.txt","RuleID":"example","StartLine":1,"EndLine":1}]"#,
    )
    .unwrap();
    let args = ["--gitleaks-report", "report.json"];
    let file = root.join("private.txt");
    fs::write(&file, "skipped").unwrap();
    let ignore = root.join(".gitignore");
    fs::write(&ignore, "private.txt\n").unwrap();
    assert!(run(root, &args, 2).stdout.is_empty());
    #[cfg(unix)]
    {
        fs::remove_file(file).unwrap();
        fs::remove_file(ignore).unwrap();
        std::os::unix::fs::symlink(&report, root.join("private.txt")).unwrap();
        assert!(run(root, &args, 2).stdout.is_empty());
    }
}

#[test]
fn version_two_preserves_identity_and_sarif_integrity() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let v2 = &["--report-version", "2"];
    assert_eq!(
        scan(root, v2, 0),
        serde_json::json!({"version":2,"findings":[]})
    );
    fs::write(root.join("demo.ts"), "debugger;").unwrap();
    let old = scan(root, &[], 1);
    assert_eq!(old, scan(root, &["--report-version", "1"], 1));
    let mut new = scan(root, v2, 1);
    assert_eq!(
        new["findings"][0]
            .as_object_mut()
            .unwrap()
            .remove("platform")
            .unwrap(),
        "web"
    );
    assert_eq!(new["findings"], old);
    let args = ["--format", "sarif", "--include-source-hashes"];
    let mut sarif = scan(root, &[args.as_slice(), v2].concat(), 1);
    let run_data = &mut sarif["runs"][0];
    assert_eq!(run_data["properties"]["alchemiReportVersion"], 2);
    assert_eq!(
        run_data["results"][0]["properties"],
        serde_json::json!({"platform":"web","category":"quality","layer":"deterministic"})
    );
    run_data.as_object_mut().unwrap().remove("properties");
    run_data["results"][0]
        .as_object_mut()
        .unwrap()
        .remove("properties");
    assert_eq!(sarif, scan(root, &args, 1));
    assert!(run(root, &["--report-version", "3"], 2).stdout.is_empty());
}

#[test]
fn imported_findings_use_their_own_paths_in_a_mixed_project() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let files = [
        "App.swift",
        "Package.resolved",
        "api.py",
        "client.mts",
        "readme.txt",
    ];
    let mut entries = vec![];
    for file in files {
        fs::write(root.join(file), "\n").unwrap();
        entries.push(serde_json::json!({"RuleID":"example","File":file,"StartLine":1,"EndLine":1}));
    }
    fs::write(root.join("in.json"), serde_json::to_vec(&entries).unwrap()).unwrap();
    let args = ["--gitleaks-report", "in.json", "--report-version", "2"];
    let report = scan(root, &args, 1);
    let platforms: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["platform"].as_str().unwrap())
        .collect();
    assert_eq!(platforms, ["apple", "apple", "server", "web", "other"]);
    run(
        root,
        &[
            args.as_slice(),
            &["--format", "sarif", "--include-source-hashes"],
        ]
        .concat(),
        2,
    );
}

#[test]
fn typed_template_tags_keep_findings_and_graph_sites_at_original_positions() {
    use alchemi_adapters::index::Indexer;
    let dir = tempdir().unwrap();
    let src = "const data = await rows<{\r\n  label: 'Æ'\r\n}[]>`pick ${value()}`;\r\ndebugger;\n";
    fs::write(dir.path().join("store.ts"), src).unwrap();
    let results = scan(dir.path(), &[], 1);
    assert_eq!(results[0]["location"]["startLine"], 4);
    assert_eq!(results[0]["ruleId"], "alchemi.quality.debugger");

    for path in ["store.ts", "store.tsx", "store.cts", "store.mts"] {
        let facts = Indexer::default().extract(path, src).unwrap();
        assert!(facts.calls.iter().any(|c| c.name == "rows" && c.line == 1));
        assert!(facts.calls.iter().any(|c| c.name == "value" && c.line == 3));
    }
}

#[test]
fn typed_template_tags_keep_substitutions_in_member_and_private_calls() {
    let dir = tempdir().unwrap();
    let src = r#"import rows from './rows';
class Store {
    #read = rows;
    async load() {
        const one = await this.#read<Row[]>`a ${test.only('first', run)}`;
        return this.db.rows<{ id: number }[]>`b ${test.only('second', run)}`;
    }
}"#;
    fs::write(dir.path().join("store.ts"), src).unwrap();
    let findings = scan(dir.path(), &[], 1);
    let lines: Vec<_> = findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert_eq!(f["ruleId"], "alchemi.quality.focused-test");
            f["location"]["startLine"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(lines, [5, 6]);
    let graph = alchemi_adapters::index::Indexer::default()
        .extract("store.ts", src)
        .unwrap();
    assert_eq!(graph.imports[0].name, "./rows");
    assert!(
        graph
            .calls
            .iter()
            .any(|c| c.name == "rows" && !c.direct && c.line == 6)
    );
}

#[test]
fn typed_template_tags_never_swallow_unrelated_syntax_errors() {
    use alchemi_adapters::index::Indexer;
    let dir = tempdir().unwrap();
    for src in [
        "const x = tag<Row[]>`ok`; const = ;",
        "const x = tag<{id: }[]>`bad type`;",
        "const x = tag<Row[]>`bad ${x + }`;",
        "const x = tag<Row[]>`unterminated",
        "const x = tag<Row[]>`ok`; const y = tag<Row[]>`oops ${}`;",
    ] {
        fs::write(dir.path().join("store.ts"), src).unwrap();
        assert!(run(dir.path(), &[], 2).stdout.is_empty());
        assert!(Indexer::default().extract("store.ts", src).is_err());
    }
}

#[test]
fn import_queries_recover_generic_calls_and_preserve_byte_offsets() {
    use alchemi_adapters::{WebSyntax, index::Indexer};
    let dir = tempdir().unwrap();
    let src = concat!(
        "async function prepare() {\r\n",
        "  const x = { ...(await load<typeof import('./store')>()) };\r\n",
        "  await test.only<\r\n    typeof import(\"./store\").default\r\n  >('Æ', run);\r\n",
        "  return other<typeof import('./store')>(x.count + 1);\r\n",
        "}\r\ndebugger;\r\n",
    );
    fs::write(dir.path().join("store.test.ts"), src).unwrap();
    let findings = scan(dir.path(), &[], 1);
    assert_eq!(findings[0]["ruleId"], "alchemi.quality.focused-test");
    assert_eq!(findings[0]["location"]["startLine"], 3);
    assert_eq!(findings[1]["location"]["startLine"], 8);
    for path in ["store.ts", "store.tsx", "store.cts", "store.mts"] {
        let facts = Indexer::default().extract(path, src).unwrap();
        assert_eq!(
            facts
                .calls
                .iter()
                .map(|c| (c.name.as_str(), c.line))
                .collect::<Vec<_>>(),
            [("load", 2), ("only", 3), ("other", 6)]
        );
        assert_eq!(
            facts
                .imports
                .iter()
                .map(|i| (i.name.as_str(), i.line))
                .collect::<Vec<_>>(),
            [("./store", 2), ("./store", 4), ("./store", 6)]
        );
        let (count, sites) = WebSyntax::default().mutations(path, src, 16).unwrap();
        assert_eq!(count, 1);
        assert_eq!(&src[sites[0].span.clone()], "+");
        assert_eq!(sites[0].line, 6);
    }
}

#[test]
fn import_queries_with_arguments_are_calls_even_without_parse_errors() {
    use alchemi_adapters::WebSyntax;
    let src = "test.only<typeof import('./a')>(run); const ok = x < y && y > z;";
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.ts"), src).unwrap();
    assert_eq!(
        scan(dir.path(), &[], 1)[0]["ruleId"],
        "alchemi.quality.focused-test"
    );
    let (count, sites) = WebSyntax::default().mutations("a.ts", src, 16).unwrap();
    assert_eq!(count, 3);
    assert!(sites.iter().all(|m| m.span.start > src.find(';').unwrap()));
}

#[test]
fn import_queries_do_not_hide_invalid_calls_or_other_errors() {
    use alchemi_adapters::index::Indexer;
    let dir = tempdir().unwrap();
    for src in [
        "load<typeof import(name)>()",
        "load<typeof import('./a', other)>()",
        "load<typeof import('./a')>() ; const = ;",
        "load<typeof import('./a')>(a + )",
        "load<typeof import('./a')>(",
        "load<typeof import('./a')?.value>()",
        "load<typeof import('./a')>() ; load<typeof import(>",
        "const s = 'load<typeof import(\"./a\")>()'; const x = ;",
    ] {
        fs::write(dir.path().join("broken.ts"), src).unwrap();
        assert!(run(dir.path(), &[], 2).stdout.is_empty());
        assert!(
            Indexer::default().extract("broken.ts", src).is_err(),
            "{src}"
        );
    }
    assert!(
        Indexer::default()
            .extract("broken.js", "load<typeof import('./a')>()")
            .is_err()
    );
}

#[test]
fn import_queries_preserve_typed_tags_and_runtime_comparisons() {
    use alchemi_adapters::WebSyntax;
    let src = concat!(
        "const data = rows<Row[]>`select`;\n",
        "test.only<typeof import('./a')>(run);\n",
        "const ok = x < typeof import('./b') && y > (z);",
    );
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.ts"), src).unwrap();
    let result = scan(dir.path(), &[], 1);
    assert_eq!(result[0]["location"]["startLine"], 2);
    let mut syntax = WebSyntax::default();
    let (count, sites) = syntax.mutations("a.ts", src, 16).unwrap();
    assert_eq!(count, 3);
    assert!(sites.iter().all(|m| m.line == 3));
    let comparison = "x < typeof import('./a') > (z)";
    assert_eq!(syntax.mutations("a.js", comparison, 16).unwrap().0, 2);
    assert_eq!(syntax.mutations("a.ts", comparison, 16).unwrap().0, 0);
}

#[test]
fn focused_test_variants_are_scanned_once_and_can_be_disabled() {
    let dir = tempdir().unwrap();
    let source = r#"import { test as check, fdescribe as suite } from "@jest/globals";
import * as cases from "@jest/globals";
const { it: spec } = require('@jest/globals');
check.concurrent.only.each([[1]])("PRIVATE_TITLE", run);
suite.each`a | b`("PRIVATE_TITLE", run);
spec["only"]("PRIVATE_TITLE", run);
cases.test.only.each<number>([1])("PRIVATE_TITLE", run);
fit("PRIVATE_TITLE", run);
describe['only'].each`table`("PRIVATE_TITLE", run);
test.only("PRIVATE_TITLE", run);
"#;
    fs::write(dir.path().join("focus.test.ts"), source).unwrap();
    let hits = scan(dir.path(), &[], 1);
    let list = hits.as_array().unwrap();
    assert_eq!(list.len(), 7);
    assert_eq!(list[4]["title"], "Remove the focused test selection");
    assert_eq!(list[6]["title"], "Remove .only from the test selection");
    for (i, finding) in list.iter().enumerate() {
        assert_eq!(finding["ruleId"], "alchemi.quality.focused-test");
        assert_eq!(finding["location"]["startLine"], i + 4);
        assert_eq!(finding["severity"], "high");
    }
    assert!(!hits.to_string().contains("PRIVATE_TITLE"));
    let sarif = scan(dir.path(), &["--format", "sarif"], 1);
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert_eq!(results.len(), list.len());
    for (hit, result) in list.iter().zip(results) {
        assert_eq!(result["partialFingerprints"]["alchemi/v1"], hit["id"]);
    }
    fs::write(
        dir.path().join(".alchemi.toml"),
        "disabled_rules = ['alchemi.quality.focused-test']",
    )
    .unwrap();
    assert_eq!(scan(dir.path(), &[], 0), serde_json::json!([]));
}

#[test]
fn focused_test_bindings_respect_local_names_and_keep_neighboring_calls() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("prices.spec.ts");
    fs::write(
        &file,
        r#"import { fdescribe as group, describe as fit } from '@jest/globals';
group("first", run);
function local(group: Function) { group(); }
{ const group = render; group(); }
function hoisted() { group(); var group = render; }
const arrow = (group: Function) => group();
try {} catch (group) { group(); }
function nested({ group }: Tools) { group(); }
fit();
group("second", run);
"#,
    )
    .unwrap();
    let hits = scan(dir.path(), &[], 1);
    let lines: Vec<_> = hits
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["location"]["startLine"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 10]);
}

#[test]
fn focused_test_controls_ignore_lookalikes_and_incomplete_tables() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("model.js"), "fit(data); fdescribe(data);").unwrap();
    fs::write(
        dir.path().join("helpers.test.js"),
        r#"
        import { fit } from './math';
        function fdescribe() {}
        fit(data); fdescribe(); model.fit(data);
        context.only(); other.test.only(); test[only](); it[method]();
        test.only.each([]); it.only.each`column`; test.skip.each([])();
        const saved = test.only; saved.call(test); describe.only.call(other);
        test.each([])(); test.concurrent(); describe.concurrent.only();
        function using(require) {
            const { fdescribe: run } = require('@jest/globals'); run();
        }
    "#,
    )
    .unwrap();
    assert_eq!(scan(dir.path(), &[], 0), serde_json::json!([]));
}

#[test]
fn focused_test_keeps_existing_direct_fixtures_and_handles_commonjs() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("custom.cjs"),
        r#"const test = base.extend({});
test.only("old", run);
const jestApi = require("@jest/globals");
jestApi.it.concurrent.only.each([1])("one", run);
const { fdescribe: suite } = require("@jest/globals");
suite("two", run);
"#,
    )
    .unwrap();
    let hits = scan(dir.path(), &[], 1);
    let lines: Vec<_> = hits
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["location"]["startLine"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 4, 6]);
}

#[test]
fn focused_test_imports_and_patterns_do_not_infer_arbitrary_runners() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("library.ts"),
        r#"import { fit as single } from '@jest/globals';
import { type fdescribe as typeAlias } from '@jest/globals';
import type { fit as declarationOnly } from '@jest/globals';
import { fdescribe as unrelated } from 'another-module';
import { describe as fdescribe } from '@jest/globals';
single("one", run);
typeAlias(); declarationOnly(); unrelated(); fdescribe();
const { fit: mock } = fake('@jest/globals');
const { fit: dynamic } = require(packageName);
const { fit: extra } = require('@jest/globals', options);
const { fit: thirdParty } = require('./model');
mock(); dynamic(); extra(); thirdParty();
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("nested.test.js"),
        r#"import { fit as single } from '@jest/globals';
function f() { const [single] = handlers; single(); }
function g({ fire: single = fallback }) { single(); }
const h = single => single();
for (const single of list) single();
const j = function single() { single(); };
function k(...single) { single(); }
function m() { if (ok) { var single = other; } single(); }
single("two", run);
"#,
    )
    .unwrap();
    let hits = scan(dir.path(), &[], 1);
    let list = hits.as_array().unwrap();
    assert_eq!(list.len(), 2, "{hits}");
    assert_eq!(list[0]["location"]["startLine"], 6);
    assert_eq!(list[1]["location"]["startLine"], 9);
}

#[test]
fn jest_globals_replay_the_same_independent_labels_with_and_without_context() {
    let dir = tempdir().unwrap();
    let cases: Vec<(&str, String, Vec<u64>)> =
        serde_json::from_str(include_str!("../../../fixtures/arena/jest/cases.json")).unwrap();
    let mut labels = vec![];
    for (file, source, lines) in cases {
        fs::write(dir.path().join(file), source).unwrap();
        labels.extend(lines.into_iter().map(|line| (file.to_owned(), line)));
    }
    labels.sort();
    for configured in [false, true] {
        if configured {
            fs::write(
                dir.path().join(".alchemi.toml"),
                "version=2\n[project.jest_globals]\ncontext='describe'",
            )
            .unwrap();
        }
        let hits = scan(dir.path(), &[], 1);
        let mut found = vec![];
        for hit in hits.as_array().unwrap() {
            assert_eq!(hit["ruleId"], "alchemi.quality.focused-test");
            let site = &hit["location"];
            found.push((
                site["file"].as_str().unwrap().to_owned(),
                site["startLine"].as_u64().unwrap(),
            ));
        }
        found.sort();
        let mut expected = labels.clone();
        if !configured {
            expected.retain(|(file, _)| file != "globals-invalid-02.test.js");
        }
        assert_eq!(found, expected);
        let sarif = scan(dir.path(), &["--format", "sarif"], 1);
        let results = sarif["runs"][0]["results"].as_array().unwrap();
        assert_eq!(results.len(), found.len());
        for (i, result) in results.iter().enumerate() {
            assert_eq!(result["partialFingerprints"]["alchemi/v1"], hits[i]["id"]);
        }
    }
}

#[test]
fn jest_globals_only_resolve_unbound_names_in_tests() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let config = "version=2\n[project.jest_globals]\nquick='fit'\ncheck='it'\ncontext='describe'";
    fs::write(root.join(".alchemi.toml"), config).unwrap();
    fs::write(root.join("a.test.ts"), "quick();").unwrap();
    fs::write(root.join("ordinary.js"), "quick(); context.only();").unwrap();
    fs::write(
        root.join("b.test.ts"),
        r#"import * as actual from '@jest/globals';
import { quick } from 'other';
quick(); actual.context.only();
function helper(context: any) { context.only(); }
{ check.only(); const check = helper; }
context.concurrent.only();
context['only'].each([[1]])('PRIVATE_LABEL', run);
check.concurrent.only();
"#,
    )
    .unwrap();
    let hits = scan(root, &[], 1);
    let lines: Vec<_> = hits
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["location"]["startLine"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [1, 7, 8]);
    assert!(!hits.to_string().contains("PRIVATE_LABEL"));
    fs::write(
        root.join(".alchemi.toml"),
        config.replace(
            "version=2",
            "version=2\n[project]\ndisabled_rules=['alchemi.quality.focused-test']",
        ),
    )
    .unwrap();
    assert_eq!(scan(root, &[], 0), serde_json::json!([]));
}

#[test]
fn tsx_ampersand_text_preserves_checks_links_and_offsets() {
    use alchemi_adapters::{WebSyntax, index::Indexer};
    let root = tempdir().unwrap();
    let src = concat!(
        "import './shared';\r\n",
        "const name = <p>Tea & honey</p>;\r\n",
        "const other = <section><p>Æ & kaffe</p><img src='x'/></section>;\r\n",
        "test.only('rate', () => expect(1 + 1).toBe(2));\r\n",
    );
    let file = "label.test.tsx";
    fs::write(root.path().join(file), src).unwrap();
    let findings = scan(root.path(), &[], 1);
    assert_eq!(findings[0]["ruleId"], "alchemi.accessibility.img-alt");
    assert_eq!(findings[0]["location"]["startLine"], 3);
    assert_eq!(findings[1]["ruleId"], "alchemi.quality.focused-test");
    assert_eq!(findings[1]["location"]["startLine"], 4);
    let facts = Indexer::default().extract(file, src).unwrap();
    assert_eq!(facts.imports[0].name, "./shared");
    let (count, sites) = WebSyntax::default().mutations(file, src, 16).unwrap();
    assert_eq!(count, 1);
    assert_eq!(&src[sites[0].span.clone()], "+");
    assert_eq!(sites[0].line, 4);
}

#[test]
fn tsx_ampersand_text_cannot_hide_broken_expressions_or_tags() {
    use alchemi_adapters::index::Indexer;
    let mut index = Indexer::default();
    for input in [
        "const a = <p>A & B</p>; const x = ;",
        "const a = <p>A & B {name + }</p>;",
        "const a = <p>A & B",
        "const a = <p>{x & }</p>;",
        "const a = <p title={ & value }>A & B</p>;",
        "const a = <p>A & B</p>; const x = a & ;",
    ] {
        assert!(index.extract("label.tsx", input).is_err(), "{input}");
    }
    let valid = "const a = <p>Tea &amp; coffee {a && b} {mask & 3}</p>;";
    index.extract("label.tsx", valid).unwrap();
}

#[test]
fn yielded_template_tags_with_object_types_are_scanned() {
    let source = concat!(
        "function* rows() {\n",
        "  const a = yield* sql<{ readonly id: string }>`select`.pipe(run);\n",
        "  const b = yield sql<{\n    id: string;\n  }>`select`;\n",
        "  const c = a ? b : yield* sql<{ id: string }>`select`;\n",
        "  debugger;\n}\n",
    );
    for name in ["a.ts", "a.tsx"] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(name), source).unwrap();
        let hits = scan(dir.path(), &[], 1);
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["location"]["startLine"], 7);
    }
    // The missing token is only a grammar artifact next to a tag.
    for broken in [
        "function* a() { yield* sql<{ id: string }> 1; }",
        "function* a() { yield* sql<{ id: }>`select`; }",
        "function* a() { yield* sql<{ id: string }>`select`; const b = ; }",
    ] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.ts"), broken).unwrap();
        run(dir.path(), &[], 2);
    }
}

#[test]
fn tagged_templates_may_hold_invalid_escapes() {
    let source = concat!(
        "const a = String.raw`C:\\repo\\x.ts and \\user`;\n",
        "const b = String.raw`{\\rtf1 \\uc2\\u20320 ${a} \\u{zz}}`;\n",
        "// a path such as C:\\x\\user is only text\n",
        "debugger;\n",
    );
    for name in ["a.ts", "a.tsx", "a.js"] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(name), source).unwrap();
        let hits = scan(dir.path(), &[], 1);
        assert_eq!(hits.as_array().unwrap().len(), 1, "{name}");
        assert_eq!(hits[0]["location"]["startLine"], 4);
    }
    // Only a tagged template may keep them, and other errors still count.
    for broken in [
        "const a = `C:\\x.ts`;",
        "const a = \"C:\\x.ts\";",
        "const a = String.raw`C:\\x.ts`; const b = `C:\\x.ts`;",
        "const a = String.raw`C:\\x.ts`; const b = ;",
        "const a = String.raw`${`C:\\x.ts`}`;",
    ] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.ts"), broken).unwrap();
        run(dir.path(), &[], 2);
    }
}

#[test]
fn valid_code_that_the_grammars_reject_is_scanned() {
    let dir = tempdir().unwrap();
    for (file, code) in [
        ("a.tsx", "const a = <a href='/?b=1&c=2'>R&D</a>;"),
        ("b.jsx", "const b = <label class='c' for='d'>e</label>;"),
        ("c.js", "import c from './c.json' assert { type: 'json' };"),
        ("d.ts", "let d: import('./e').F[];"),
        ("e.d.ts", "export type * from './f';"),
        ("f.ts", "interface F<in out T> { g: T\n  <U>(h: U): T }"),
        ("g.ts", "type G = ({ h: i }: J) => `\\n${K}`;"),
    ] {
        fs::write(dir.path().join(file), format!("{code}\ndebugger;\n")).unwrap();
    }
    let findings = scan(dir.path(), &[], 1);
    let sites: Vec<_> = findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let place = &f["location"];
            let line = place["startLine"].as_u64().unwrap();
            (
                f["ruleId"].as_str().unwrap(),
                place["file"].as_str().unwrap(),
                line,
            )
        })
        .collect();
    let rule = "alchemi.quality.debugger";
    let expected = ["a.tsx", "b.jsx", "c.js", "d.ts", "e.d.ts", "f.ts", "g.ts"];
    let expected = expected.map(|file| (rule, file, if file == "f.ts" { 3 } else { 2 }));
    assert_eq!(sites, expected);
}

#[test]
fn a_finding_names_the_nearest_declaration() {
    let dir = tempdir().unwrap();
    for (code, name) in [
        ("function a() { const b = () => { debugger; }; }", Some("b")),
        ("class A { b() { if (c) { debugger; } } }", Some("b")),
        ("class A { static { debugger; } }", Some("A")),
        (
            "function a() { const { b } = c(() => { debugger; }); }",
            Some("a"),
        ),
        ("const a = function b() { debugger; };", Some("a")),
        ("a(() => { debugger; });", None),
    ] {
        fs::write(dir.path().join("a.js"), code).unwrap();
        let findings = scan(dir.path(), &[], 1);
        assert_eq!(findings[0]["location"]["symbol"].as_str(), name, "{code}");
    }
}

#[test]
fn a_file_that_the_parser_never_finishes_cannot_stop_a_scan() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.tsx"), "(<>&c</>A=[:t];}").unwrap();
    let output = run(dir.path(), &[], 2);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.stdout.is_empty() && error.contains("a.tsx"));
}

#[test]
fn no_file_fills_the_memory() {
    let dir = tempdir().unwrap();
    // It has one reading for each start of a type, as nothing ends any.
    fs::write(dir.path().join("a.ts"), "a<b,".repeat(16_000)).unwrap();
    fs::write(dir.path().join("b.ts"), "debugger;").unwrap();
    let output = run(dir.path(), &[], 2);
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        error,
        "alchemi: \"a.ts\" needs more than 1 GiB of memory to read\n"
    );
    // The memory for this one grows step by step, so the others are read.
    fs::write(dir.path().join("a.ts"), "A<".repeat(500_000)).unwrap();
    let output = run(dir.path(), &[], 2);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("cannot analyze \"a.ts\"") && !error.contains("GiB"));
}

#[test]
fn one_scan_names_every_unreadable_file() {
    let dir = tempdir().unwrap();
    for n in 0..22 {
        fs::write(dir.path().join(format!("bad{n:02}.ts")), "const a = ;").unwrap();
    }
    fs::write(dir.path().join("a.ts"), "debugger;").unwrap();
    let output = run(dir.path(), &[], 2);
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("bad00.ts") && error.contains("bad19.ts"));
    assert!(!error.contains("bad20.ts") && error.contains("and 2 more files"));
}
