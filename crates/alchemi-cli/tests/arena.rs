use serde_json::Value;
use std::process::Command;

#[test]
fn embedded_arena_is_independent_of_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".alchemi.toml"), "malformed").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(dir.path())
        .args(["arena", "run"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let data: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(data["corpus"], "web-seed-v1");
    assert_eq!(data["summary"]["matched"], 13);
    assert_eq!(data["summary"]["precision"], 1.0);
    assert_eq!(data["summary"]["recall"], 1.0);
    assert_eq!(data["falsePositivesPerKloc"], 0.0);
    assert_eq!(data["rules"].as_object().unwrap().len(), 8);
    assert_eq!(data["files"], 5);
    assert_eq!(
        data["corpusId"],
        "53a753108b66a3f377f97dafc374d50347046dd5c181cfe40468011056081f0b"
    );
    assert_eq!(data["lines"], 43);
    assert_eq!(data["latencyUs"]["runs"], 21);
    assert!(data["differences"].as_array().unwrap().is_empty());
    assert!(
        data["latencyUs"]["p95"].as_u64().unwrap() >= data["latencyUs"]["p50"].as_u64().unwrap()
    );
    assert!(
        !String::from_utf8(result.stdout)
            .unwrap()
            .contains("PRIVATE_")
    );
}

fn run(args: &[&str]) -> std::process::Output {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".alchemi.toml"), "invalid").unwrap();
    Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(dir.path())
        .args(["arena", "run"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn observed_locations_are_opt_in_and_match_each_static_corpus() {
    for (flags, count) in [
        (vec!["--observations"], 13),
        (vec!["--specialists", "--observations"], 8),
        (vec!["--rust", "--observations"], 5),
    ] {
        let out = run(&flags);
        assert!(out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        let hits = report["observations"].as_array().unwrap();
        assert_eq!(hits.len(), count);
        for hit in hits {
            assert_eq!(hit.as_object().unwrap().len(), 3);
            assert!(hit["line"].as_u64().unwrap() > 0);
            assert!(hit["file"].is_string());
            assert!(report["rules"][hit["rule"].as_str().unwrap()].is_object());
        }
    }
    let report: Value = serde_json::from_slice(&run(&[]).stdout).unwrap();
    assert!(report.get("observations").is_none());
}

fn assert_static_reference(report: &Value, baseline: &Value) {
    for field in [
        "version",
        "corpus",
        "corpusId",
        "files",
        "lines",
        "observations",
        "summary",
        "rules",
        "differences",
        "falsePositivesPerKloc",
    ] {
        assert_eq!(report[field], baseline[field], "{field}");
    }
}

#[test]
fn rust_arena_pins_both_review_rules_and_their_controls() {
    let output = run(&["--rust", "--observations"]);
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let baseline: Value =
        serde_json::from_str(include_str!("../../../docs/arena-rust.json")).unwrap();
    assert_static_reference(&report, &baseline);
    assert_eq!(report["corpus"], "rust-tests-v1");
    assert_eq!(
        report["corpusId"],
        "1de0277328c329cb596a2cf539f700ebdec195d072995b875b662fb4046cfb81"
    );
    assert_eq!(report["rules"]["testing.early-success"]["matched"], 3);
    assert_eq!(report["rules"]["testing.zero-fallback"]["matched"], 2);
    assert_eq!(report["falsePositivesPerKloc"], 0.0);
    assert_eq!(report["latencyUs"]["runs"], 21);
    let plain: Value = serde_json::from_slice(&run(&["--rust"]).stdout).unwrap();
    assert!(plain.get("observations").is_none());
    let both = run(&["--rust", "--specialists"]);
    assert_eq!(both.status.code(), Some(2));
    assert!(both.stdout.is_empty());
}

#[test]
fn incomplete_runner_settings_and_mixed_modes_cannot_produce_a_score() {
    let image = format!("sha256:{}", "a".repeat(64));
    let flags = [
        "--repairs",
        "--node-image",
        &image,
        "--python-image",
        &image,
        "--docker-socket",
        "/missing/docker.sock",
    ];
    for invalid in ["--specialists", "--observations", "--rust", "--jest"] {
        let mut both = flags.to_vec();
        both.push(invalid);
        let result = run(&both);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
    for args in [&flags[..1], &flags[1..], &flags[..5], &flags[..]] {
        let result = run(args);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}

#[test]
#[ignore = "requires a Docker socket and pinned Node and Python images"]
fn generated_fixes_must_survive_an_independent_contract_and_negative_control() {
    let output = run(&[
        "--repairs",
        "--node-image",
        &std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap(),
        "--python-image",
        &std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap(),
        "--docker-socket",
        &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["corpusId"],
        "dc1e6523ad50c7b5f56378a61977f0b4468de03f24be51803f341ce1694475f7"
    );
    assert_eq!(report["summary"]["eligible"], 3);
    assert_eq!(report["summary"]["verified"], 3);
    assert_eq!(report["control"], "overfit-rejected");
    assert_eq!(report["cases"].as_array().unwrap().len(), 3);
    for row in report["cases"].as_array().unwrap() {
        assert_eq!(row["verified"], true);
        assert_eq!(row["patchId"].as_str().unwrap().len(), 64);
        assert_ne!(row["baselineId"], row["holdoutBaselineId"]);
    }
    let text = String::from_utf8(output.stdout).unwrap();
    for hidden in ["diff --git", "subtotal", "tickets.py", "postage.mjs"] {
        assert!(!text.contains(hidden));
    }
}

#[test]
fn jest_labels_include_every_upstream_suite_and_keep_misses_visible() {
    let output = run(&["--jest", "--observations"]);
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let baseline: Value =
        serde_json::from_str(include_str!("../../../docs/arena-jest.json")).unwrap();
    assert_static_reference(&report, &baseline);
    assert_eq!(report["attribution"], baseline["attribution"]);
    assert_eq!(
        report["corpusId"],
        "d4c5159151a96bd18d69f0ebdd9d8ca73b9144322ffadb2654866ca9b8c3256b"
    );
    assert_eq!(report["corpus"], "jest-focus-v1");
    assert_eq!(report["files"], 39);
    assert_eq!(report["lines"], 54);
    assert_eq!(report["summary"]["matched"], 25);
    assert_eq!(report["summary"]["falseNegatives"], 1);
    assert_eq!(report["summary"]["falsePositives"], 0);
    assert_eq!(
        report["differences"],
        serde_json::json!([{"missing":{
            "file":"globals-invalid-02.test.js", "line":1, "rule":"alchemi.quality.focused-test"
        }}])
    );
    assert_eq!(report["latencyUs"]["runs"], 21);
    assert!(
        report["attribution"]["license"]
            .as_str()
            .unwrap()
            .contains("Jonathan Kim")
    );
    let plain = run(&["--jest"]);
    assert_eq!(plain.status.code(), Some(1));
    let plain: Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert!(plain.get("observations").is_none());
    for flag in ["--rust", "--specialists"] {
        let both = run(&["--jest", flag]);
        assert_eq!(both.status.code(), Some(2));
        assert!(both.stdout.is_empty());
    }
}
