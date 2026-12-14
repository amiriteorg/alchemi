mod history;
use history::{command, commit, git, project};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const PRICE: &str = include_str!("../../../fixtures/bisect/contract.json");
const GOOD: &str = include_str!("../../../fixtures/test-replay/base/price.mjs");
const TEST: &str = include_str!("../../../fixtures/test-replay/base/test/price.test.mjs");
const BIN: &str = env!("CARGO_BIN_EXE_alchemi");

fn checked(c: &mut Command, code: i32) -> String {
    let out = c.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(code), "{text} {err}");
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    text
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn run(p: &Path, args: &[&str], code: i32) -> Value {
    let out = checked(
        command(p, BIN)
            .args(["quarantine"])
            .args(args)
            .args(["--store", "../notes"]),
        code,
    );
    serde_json::from_str(&out).unwrap()
}

#[test]
fn rejects_checkout_state_unknown_ids_and_malformed_records() {
    let dir = project(PRICE);
    let p = &dir.path().join("repo");
    fs::create_dir(dir.path().join("notes")).unwrap();
    assert_eq!(run(p, &["list"], 0)["entries"], serde_json::json!([]));
    checked(
        command(p, BIN).args(["quarantine", "list", "--store", "."]),
        2,
    );
    checked(
        command(p, BIN).args([
            "quarantine",
            "release",
            "--store",
            "../notes",
            "--id",
            "../escape",
        ]),
        2,
    );
    assert!(!dir.path().join("escape.released").exists());
    fs::write(dir.path().join("notes/invalid.json"), "{}").unwrap();
    checked(
        command(p, BIN).args(["quarantine", "list", "--store", "../notes"]),
        2,
    );
}

#[cfg(unix)]
mod controlled {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // Fixed transport replies provide reproducible flips without depending
    // on guest timing. The stub consumes JSON and executes no project code.
    fn setup() -> tempfile::TempDir {
        let dir = project(PRICE);
        let p = &dir.path().join("repo");
        fs::create_dir(dir.path().join("notes")).unwrap();
        fs::write(p.join("price.test.mjs"), "// PRIVATE_TEST\n").unwrap();
        commit(p, "price.mjs", GOOD);
        let docker = dir.path().join("docker");
        fs::write(
            &docker,
            r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
body=$(cat)
case "$body" in
  *'"args":'*) printf '{"values":[%s],"durations":[1]}' "$(cat result)"; exit 0 ;;
esac
reply=$(head -n1 queue)
tail -n +2 queue > next
mv next queue
printf '%s' "$reply"
"#,
        )
        .unwrap();
        fs::set_permissions(docker, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join("result"), "40").unwrap();
        dir
    }

    fn stub(p: &Path, sequence: &str, args: &[&str], code: i32) -> String {
        let root = p.parent().unwrap();
        let data = sequence
            .chars()
            .map(|state| {
                let mut reply =
                    serde_json::json!({"id":"a".repeat(64),"collected":2,"failed":0,"skipped":0});
                match state {
                    'b' | 'c' => {
                        reply["failed"] = 1.into();
                        reply["failureId"] = state.to_string().repeat(64).into();
                    }
                    's' => reply["skipped"] = 1.into(),
                    'x' => return "{}".to_owned(),
                    'p' => (),
                    _ => panic!(),
                }
                reply.to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(root.join("queue"), data + "\n").unwrap();
        let out = checked(
            command(p, BIN)
                .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
                .args(args)
                .args([
                    "--spec",
                    "../contract.json",
                    "--docker-socket",
                    "/trusted.sock",
                    "--sandbox-image",
                    &format!("sha256:{}", "1".repeat(64)),
                ]),
            code,
        );
        assert!(
            fs::read_to_string(root.join("queue")).unwrap().is_empty(),
            "unexpected number of collections"
        );
        out
    }

    fn admit(p: &Path) -> String {
        let raw = stub(
            p,
            "bpbpbp",
            &["quarantine", "add", "--store", "../notes"],
            0,
        );
        let r: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(r["status"], "added");
        assert_eq!(r["note"]["label"], "alchemi-quarantined");
        assert_eq!(r["note"]["attempts"].as_array().unwrap().len(), 6);
        r["id"].as_str().unwrap().to_string()
    }

    fn gate(p: &Path, seq: &str, name: &str, code: i32) -> Value {
        let dir = p.parent().unwrap().join(name);
        stub(
            p,
            seq,
            &[
                "ci",
                "--base",
                "HEAD^",
                "--quarantine",
                "../notes",
                "--output",
                dir.to_str().unwrap(),
            ],
            code,
        );
        let report = read(&dir.join("review.json"));
        assert_eq!(report["verdict"], "blocked");
        assert_eq!(
            report["comparison"]["current"]["checks"]["node:test"],
            "failed"
        );
        let decision = read(&dir.join("quarantine.json"));
        assert_eq!(decision["rawExit"], 1);
        assert_eq!(decision["gateExit"], code);
        assert_eq!(decision["excluded"], code == 0);
        decision
    }

    #[test]
    fn only_a_repeated_single_failure_can_create_a_note() {
        let dir = setup();
        let p = &dir.path().join("repo");
        for (sequence, code) in [
            ("bbbbbb", 1),
            ("pppppp", 1),
            ("ppbbpp", 1),
            ("bbbcpp", 1),
            ("bbbpps", 1),
            ("bbbx", 2),
        ] {
            stub(
                p,
                sequence,
                &["quarantine", "add", "--store", "../notes"],
                code,
            );
        }
        assert!(
            run(p, &["list"], 0)["entries"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn records_retries_without_rewriting_the_failure_then_releases() {
        let dir = setup();
        let p = &dir.path().join("repo");
        let id = admit(p);
        commit(p, "price.mjs", &format!("{GOOD}\n"));
        let r = gate(p, "pbpb", "flip", 0);
        assert_eq!(r["noteId"], id);
        assert_eq!(r["retries"][0]["failed"], 0);
        assert_eq!(r["retries"][1]["failed"], 1);
        assert!(
            fs::read_to_string(dir.path().join("flip/digest.md"))
                .unwrap()
                .contains(&id)
        );
        gate(p, "pbbb", "stable", 1);
        gate(p, "pbpc", "changed", 1);
        gate(p, "pbpx", "incomplete", 1);
        gate(p, "pc", "other", 1);
        fs::write(dir.path().join("result"), "50").unwrap();
        gate(p, "pb", "acceptance-failure", 1);
        fs::write(dir.path().join("result"), "40").unwrap();
        run(p, &["release", "--id", &id], 0);
        let entries = run(p, &["list"], 0);
        assert_eq!(entries["entries"][0]["released"], true);
        gate(p, "pb", "released", 1);
        assert!(dir.path().join(format!("notes/{id}.json")).is_file());
        assert_eq!(git(p, &["status", "--porcelain"]), "");
    }

    #[test]
    fn stale_snapshot_is_rejected_even_with_a_recomputed_filename() {
        let dir = setup();
        let p = &dir.path().join("repo");
        let id = admit(p);
        let path = dir.path().join(format!("notes/{id}.json"));
        let mut note = read(&path);
        note["snapshotId"] = "d".repeat(64).into();
        let data = note.to_string();
        let new_id = alchemi_core::strengthen::digest(&data);
        fs::remove_file(path).unwrap();
        fs::write(dir.path().join(format!("notes/{new_id}.json")), data).unwrap();
        commit(p, "price.mjs", &format!("{GOOD}\n"));
        stub(
            p,
            "pb",
            &[
                "ci",
                "--base",
                "HEAD^",
                "--quarantine",
                "../notes",
                "--output",
                "../stale",
            ],
            2,
        );
        assert!(!dir.path().join("stale").exists());
    }

    #[test]
    fn candidate_admission_and_test_edits_cannot_authorize_exclusions() {
        let dir = setup();
        let p = &dir.path().join("repo");
        commit(p, "price.mjs", &format!("{GOOD}\n"));
        admit(p);
        gate(p, "pb", "self", 1);
        commit(p, "price.test.mjs", "// PRIVATE_EDIT\n");
        gate(p, "pb", "edited", 1);
        commit(p, "price.mjs", GOOD);
        gate(p, "pb", "stale", 1);
    }
}

#[test]
#[ignore = "uses the pinned Node, unittest and pytest images"]
fn real_stable_failures_stay_blocking_and_do_not_create_exceptions() {
    for (framework, image) in [
        ("node:test", "ALCHEMI_SANDBOX_IMAGE"),
        ("unittest", "ALCHEMI_PYTHON_IMAGE"),
        ("pytest", "ALCHEMI_PYTEST_IMAGE"),
    ] {
        eprintln!("checking {framework} admission and committed CI");
        let mut spec: Value = serde_json::from_str(PRICE).unwrap();
        let (file, test, source) = if framework == "node:test" {
            ("price.mjs", "price.test.mjs", GOOD)
        } else {
            spec.as_object_mut().unwrap().remove("nodeTests");
            spec["runtime"] = "python".into();
            spec["pythonTests"] = framework.into();
            spec["requirements"][0]["cases"][0]["module"] = "price.py".into();
            ("price.py", "test_price.py", "def price(n): return 4*n\n")
        };
        let dir = project(&spec.to_string());
        let p = &dir.path().join("repo");
        fs::create_dir(dir.path().join("notes")).unwrap();
        let tests = if framework == "node:test" {
            TEST.replace("../price.mjs", "./price.mjs")
                .replace("40", "41")
        } else {
            "import unittest\nfrom price import price\nclass Order(unittest.TestCase):\n    def test_PRIVATE_price(self):\n        self.assertEqual(price(10), 41)\n".into()
        };
        fs::write(p.join(test), tests).unwrap();
        commit(p, file, source);
        commit(p, file, &format!("{source}\n"));
        let invoke = |args: &[&str]| {
            checked(
                command(p, BIN).args(args).args([
                    "--spec",
                    "../contract.json",
                    "--sandbox-image",
                    &std::env::var(image).unwrap(),
                    "--docker-socket",
                    &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
                ]),
                1,
            )
        };
        let r: Value =
            serde_json::from_str(&invoke(&["quarantine", "add", "--store", "../notes"])).unwrap();
        assert_eq!(r["status"], "not-admitted");
        let trials = r["attempts"].as_array().unwrap();
        assert_eq!(trials.len(), 6);
        assert!(
            trials
                .iter()
                .all(|t| t["failed"] == 1 && t["failureId"] == t["suiteId"])
        );
        invoke(&[
            "ci",
            "--base",
            "HEAD^",
            "--quarantine",
            "../notes",
            "--output",
            "../ci",
        ]);
        let decision = read(&dir.path().join("ci/quarantine.json"));
        assert_eq!(decision["excluded"], false);
        assert_eq!(decision["first"], trials[0]);
        assert!(
            run(p, &["list"], 0)["entries"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
