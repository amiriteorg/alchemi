mod parts;

use parts::{Repo, change};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::LazyLock};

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

/// This one takes longer than the others.
static TEAMS: LazyLock<Value> = LazyLock::new(|| report(&["--parts", "--observations"]));

fn report(args: &[&str]) -> Value {
    let out = run(args);
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn observed_locations_are_opt_in_and_match_each_static_corpus() {
    for (report, count) in [
        (&report(&["--observations"]), 13),
        (&report(&["--specialists", "--observations"]), 8),
        (&report(&["--rust", "--observations"]), 5),
        (&*TEAMS, 10),
    ] {
        let hits = report["observations"].as_array().unwrap();
        assert_eq!(hits.len(), count);
        for hit in hits {
            assert_eq!(hit.as_object().unwrap().len(), 3);
            assert!(hit["line"].as_u64().unwrap() > 0);
            assert!(hit["file"].is_string());
            assert!(report["rules"][hit["rule"].as_str().unwrap()].is_object());
        }
    }
    assert!(report(&[]).get("observations").is_none());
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
    let modes = ["--specialists", "--rust", "--jest", "--parts", "--cargo"];
    for invalid in modes.into_iter().chain(["--observations"]) {
        let mut both = flags.to_vec();
        both.push(invalid);
        let result = run(&both);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
    for (index, one) in modes.iter().enumerate() {
        for other in &modes[..index] {
            let result = run(&[one, other]);
            assert_eq!(result.status.code(), Some(2), "{one} {other}");
            assert!(result.stdout.is_empty());
        }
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

/// A workspace with one defect at a time. Two of them are in calls that the
/// rules do not know.
#[test]
fn rust_packages_pin_every_planted_defect_and_both_misses() {
    let output = run(&["--cargo", "--observations"]);
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let baseline: Value =
        serde_json::from_str(include_str!("../../../docs/arena-cargo.json")).unwrap();
    assert_static_reference(&report, &baseline);
    assert_eq!(report["corpus"], "cargo-seed-v1");
    assert_eq!(
        report["corpusId"],
        "c615d7d147639449f2f2e436669cf0d82c6a515b9b9e5be608cc559443651b5c"
    );
    let rules = report["rules"].as_object().unwrap();
    let counts = rules.iter().map(|(rule, one)| {
        let count = |key: &str| one[key].as_u64().unwrap();
        let [matched, missed] = ["matched", "falseNegatives"].map(count);
        (&**rule, matched, missed)
    });
    assert_eq!(
        counts.collect::<Vec<_>>(),
        [
            ("cargo.missing-feature", 5, 0),
            ("cargo.undeclared-feature", 5, 0),
            ("cargo.ungated-dependency", 3, 0),
            ("quality.dropped-error", 3, 1),
            ("quality.panic-on-error", 4, 1),
            ("quality.unexplained-unsafe", 3, 0),
            ("quality.unsafe-contract", 2, 0),
        ]
    );
    assert_eq!(report["summary"]["falsePositives"], 0);
    assert_eq!(report["latencyUs"]["runs"], 21);
}

#[test]
fn a_review_finds_the_same_defects_in_a_real_repository() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/arena/cargo");
    let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
    let text = read("workspace.txt");
    let clean = unpack(&text);
    let files = clean.iter().map(|(path, text)| (*path, &**text));
    let repo = Repo::new(&files.collect::<Vec<_>>());
    let seeds: Value = serde_json::from_str(&read("seeds.json")).unwrap();
    let mut found = vec![];
    for seed in seeds.as_array().unwrap() {
        let mut files = BTreeMap::new();
        for change in seed["changes"].as_array().unwrap() {
            let [file, from, to] = ["file", "from", "to"].map(|key| change[key].as_str().unwrap());
            let text = files.entry(file).or_insert_with(|| clean[file].clone());
            *text = text.replace(from, to);
        }
        let id = seed["id"].as_str().unwrap();
        repo.git(&["checkout", "-q", "-B", "seed", "main"]);
        let files = files.iter().map(|(path, text)| (*path, &**text));
        let report = change(&repo, &files.collect::<Vec<_>>());
        for finding in report["findings"].as_array().unwrap() {
            let file = format!("{id}/{}", finding["file"].as_str().unwrap());
            found.push(json!({"file": file, "rule": finding["rule"], "line": finding["line"]}));
        }
    }
    let published = include_str!("../../../docs/arena-cargo.json");
    let published: Value = serde_json::from_str(published).unwrap();
    let ordered = |hits: &[Value]| {
        let mut hits: Vec<_> = hits.iter().map(Value::to_string).collect();
        hits.sort();
        hits
    };
    let wanted = published["observations"].as_array().unwrap();
    assert_eq!(ordered(&found), ordered(wanted));
}

fn published() -> Value {
    serde_json::from_str(include_str!("../../../docs/arena-parts.json")).unwrap()
}

#[test]
fn recorded_team_runs_pin_every_planted_defect_and_nothing_else() {
    let report = &*TEAMS;
    assert_static_reference(report, &published());
    assert_eq!(report["corpus"], "team-runs-v1");
    assert_eq!(
        report["corpusId"],
        "b719f31fdccd7ee678b6a5cbaf0982656306bd22b36033c1ee69bd7e74fcc5fc"
    );
    assert_eq!(report["files"], 40);
    assert_eq!(report["lines"], 5055);
    assert_eq!(report["latencyUs"]["runs"], 21);
    let rules = report["rules"].as_object().unwrap();
    let matched = rules
        .iter()
        .map(|(rule, counts)| (&**rule, counts["matched"].as_u64()));
    assert_eq!(
        matched.collect::<Vec<_>>(),
        [
            ("parts.open-stub", Some(5)),
            ("parts.private-import", Some(3)),
            ("parts.untested-contract", Some(2)),
        ]
    );
    assert_eq!(report["summary"]["falsePositives"], 0);
    assert_eq!(report["summary"]["falseNegatives"], 0);
}

/// The files of a recorded step, each below a line with its path.
fn unpack(text: &str) -> BTreeMap<&str, String> {
    let mut files = BTreeMap::new();
    let mut open = "";
    for line in text.split_inclusive('\n') {
        let path = line
            .strip_prefix("-- ")
            .and_then(|path| path.strip_suffix(" --\n"));
        if let Some(path) = path {
            open = path;
        }
        let file: &mut String = files.entry(open).or_default();
        file.push_str(if path.is_none() { line } else { "" });
    }
    files
}

/// Rebuild a recorded run as a repository and ask the gate about each step.
fn ask_the_gate(name: &str) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = folder.join("../../fixtures/arena/parts").join(name);
    let run = fs::read_to_string(folder.join("run.json")).unwrap();
    let plan = &serde_json::from_str::<Value>(&run).unwrap()["plan"];
    let text = plan.to_string();
    let parts = plan["parts"].as_array().unwrap().iter();
    let parts: Vec<_> = parts.map(|part| part["id"].as_str().unwrap()).collect();
    let read =
        |kind: &str, step: &str| fs::read_to_string(folder.join(format!("{kind}/{step}.txt")));
    let mut found = vec![];
    for variant in ["recorded", "seeded"] {
        let repo = Repo::new(&[]);
        let commit = |texts: Vec<String>| {
            for (file, text) in texts.iter().flat_map(|text| unpack(text)) {
                let path = repo.path().join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            repo.commit(&[])
        };
        let step = |step: &str| read("steps", step).unwrap();
        let seed = |step: &str| read("seeds", step).ok().filter(|_| variant == "seeded");
        let base = commit(vec![step("base")]);
        let mut ask = |head: &str, owner: &str, more: &[&str]| {
            let args = ["--base", &base, "--owner", owner, "--plan", &text];
            let report = repo.gate(&[&args[..], more].concat());
            for task in report["tasks"].as_array().unwrap() {
                let [owner, rule, file] =
                    ["owner", "rule", "file"].map(|key| task[key].as_str().unwrap());
                if rule.starts_with("parts.") {
                    let file = format!("{name}/{variant}/{head}/{owner}/{file}");
                    found.push(json!({"file": file, "rule": rule, "line": task["line"]}));
                }
            }
        };
        let scaffold = format!("scaffold={}", commit(vec![step("scaffold")]));
        let mut origins = vec![scaffold.clone()];
        for part in &parts {
            repo.git(&["checkout", "-q", "-b", part, "main"]);
            let texts = [Some(step(part)), seed(part)];
            origins.push(format!(
                "{part}={}",
                commit(texts.into_iter().flatten().collect())
            ));
            ask(part, part, &["--since", &scaffold]);
        }
        repo.git(&["checkout", "-q", "-b", "whole", "main"]);
        for part in &parts {
            repo.git(&["merge", "-q", "--no-ff", "-m", "merge", part]);
        }
        // Nobody repaired a seed in the last step.
        let seeds = parts.iter().chain(&["whole"]).filter_map(|part| seed(part));
        commit([step("whole")].into_iter().chain(seeds).collect());
        let origins = origins.iter().flat_map(|origin| ["--origin", origin]);
        ask("whole", "integration", &origins.collect::<Vec<_>>());
    }
    let published = published();
    let mut wanted: Vec<_> = published["observations"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    wanted.retain(|hit| hit["file"].as_str().unwrap().starts_with(name));
    assert_eq!(wanted.len(), 5);
    found.sort_by_key(|hit| [hit["file"].to_string(), hit["rule"].to_string()]);
    wanted.sort_by_key(|hit| [hit["file"].to_string(), hit["rule"].to_string()]);
    assert_eq!(found.iter().collect::<Vec<_>>(), wanted);
}

#[test]
fn the_gate_gives_the_same_answers_about_a_real_repository() {
    ask_the_gate("billing-kit");
}

#[test]
fn the_gate_gives_the_same_answers_about_a_real_python_repository() {
    ask_the_gate("jobwatch");
}
