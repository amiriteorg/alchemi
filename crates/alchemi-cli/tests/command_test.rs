use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn clean(exe: &str) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

fn git(root: &Path, args: &[&str]) -> String {
    let result = clean("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout).unwrap().trim().into()
}

struct Project {
    dir: TempDir,
    head: String,
    candidate: Option<String>,
    spec: Value,
}

impl Project {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(
            root.join("module.ts"),
            "export const value: string = 'old';",
        )
        .unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-qm", "base"]);
        let base = git(&root, &["rev-parse", "HEAD"]);
        fs::write(
            root.join("module.ts"),
            "export const value: string = 'new';",
        )
        .unwrap();
        fs::write(root.join("main.ts"),r#"
            import { value as a } from './old.ts';
            import { value as b } from './module.ts';
            import fs from 'node:fs';
            if (fs.existsSync('PRIVATE_DATA') || fs.existsSync('marker')) process.exit(90);
            fs.writeFileSync('marker','');
            if (process.argv[2] === 'signal') process.kill(process.pid,'SIGKILL');
            if (process.argv[2] === 'overflow') process.stdout.write('x'.repeat(65537));
            console.log([a,b,process.argv[2],fs.readFileSync(0,'utf8'),fs.readFileSync('nested/PRIVATE_FILE.txt','utf8')].join(':'));
            console.error('PRIVATE_ERR');
            process.exitCode = 3;
        "#).unwrap();
        fs::write(root.join("PRIVATE_DATA"), "PRIVATE_DATA").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-qm", "tip"]);
        let head = git(&root, &["rev-parse", "HEAD"]);
        fs::write(root.join("main.ts"), "process.exit(91)").unwrap();
        let spec = json!({"version":1,"entry":"main.ts","modules":[{"path":"module.ts"},{"path":"module.ts","target":"old.ts","commit":base}],
            "cases":[{"id":"one","args":["--PRIVATE_ARG"],"stdin":"PRIVATE_IN","files":[{"path":"nested/PRIVATE_FILE.txt","text":"PRIVATE_TEXT"}],
            "exitCode":3,"stdout":"old:new:--PRIVATE_ARG:PRIVATE_IN:PRIVATE_TEXT\n","stderr":"PRIVATE_ERR\n"}]});
        Self {
            dir,
            head,
            spec,
            candidate: None,
        }
    }

    fn call(&self, image: &str, pin: Option<&str>, code: i32) -> Value {
        let spec = self.dir.path().join("spec.json");
        fs::write(&spec, self.spec.to_string()).unwrap();
        let mut cmd = clean(env!("CARGO_BIN_EXE_alchemi"));
        cmd.arg("command-test")
            .arg(self.dir.path().join("repo"))
            .args(["--head", &self.head, "--sandbox-image", image, "--spec"])
            .arg(spec);
        if let Some(candidate) = &self.candidate {
            cmd.args(["--candidate", candidate]);
        }
        if let Some(pin) = pin {
            cmd.args(["--snapshot", pin, "--docker-socket"])
                .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap_or("/missing".into()));
        } else {
            cmd.arg("--plan");
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        for raw in [&out.stdout, &out.stderr] {
            assert!(!String::from_utf8_lossy(raw).contains("PRIVATE_"));
        }
        if code == 2 && out.stdout.is_empty() {
            return Value::Null;
        }
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn live(&self, code: i32) -> Value {
        let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
        let plan = self.call(&image, None, 0);
        self.call(&image, Some(plan["snapshotId"].as_str().unwrap()), code)
    }
}

#[test]
fn plans_bind_answers_without_disclosing_them() {
    let mut p = Project::new();
    let image = format!("sha256:{}", "1".repeat(64));
    let plan = p.call(&image, None, 0);
    assert_eq!(plan["behavior"], "unverified");
    assert_eq!(plan["cases"][0]["completed"], 0);
    assert_eq!(plan["inputs"], json!(["main.ts", "module.ts", "old.ts"]));
    let pin = plan["snapshotId"].as_str().unwrap();
    p.spec["cases"][0]["stdout"] = json!("PRIVATE_ALTERNATE");
    assert_ne!(p.call(&image, None, 0)["snapshotId"], pin);
    assert!(p.call(&image, Some(pin), 2).is_null());
}

#[test]
fn invalid_contracts_fail_before_execution() {
    let mut p = Project::new();
    let image = format!("sha256:{}", "1".repeat(64));
    let good = p.spec.clone();
    for (ptr, value) in [
        ("/cases", json!([])),
        ("/cases", json!([good["cases"][0], good["cases"][0]])),
        ("/cases/0/files/0/path", json!("../out.txt")),
        ("/cases/0/files/0/path", json!("main.ts/data.txt")),
        ("/cases/0/files/0/path", json!("package.json")),
        ("/modules/1/target", json!("main.ts")),
        ("/modules/1/commit", json!("HEAD")),
        ("/entry", json!("missing.ts")),
        ("/version", json!(2)),
    ] {
        p.spec = good.clone();
        *p.spec.pointer_mut(ptr).unwrap() = value;
        assert!(p.call(&image, None, 2).is_null());
    }
    p.spec = good;
    p.spec["cases"][0]["PRIVATE_UNKNOWN"] = json!(1);
    assert!(p.call(&image, None, 2).is_null());
}

#[test]
fn requires_external_contract_and_reviewed_snapshot() {
    let p = Project::new();
    let root = p.dir.path().join("repo");
    let image = format!("sha256:{}", "a".repeat(64));
    let inside = root.join("contract.json");
    let outside = p.dir.path().join("contract.json");
    for (spec, mode) in [
        (&inside, vec!["--plan"]),
        (&outside, vec!["--docker-socket", "/missing"]),
    ] {
        fs::write(spec, p.spec.to_string()).unwrap();
        let out = clean(env!("CARGO_BIN_EXE_alchemi"))
            .arg("command-test")
            .arg(&root)
            .args(["--head", &p.head, "--sandbox-image", &image, "--spec"])
            .arg(spec)
            .args(mode)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn rejects_committed_symlinks() {
    let mut p = Project::new();
    let root = p.dir.path().join("repo");
    std::os::unix::fs::symlink("main.ts", root.join("link.ts")).unwrap();
    git(&root, &["add", "link.ts"]);
    git(&root, &["commit", "-qm", "link"]);
    p.head = git(&root, &["rev-parse", "HEAD"]);
    p.spec["entry"] = json!("link.ts");
    assert!(
        p.call(&format!("sha256:{}", "b".repeat(64)), None, 2)
            .is_null()
    );
}

#[test]
#[ignore = "requires a pinned Node 24 image and Docker"]
fn live_command() {
    let mut p = Project::new();
    let pass = p.live(0);
    assert_eq!(pass["behavior"], "passed");
    assert_eq!(pass["cases"][0]["completed"], 2);
    let mut bad = p.spec["cases"][0].clone();
    bad["id"] = json!("two");
    bad["stdout"] = json!("PRIVATE_WRONG");
    bad["stderr"] = json!("");
    bad["exitCode"] = json!(4);
    p.spec["cases"].as_array_mut().unwrap().push(bad);
    let fail = p.live(1);
    assert_eq!(fail["behavior"], "failed");
    assert_eq!(fail["cases"][0]["behavior"], "passed");
    assert_eq!(
        fail["cases"][1]["mismatches"],
        json!(["exitCode", "stdout", "stderr"])
    );
    for arg in ["signal", "overflow"] {
        p.spec["cases"][0]["args"] = json!([arg]);
        let result = p.live(2);
        assert_eq!(result["behavior"], "unverified");
        assert_eq!(result["cases"][0]["reason"], "incomplete");
        assert_eq!(result["cases"][1]["behavior"], "failed");
    }
}

impl Project {
    // Keep the original module pinned under its guest alias.
    fn change(&mut self, file: &str, text: &str) {
        let root = self.dir.path().join("repo");
        fs::write(root.join(file), text).unwrap();
        git(&root, &["add", file]);
        git(&root, &["commit", "-qm", "change"]);
        self.candidate = Some(git(&root, &["rev-parse", "HEAD"]));
    }
}

#[test]
fn paired_plans_require_the_whole_change_to_be_in_scope() {
    let image = format!("sha256:{}", "1".repeat(64));
    let mut p = Project::new();
    let original = p.call(&image, None, 0);
    p.candidate = Some(p.head.clone());
    assert!(p.call(&image, None, 2).is_null());
    p.change("module.ts", "export const value = 'revised';");
    let pair = p.call(&image, None, 0);
    assert_eq!(pair["original"], original);
    assert_eq!(pair["outcome"], "plan");
    assert_eq!(pair["changedFiles"], 1);
    assert_eq!(
        pair["candidate"]["headCommit"],
        p.candidate.as_deref().unwrap()
    );
    assert_ne!(pair["snapshotId"], original["snapshotId"]);
    assert!(p.call(&image, original["snapshotId"].as_str(), 2).is_null());
    let pin = pair["snapshotId"].as_str().unwrap();
    p.change("module.ts", "export const value = 'different';");
    assert!(p.call(&image, Some(pin), 2).is_null());
    p.spec["modules"][0]["commit"] = json!(p.head);
    assert!(p.call(&image, None, 2).is_null());
    p.spec["modules"][0] = json!({"path":"module.ts","target":"alias.ts"});
    assert_eq!(p.call(&image, None, 0)["changedFiles"], 1);
    p.change("PRIVATE_DATA", "unrelated");
    assert!(p.call(&image, None, 2).is_null());
}

#[test]
fn paired_plans_reject_mode_changes_and_added_files() {
    let image = format!("sha256:{}", "b".repeat(64));
    let mut p = Project::new();
    p.change("module.ts", "export const value = 'fixed';");
    let root = p.dir.path().join("repo");
    git(&root, &["update-index", "--chmod=+x", "module.ts"]);
    git(&root, &["commit", "-qm", "mode"]);
    p.candidate = Some(git(&root, &["rev-parse", "HEAD"]));
    assert!(p.call(&image, None, 2).is_null());
    let mut added = Project::new();
    added.change("extra.js", "// unrelated");
    assert!(added.call(&image, None, 2).is_null());
}

#[test]
#[ignore = "requires a pinned Node 24 image and Docker"]
fn live_comparison_reproduces_failures_and_tracks_regressions() {
    let mut p = Project::new();
    let original = p.spec["cases"][0].clone();
    let mut fixed = original.clone();
    fixed["id"] = json!("two");
    fixed["stdout"] = json!("old:fixed:--PRIVATE_ARG:PRIVATE_IN:PRIVATE_TEXT\n");
    p.change("module.ts", "export const value: string = 'fixed';");
    p.spec["cases"] = json!([original, fixed]);
    let mixed = p.live(1);
    assert_eq!(mixed["outcome"], "regressed");
    assert_eq!(mixed["resolved"], json!(["two"]));
    assert_eq!(mixed["regressed"], json!(["one"]));
    assert_eq!(mixed["verifiedPatch"], false);
    p.spec["cases"] = json!([fixed]);
    let result = p.live(0);
    assert_eq!(result["outcome"], "resolved");
    assert_eq!(
        result["original"]["cases"][0]["mismatches"],
        json!(["stdout"])
    );
    assert_eq!(result["candidate"]["cases"][0]["completed"], 2);
    p.change(
        "module.ts",
        "export const value: string = 'new'; // same behavior",
    );
    assert_eq!(p.live(1)["outcome"], "stillFailing");
    p.spec["cases"] = json!([original]);
    assert_eq!(p.live(2)["outcome"], "baselinePassed");
    p.change(
        "module.ts",
        "process.kill(process.pid,'SIGKILL'); export const value = 'new';",
    );
    let missing = p.live(2);
    assert_eq!(missing["outcome"], "incomplete");
    assert_eq!(missing["unverified"], json!(["one"]));
}

fn generator() -> Project {
    let mut p = Project::new();
    let root = p.dir.path().join("repo");
    fs::create_dir(root.join("out")).unwrap();
    fs::write(root.join("out/PRIVATE_icon.png"), [0, 255, 1]).unwrap();
    fs::write(root.join("out/index.txt"), "PRIVATE_MANUAL").unwrap();
    fs::write(
        root.join("gen.py"),
        r#"import os, sys
from pathlib import Path
assert not Path("out").exists()
assert sys.stdin.read() == "PRIVATE_TEXT"
out = Path("out")
out.mkdir()
file = out / "PRIVATE_icon.png"
mode = sys.argv[1]
if mode == "link": file.symlink_to("../gen.py")
elif mode == "input": Path("gen.py").unlink()
elif mode != "missing":
    file.write_bytes(b'wrong' if mode == "changed" else bytes([0,255,1]))
if mode == "extra": Path("other").write_text("PRIVATE_EXTRA")
if mode == "unstable": file.write_bytes(os.urandom(16))
print("one")
"#,
    )
    .unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "generator"]);
    p.head = git(&root, &["rev-parse", "HEAD"]);
    p.spec = json!({"version":2,"entry":"gen.py","generated":{"directory":"out","exclude":["index.txt"]},
         "cases":[{"id":"good","args":["ok"],"stdin":"PRIVATE_TEXT","exitCode":0,"stdout":"one\n"}]});
    p
}

#[test]
fn generator_plans_bind_only_nonempty_disjoint_regular_references() {
    let mut p = generator();
    let image = format!("sha256:{}", "1".repeat(64));
    let plan = p.call(&image, None, 0);
    assert_eq!(plan["generatedFiles"], 1);
    assert_eq!(plan["version"], 2);
    let valid = p.spec.clone();
    for (ptr, value) in [
        ("/version", json!(1)),
        ("/generated", Value::Null),
        ("/entry", json!("main.ts")),
        ("/generated/directory", json!("../out")),
        ("/generated/directory", json!("missing")),
        ("/generated/exclude", json!(["absent"])),
        ("/generated/exclude", json!(["index.txt", "index.txt"])),
        (
            "/generated/exclude",
            json!(["PRIVATE_icon.png", "index.txt"]),
        ),
    ] {
        p.spec = valid.clone();
        *p.spec.pointer_mut(ptr).unwrap() = value;
        assert!(p.call(&image, None, 2).is_null());
    }
    p.spec = valid.clone();
    p.spec["cases"][0]["files"] = json!([{"path":"out/index.txt","text":"seed"}]);
    assert!(p.call(&image, None, 2).is_null());
    p.spec = valid;
    p.spec["generated"]["exclude"] = json!([]);
    let both = p.call(&image, None, 0);
    assert_eq!(both["generatedFiles"], 2);
    assert_ne!(plan["snapshotId"], both["snapshotId"]);
    let root = p.dir.path().join("repo");
    fs::write(root.join("out/index.txt"), "wrong").unwrap();
    git(&root, &["commit", "-qam", "change reference"]);
    p.candidate = Some(git(&root, &["rev-parse", "HEAD"]));
    assert!(p.call(&image, None, 2).is_null());
}

#[test]
#[ignore = "requires the local Python image and socket"]
fn generated_bytes_paths_missing_extras_and_incomplete_attempts() {
    let mut p = generator();
    let image = std::env::var("ALCHEMI_PYTHON_IMAGE").unwrap();
    let modes = [
        "ok", "missing", "extra", "changed", "link", "input", "unstable",
    ];
    p.spec["cases"] = Value::Array(
        modes
            .iter()
            .map(|mode| {
                let mut c = p.spec["cases"][0].clone();
                c["id"] = json!(mode);
                c["args"] = json!([mode]);
                c
            })
            .collect(),
    );
    let plan = p.call(&image, None, 0);
    let run = p.call(&image, plan["snapshotId"].as_str(), 2);
    let cases = &run["cases"];
    assert_eq!(cases[0]["reason"], "match");
    for (i, key) in [(1, "missing"), (2, "unexpected"), (3, "changed")] {
        assert_eq!(cases[i]["mismatches"], json!(["generatedFiles"]));
        assert_eq!(cases[i]["drift"][key], 1);
        assert_eq!(cases[i]["behavior"], "failed");
    }
    for i in [4, 5] {
        assert_eq!(cases[i]["reason"], "incomplete");
    }
    assert_eq!(cases[6]["reason"], "inconsistent");
}
