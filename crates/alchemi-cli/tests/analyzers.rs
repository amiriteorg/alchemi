use serde_json::Value;
use std::{env, fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn repo() -> TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("checkout")).unwrap();
    fs::write(
        root.join("checkout/checkout.test.js"),
        include_str!("../../../fixtures/checkout/checkout.test.js"),
    )
    .unwrap();
    fs::create_dir(root.join("math")).unwrap();
    fs::write(root.join("math/sum.ts"), "// PRIVATE_TEST_MARKER\n").unwrap();
    fs::write(
        root.join("package-lock.json"),
        include_str!("../../../fixtures/analyzers/package-lock.json"),
    )
    .unwrap();
    dir
}

fn cli(root: &Path, mode: &str, args: &[&str], code: i32) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .arg(mode)
        .args(args)
        .output()
        .unwrap();
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_"));
    }
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if code == 2 {
        assert!(out.stdout.is_empty());
    }
    out.stdout
}

const ALL: &[&str] = &[
    "--run-analyzer",
    "semgrep",
    "--run-analyzer",
    "osv",
    "--run-analyzer",
    "gitleaks",
];

#[test]
fn explicit_local_image_and_unambiguous_selection_required() {
    let dir = repo();
    let id = format!("sha256:{}", "a".repeat(64));
    let setup = &[
        "--analyzer-image",
        &id,
        "--analyzer-socket",
        "/tmp/missing.sock",
    ];
    for invalid in [
        ALL.to_vec(),
        setup.to_vec(),
        [
            ALL,
            &[
                "--analyzer-image",
                "latest",
                "--analyzer-socket",
                "/tmp/test.sock",
            ],
        ]
        .concat(),
        [
            ALL,
            &[
                "--analyzer-image",
                &id,
                "--analyzer-socket",
                "tcp://example.invalid",
            ],
        ]
        .concat(),
        [ALL, setup, &["--run-analyzer", "osv"]].concat(),
        [
            ALL,
            setup,
            &["--format", "sarif", "--include-source-hashes"],
        ]
        .concat(),
        [ALL, setup, &["--semgrep-report", "missing"]].concat(),
        [ALL, setup].concat(),
    ] {
        cli(dir.path(), "scan", &invalid, 2);
    }
    for flag in ["--draft", "--expand-cases"] {
        cli(dir.path(), "audit", &[ALL, setup, &[flag]].concat(), 2);
    }
    let help = cli(dir.path(), "scan", &["--help"], 0);
    assert!(String::from_utf8(help).unwrap().contains("--run-analyzer"));
}

fn live(root: &Path, mode: &str, tools: &[&str], args: &[&str], code: i32) -> Vec<u8> {
    let image = env::var("ALCHEMI_ANALYZER_IMAGE").unwrap();
    let socket = env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    cli(
        root,
        mode,
        &[
            tools,
            &["--analyzer-image", &image, "--analyzer-socket", &socket],
            args,
        ]
        .concat(),
        code,
    )
}

#[test]
#[ignore = "requires isolated fixture scanner image and local Docker"]
fn live_findings_equal_imports_even_with_untrusted_scanner_settings() {
    let dir = repo();
    let root = dir.path();
    for file in [
        ".gitleaks.toml",
        ".gitleaksignore",
        ".semgrepignore",
        "osv-scanner.toml",
    ] {
        fs::write(root.join(file), "PRIVATE_BAD_CONFIGURATION\n*\n").unwrap();
    }
    let exports = tempdir().unwrap();
    let leaks = exports.path().join("leaks.json");
    let sem = exports.path().join("sem.json");
    let osv = exports.path().join("osv.json");
    fs::write(
        &leaks,
        include_str!("../../../fixtures/reports/gitleaks.json"),
    )
    .unwrap();
    fs::write(&sem, include_str!("../../../fixtures/reports/semgrep.json")).unwrap();
    fs::write(
        &osv,
        include_str!("../../../fixtures/reports/osv.json")
            .replace("reports/example.lock", "package-lock.json"),
    )
    .unwrap();
    let args = ["--report-version", "2"];
    let reports = [
        "--gitleaks-report",
        leaks.to_str().unwrap(),
        "--semgrep-report",
        sem.to_str().unwrap(),
        "--osv-report",
        osv.to_str().unwrap(),
    ];
    let imported = cli(root, "scan", &[reports.as_slice(), &args].concat(), 1);
    let actual = live(root, "scan", ALL, &args, 1);
    assert_eq!(
        String::from_utf8(actual).unwrap(),
        String::from_utf8(imported).unwrap()
    );
    let audit: Value =
        serde_json::from_slice(&live(root, "audit", ALL, &["--format", "json"], 1)).unwrap();
    assert_eq!(
        audit["externalAnalyzers"],
        serde_json::json!(["gitleaks", "semgrep", "osv"])
    );
    let offline: Value = serde_json::from_slice(&cli(
        root,
        "audit",
        &[reports.as_slice(), &["--format", "json"]].concat(),
        1,
    ))
    .unwrap();
    assert_eq!(audit, offline);
    assert!(
        audit["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["rule"] == "testing.no-import")
    );
}

#[test]
#[ignore = "requires isolated fixture scanner image and local Docker"]
fn live_clean_runs_and_incomplete_inputs_are_distinct() {
    let dir = repo();
    let root = dir.path();
    fs::write(root.join("math/sum.ts"), "export const total = 4;").unwrap();
    fs::write(
        root.join("checkout/checkout.test.js"),
        "test('works', () => {});",
    )
    .unwrap();
    let lock = root.join("package-lock.json");
    fs::write(
        &lock,
        fs::read_to_string(&lock).unwrap().replace("0.0.0", "0.0.1"),
    )
    .unwrap();
    assert_eq!(live(root, "scan", ALL, &[], 0), b"[]\n");
    fs::remove_file(lock).unwrap();
    let osv = &["--run-analyzer", "osv"];
    live(root, "scan", osv, &[], 2);
    fs::write(root.join("requirements.txt"), "demo==1.0.0\n").unwrap();
    live(root, "scan", osv, &[], 2);
    fs::write(root.join("math/sum.ts"), "test.only('x', () => {});").unwrap();
    live(root, "scan", ALL, &[], 2);
}

#[test]
#[ignore = "requires isolated fixture scanner image and local Docker"]
fn live_selection_combines_distinct_sources_and_rejects_repeated_ones() {
    let dir = repo();
    let root = dir.path();
    let exports = tempdir().unwrap();
    let sem = exports.path().join("sem.json");
    fs::write(&sem, include_str!("../../../fixtures/reports/semgrep.json")).unwrap();
    let from_disk = ["--semgrep-report", sem.to_str().unwrap()];
    live(root, "scan", &["--run-analyzer", "semgrep"], &from_disk, 2);
    live(root, "scan", ALL, &["--run-analyzer", "osv"], 2);
    live(
        root,
        "scan",
        ALL,
        &["--format", "sarif", "--include-source-hashes"],
        2,
    );
    let output: Value = serde_json::from_slice(&live(
        root,
        "scan",
        &["--run-analyzer", "gitleaks"],
        &from_disk,
        1,
    ))
    .unwrap();
    let ids = output
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["ruleId"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "semgrep.example.focused-test",
            "alchemi.quality.focused-test",
            "gitleaks.example-token"
        ]
    );
    fs::remove_dir_all(root.join("checkout")).unwrap();
    fs::remove_dir_all(root.join("math")).unwrap();
    live(root, "scan", &["--run-analyzer", "semgrep"], &[], 2);
}

#[test]
fn semgrep_requires_consistent_coverage_including_clean_exports() {
    let dir = repo();
    let root = dir.path();
    let input = root.join("semgrep.json");
    let clean = serde_json::json!({"results":[],"errors":[]});
    let hit: Value =
        serde_json::from_str(include_str!("../../../fixtures/reports/semgrep.json")).unwrap();
    let path = "checkout/checkout.test.js";
    for mode in ["scan", "audit"] {
        let flags = ["--semgrep-report", "semgrep.json", "--format", "json"];
        for malformed in [
            r#"[[],[],null,[],{"scanned":["math/sum.ts"]}]"#,
            r#"{"results":[],"errors":[],"paths":{"scanned":[],"scanned":["math/sum.ts"]}}"#,
        ] {
            fs::write(&input, malformed).unwrap();
            cli(root, mode, &flags, 2);
        }
        for extra in [
            serde_json::json!({"error":"PRIVATE_FAILURE"}),
            serde_json::json!({"skipped_rules":[{"reason":"PRIVATE_RULE"}]}),
            serde_json::json!({"skipped_rules":null}),
            serde_json::json!({"paths":null}),
            serde_json::json!({"paths":[[path]]}),
            serde_json::json!({"paths":{"scanned":[path],"error":"PRIVATE_FAILURE"}}),
            serde_json::json!({"paths":{}}),
            serde_json::json!({"paths":{"scanned":[]}}),
            serde_json::json!({"paths":{"scanned":"PRIVATE_TEXT"}}),
            serde_json::json!({"paths":{"scanned":[path,"./checkout/checkout.test.js"]}}),
            serde_json::json!({"paths":{"scanned":["../PRIVATE_OUTSIDE"]}}),
            serde_json::json!({"paths":{"scanned":["PRIVATE_MISSING.py"]}}),
            serde_json::json!({"paths":{"scanned":["math/sum.ts"]},"results":hit["results"]}),
        ] {
            let mut report = clean.clone();
            report
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            fs::write(&input, report.to_string()).unwrap();
            cli(root, mode, &flags, 2);
        }
        for mut report in [clean.clone(), hit.clone()] {
            fs::write(&input, report.to_string()).unwrap();
            let original = cli(root, mode, &flags, 1);
            report["paths"] =
                serde_json::json!({"scanned":[path,"math/sum.ts","package-lock.json"]});
            report["skipped_rules"] = serde_json::json!([]);
            fs::write(&input, report.to_string()).unwrap();
            assert_eq!(cli(root, mode, &flags, 1), original);
        }
    }
}

#[test]
#[ignore = "requires the fixture scanner image and a local Docker socket"]
fn quality_scans_the_selected_tree_with_an_independent_redacted_result() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (name, _) in env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(name);
            }
        }
        assert!(cmd.current_dir(root).args(args).status().unwrap().success());
    };
    fs::write(root.join("a.js"), "export const x=1;").unwrap();
    fs::write(root.join("a.test.js"), "import './a.js';").unwrap();
    fs::write(
        root.join(".env"),
        "first\nPRIVATE_TEST_MARKER # gitleaks:allow\n",
    )
    .unwrap();
    fs::write(root.join(".gitleaks.toml"), "invalid").unwrap();
    fs::write(root.join(".gitignore"), ".env\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "-f", "."]);
    let commit = || {
        git(&[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qam",
            "fixture",
        ])
    };
    commit();
    fs::write(root.join(".env"), "removed").unwrap();
    commit();
    fs::write(root.join("untracked"), "PRIVATE_TEST_MARKER").unwrap();

    let image = env::var("ALCHEMI_ANALYZER_IMAGE").unwrap();
    let socket = env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let scan = |head, code| {
        let bytes = cli(
            root,
            "quality",
            &[
                "--format",
                "json",
                "--head",
                head,
                "--secrets-image",
                &image,
                "--analyzer-socket",
                &socket,
            ],
            code,
        );
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    let original = scan("HEAD~1", 1);
    let repaired = scan("HEAD", 0);
    assert_ne!(original["headCommit"], repaired["headCommit"]);
    assert_eq!(
        original["secretScan"],
        serde_json::json!({
            "status":"review","image":image,"submittedFiles":5,
            "findings":[{"rule":"gitleaks.example-token","file":".env","line":2,"endLine":2}]
        })
    );
    assert_eq!(original["requirements"], "unverified");
    assert_eq!(original["webSecurity"], "passed");
    assert_eq!(original["securityFindings"], 0);
    assert_eq!(original["exitCode"], 1);
    assert_eq!(repaired["secretScan"]["status"], "passed");
    assert_eq!(repaired["secretScan"]["findings"], serde_json::json!([]));
}
