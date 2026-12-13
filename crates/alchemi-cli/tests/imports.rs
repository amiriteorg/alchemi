use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

const SARIF: &str = include_str!("../../../fixtures/reports/review.sarif");
const REVIEWS: &str = include_str!("../../../fixtures/reports/reviews.json");
const BOTH: &[&str] = &[
    "--sarif-report",
    "in.sarif",
    "--github-reviews",
    "reviews.json",
];

fn cmd(root: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

fn git(root: &Path, args: &[&str]) -> String {
    let r = cmd(root, "git").args(args).output().unwrap();
    assert!(r.status.success(), "{:?}", r.stderr);
    String::from_utf8(r.stdout).unwrap().trim().into()
}

fn run(root: &Path, mode: &str, args: &[&str], code: i32) -> String {
    let out = cmd(root, env!("CARGO_BIN_EXE_alchemi"))
        .arg(mode)
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stdout.contains("PRIVATE_") && !stderr.contains("PRIVATE_"));
    assert_eq!(out.status.code(), Some(code), "{stderr} {stdout}");
    stdout
}

fn json_run(root: &Path, mode: &str, args: &[&str], code: i32) -> Value {
    let out = run(root, mode, &[args, &["--format", "json"]].concat(), code);
    serde_json::from_str(&out).unwrap()
}

fn prepare() -> TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("math")).unwrap();
    fs::write(
        root.join("math/sum.ts"),
        include_str!("../../../fixtures/math/sum.ts"),
    )
    .unwrap();
    fs::write(root.join("in.sarif"), SARIF).unwrap();
    dir
}

fn checkout() -> TempDir {
    let dir = prepare();
    let p = dir.path();
    git(p, &["init", "-q"]);
    git(p, &["add", "math/sum.ts"]);
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture",
        ],
    );
    let head = git(p, &["rev-parse", "HEAD"]);
    fs::write(
        p.join("reviews.json"),
        REVIEWS.replace(&"0".repeat(40), &head),
    )
    .unwrap();
    dir
}

#[test]
fn shared_lines_preserve_each_source_without_turning_comments_into_blockers() {
    let dir = checkout();
    let p = dir.path();
    let original = json_run(p, "audit", &[], 2);
    assert!(original.get("reviewInputs").is_none());
    let a = json_run(p, "audit", BOTH, 1);
    assert_eq!(a["snapshotId"], original["snapshotId"]);
    assert_eq!(a["externalAnalyzers"], json!(["sarif", "github"]));
    assert_eq!(a["summary"]["blockers"], 1);
    let inputs = &a["reviewInputs"];
    assert_eq!(inputs["revision"], git(p, &["rev-parse", "HEAD"]));
    assert_eq!(inputs["sarifFindings"], 1);
    assert_eq!(inputs["comments"], 2);
    let group = inputs["overlaps"][0].as_array().unwrap();
    let rules: Vec<_> = group
        .iter()
        .map(|n| {
            a["issues"][n.as_u64().unwrap() as usize]["rule"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(
        rules,
        [
            "sarif.Snyk%20Code.javascript/SyntheticRule",
            "alchemi.quality.debugger",
            "github.coderabbit",
            "github.greptile"
        ]
    );
    assert!(run(p, "audit", BOTH, 1).contains("Same line"));
    assert!(
        run(p, "audit", &[BOTH, &["--format", "html"]].concat(), 1)
            .contains("security score 7.1/10")
    );
    let comments = json_run(p, "audit", &BOTH[2..], 2);
    assert_eq!(comments["summary"]["blockers"], 0);
    assert_eq!(comments["verdict"], "incomplete");
    assert_ne!(inputs["id"], comments["reviewInputs"]["id"]);
    let rows = json_run(p, "scan", BOTH, 1);
    assert_eq!(rows.as_array().unwrap().len(), 4);
    let by_rule = |rule: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|f| f["ruleId"] == rule)
            .unwrap()
    };
    assert_eq!(by_rule("github.greptile")["location"]["endLine"], 4);
    let imported = by_rule("sarif.Snyk%20Code.javascript/SyntheticRule");
    assert_eq!(imported["severity"], "high");
    assert_eq!(imported["category"], "security");
    assert_eq!(
        json_run(p, "scan", &[BOTH, &["--diff", "HEAD"]].concat(), 0),
        json!([])
    );
    let export = run(p, "scan", &[BOTH, &["--format", "sarif"]].concat(), 1);
    fs::write(p.join("out.sarif"), export).unwrap();
    let imported = json_run(p, "scan", &["--sarif-report", "out.sarif"], 1);
    assert_eq!(imported.as_array().unwrap().len(), 5);
}

#[test]
fn reject_stale_ambiguous_and_untracked_comments_even_when_the_index_looks_clean() {
    let dir = checkout();
    let p = dir.path();
    let path = p.join("reviews.json");
    let valid: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    fs::write(p.join("other.ts"), "one\ntwo\nthree\n").unwrap();
    for (key, bad) in [
        ("commit_id", json!("0".repeat(40))),
        ("line", Value::Null),
        ("side", json!("LEFT")),
        ("in_reply_to_id", json!(321)),
        ("id", json!(102)),
        ("path", json!("../other.ts")),
        ("path", json!("other.ts")),
        ("line", json!(600)),
        ("start_line", json!(4)),
        ("subject_type", json!("file")),
        ("start_side", json!("LEFT")),
    ] {
        let mut v = valid.clone();
        v[0][key] = bad;
        fs::write(&path, v.to_string()).unwrap();
        assert!(run(p, "scan", BOTH, 2).is_empty(), "{key}");
    }
    fs::write(&path, valid.to_string()).unwrap();
    git(p, &["update-index", "--assume-unchanged", "math/sum.ts"]);
    fs::write(p.join("math/sum.ts"), "// one\n// two\n// three\n// four\n").unwrap();
    assert!(git(p, &["diff", "--name-only", "HEAD"]).is_empty());
    assert!(run(p, "audit", BOTH, 2).is_empty());
    assert!(run(p, "scan", &[BOTH, &["--diff", "HEAD"]].concat(), 2).is_empty());
}

#[test]
fn sarif_errors_cannot_return_partial_results() {
    let dir = prepare();
    let p = dir.path();
    let original: Value = serde_json::from_str(SARIF).unwrap();
    let check = |v: &Value| {
        fs::write(p.join("bad.sarif"), v.to_string()).unwrap();
        assert!(
            run(
                p,
                "scan",
                &["--sarif-report", "in.sarif", "--sarif-report", "bad.sarif"],
                2
            )
            .is_empty()
        );
    };
    for (key, value) in [
        ("/version", json!("2.0.0")),
        ("/runs", json!([])),
        ("/runs/0/invocations/0/executionSuccessful", json!(false)),
        ("/runs/0/results/0/ruleIndex", json!(3)),
        ("/runs/0/results/0/ruleId", json!("other")),
        ("/runs/0/results/0/locations", json!([])),
        (
            "/runs/0/tool/driver/rules/0/properties/security-severity",
            json!("NaN"),
        ),
        (
            "/runs/0/results/0/locations/0/physicalLocation/region/startLine",
            json!(9),
        ),
    ] {
        let mut v = original.clone();
        *v.pointer_mut(key).unwrap() = value;
        check(&v);
    }
    fs::write(p.join(".ignore"), "ignore.ts\n").unwrap();
    fs::write(p.join("ignore.ts"), "1\n2\n3\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("math/sum.ts", p.join("link.ts")).unwrap();
    for uri in [
        "ignore.ts",
        "link.ts",
        "missing.ts",
        "%2e%2e/math/sum.ts",
        "https://example.invalid/PRIVATE_URL",
        "file://elsewhere/math/sum.ts",
        "math/sum.ts%00",
        "math/sum.ts?PRIVATE_QUERY",
        "%xx",
        "//private",
    ] {
        let mut v = original.clone();
        v["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] =
            json!(uri);
        check(&v);
    }
    let mut v = original.clone();
    v["runs"][0]["invocations"][0]["toolExecutionNotifications"] =
        json!([{"level":"error","message":{"text":"PRIVATE_BODY"}}]);
    check(&v);
    check(&original);
    assert!(run(p, "audit", &["--draft", "--sarif-report", "in.sarif"], 2).is_empty());
}

#[test]
fn decoded_uris_default_levels_and_multiple_runs_are_reproducible() {
    let dir = prepare();
    let p = dir.path();
    fs::write(p.join("a #.txt"), "OK\n").unwrap();
    let mut v: Value = serde_json::from_str(SARIF).unwrap();
    let first = &mut v["runs"][0];
    first["results"][0]["locations"][0]["physicalLocation"] =
        json!({"artifactLocation":{"uri":"a%20%23.txt"},"region":{"startLine":1}});
    first["results"][0]
        .as_object_mut()
        .unwrap()
        .remove("ruleId");
    first["tool"]["driver"]["rules"][0]["properties"] = json!({});
    first["tool"]["driver"]["rules"][0]["defaultConfiguration"]["level"] = json!("error");
    let mut second = first.clone();
    second["results"][0]["ruleId"] = json!("javascript/SyntheticRule");
    second["results"][0]["ruleIndex"] = json!(-1);
    second["results"][0]["level"] = json!("note");
    v["runs"].as_array_mut().unwrap().push(second);
    fs::write(p.join("extra.sarif"), v.to_string()).unwrap();
    let args = &[
        "--sarif-report",
        "extra.sarif",
        "--sarif-report",
        "in.sarif",
    ];
    let rows = json_run(p, "scan", args, 1);
    assert_eq!(rows[0]["location"]["file"], "a #.txt");
    assert_eq!(rows[0]["severity"], "high");
    assert_eq!(rows[1]["severity"], "low");
    assert_ne!(rows[0]["id"], rows[1]["id"]);
    let audit = json_run(p, "audit", args, 1);
    assert_eq!(audit["reviewInputs"]["sarifReports"], 2);
    assert_eq!(audit["reviewInputs"]["sarifFindings"], 3);
    assert_eq!(
        audit["reviewInputs"]["overlaps"].as_array().unwrap().len(),
        1
    );
    assert_eq!(audit, json_run(p, "audit", args, 1));
    let id = audit["reviewInputs"]["id"].as_str().unwrap();
    let pinned = [args.as_slice(), &["--review-id", id]].concat();
    assert_eq!(audit, json_run(p, "audit", &pinned, 1));
    assert_eq!(rows, json_run(p, "scan", &pinned, 1));
    assert!(run(p, "audit", &["--review-id", id], 2).is_empty());
    fs::write(
        p.join("in.sarif"),
        SARIF.replace("PRIVATE_MESSAGE", "PRIVATE_CHANGED"),
    )
    .unwrap();
    assert!(run(p, "audit", &pinned, 2).is_empty());
    fs::write(p.join("in.sarif"), SARIF).unwrap();
    fs::write(p.join("a #.txt"), "changed\n").unwrap();
    assert!(run(p, "scan", &pinned, 2).is_empty());
    assert!(run(p, "audit", &pinned, 2).is_empty());
    assert_ne!(
        audit["reviewInputs"]["id"],
        json_run(p, "audit", args, 1)["reviewInputs"]["id"]
    );
}

#[test]
fn review_challenges_reject_stale_mixed_or_invalid_inputs_before_running() {
    let dir = checkout();
    let p = dir.path();
    let image = format!("sha256:{}", "0".repeat(64));
    let args = &[
        "--sandbox-image",
        &image,
        "--docker-socket",
        "/tmp/no-engine.sock",
    ][..];
    let audit = json_run(p, "audit", BOTH, 1);
    let id = audit["reviewInputs"]["id"].as_str().unwrap();
    let report = json_run(
        p,
        "challenge",
        &[BOTH, args, &["--review-id", id]].concat(),
        2,
    );
    assert_eq!(report["review"]["id"], id);
    assert_eq!(report["verdict"], "incomplete");
    assert_eq!(report["review"]["targets"].as_array().unwrap().len(), 3);
    assert!(
        report["review"]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|target| target["available"].is_null() && target["trials"] == json!([]))
    );
    assert_eq!(report["review"]["targets"][2]["endLine"], 4);
    for mode in ["challenge", "strengthen"] {
        for extra in [
            vec!["--review-id", "stale"],
            vec!["--diff", "HEAD"],
            vec!["--github-reviews", "other.json"],
        ] {
            assert!(run(p, mode, &[BOTH, args, &extra].concat(), 2).is_empty());
        }
        assert!(run(p, mode, &[args, &["--review-id", id]].concat(), 2).is_empty());
    }
    for flag in ["--draft", "--expand-tables"] {
        assert!(run(p, "audit", &[BOTH, &[flag]].concat(), 2).is_empty());
    }
    fs::write(p.join("in.sarif"), format!("{SARIF}\n")).unwrap();
    assert!(
        run(
            p,
            "challenge",
            &[BOTH, args, &["--review-id", id]].concat(),
            2
        )
        .is_empty()
    );
    fs::write(p.join("math/sum.ts"), "// changed\n".repeat(5)).unwrap();
    assert!(
        run(
            p,
            "strengthen",
            &[BOTH, args, &["--format", "patch"]].concat(),
            2
        )
        .is_empty()
    );
}
