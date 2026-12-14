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
        Self { dir, head, spec }
    }

    fn call(&self, image: &str, pin: Option<&str>, code: i32) -> Value {
        let spec = self.dir.path().join("spec.json");
        fs::write(&spec, self.spec.to_string()).unwrap();
        let mut cmd = clean(env!("CARGO_BIN_EXE_alchemi"));
        cmd.arg("command-test")
            .arg(self.dir.path().join("repo"))
            .args(["--head", &self.head, "--sandbox-image", image, "--spec"])
            .arg(spec);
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
