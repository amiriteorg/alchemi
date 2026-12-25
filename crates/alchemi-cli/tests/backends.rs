//! Transport contract tests. The stand-in records Docker arguments and never runs scripts.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(root: &Path, mode: &str, options: &[&str]) -> Output {
    let image = format!("sha256:{}", "b".repeat(64));
    let cli = root.join("alchemi");
    let mut command = Command::new(if cli.is_file() {
        cli
    } else {
        Path::new(env!("CARGO_BIN_EXE_alchemi")).to_owned()
    });
    command
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .args(["audit", "--format", "json", "--sandbox-image", &image])
        .arg(root.join("project"));
    if !mode.is_empty() {
        command.args(["--sandbox-backend", mode]);
    }
    command.args(options).output().unwrap()
}

fn stub(root: &Path, info: &str) {
    let docker = root.join("docker");
    fs::write(
        &docker,
        format!(
            r#"#!/bin/sh
set -eu
[ "$1" = "--host" ] && [ "$2" = "unix:///trusted.sock" ] || exit 125
case "$3" in
  info) printf '%s\n' '{info}' ;;
  run)
     printf '%s\n' "$@" >> "$(dirname "$0")/args"
     cat > "$(dirname "$0")/payload"
     printf '%s' '{{"values":[5],"durations":[1]}}'
     ;;
  *) exit 125 ;;
esac
"#
        ),
    )
    .unwrap();
    fs::set_permissions(docker, fs::Permissions::from_mode(0o700)).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("math.js"),
        "export function add(x) { return x+1; }",
    )
    .unwrap();
    let contract = json!({
        "version":1,
        "requirements":[{
            "id":"ADD","title":"Add one",
            "cases":[{"module":"math.js","export":"add","args":[4],"expect":5}]
        }]
    });
    fs::write(project.join("alchemi.audit.json"), contract.to_string()).unwrap();
    dir
}

#[test]
fn same_host_proof_and_distinct_runtime_identity() {
    let dir = fixture();
    let root = dir.path();
    stub(
        root,
        r#"["name=rootless","name=seccomp,profile=builtin"] 2 systemd true true true true"#,
    );
    // A companion in a private installation emulates only the signed worker's
    // input/output protocol. No project program or VM is started here.
    let mut modes = vec!["", "docker", "rootless", "microvm"];
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        modes.push("macos-vm");
        fs::copy(env!("CARGO_BIN_EXE_alchemi"), root.join("alchemi")).unwrap();
        let worker = root.join("alchemi-macos-vm");
        fs::write(
            &worker,
            r#"#!/bin/sh
set -eu
[ "$1" = "$(dirname "$0")" ] && [ "$3" = "node" ] || exit 125
cat > "$1/payload"
printf '%s' '{"values":[5],"durations":[1]}'
"#,
        )
        .unwrap();
        fs::set_permissions(worker, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut snapshots = std::collections::BTreeSet::new();
    let mut baseline = None;
    let mut payload = None;
    for backend in modes {
        let endpoint = if backend.is_empty() {
            "--docker-socket"
        } else {
            "--sandbox-endpoint"
        };
        let address = if backend == "macos-vm" {
            root.to_str().unwrap()
        } else {
            "/trusted.sock"
        };
        let out = run(root, backend, &[endpoint, address]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["summary"]["passed"], 1);
        assert!(report["snapshotId"].is_string());
        assert_eq!(
            snapshots.insert(report["snapshotId"].as_str().unwrap().to_string()),
            backend != "docker"
        );
        let body = fs::read_to_string(root.join("payload")).unwrap();
        fs::remove_file(root.join("payload")).unwrap();
        assert!(!body.contains("expect"));
        assert_eq!(&body, payload.get_or_insert(body.clone()));
        let mut evidence = report;
        evidence.as_object_mut().unwrap().remove("snapshotId");
        assert_eq!(&evidence, baseline.get_or_insert(evidence.clone()));
        if backend == "macos-vm" {
            assert!(!root.join("args").exists());
            continue;
        }
        let args = fs::read_to_string(root.join("args")).unwrap();
        assert_eq!(
            args.lines().any(|a| a == "--runtime=io.containerd.kata.v2"),
            backend == "microvm"
        );
        for flag in [
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--user=1000:1000",
            "--cpus=1",
        ] {
            assert!(args.lines().any(|a| a == flag));
        }
        fs::remove_file(root.join("args")).unwrap();
    }
}

#[test]
fn invalid_or_unavailable_backend_cannot_fall_back() {
    let dir = fixture();
    let root = dir.path();
    for info in [
        r#"["name=seccomp"] 2 systemd true true true true"#,
        r#"["name=rootless"] 1 systemd true true true true"#,
        r#"["name=rootless"] 2 none true true true true"#,
        r#"["name=rootless"] 2 systemd true true false true"#,
        "unknown",
    ] {
        stub(root, info);
        let out = run(root, "rootless", &["--sandbox-endpoint", "/trusted.sock"]);
        assert_eq!(out.status.code(), Some(2));
        assert!(!root.join("args").exists());
    }
    for backend in ["host", "remote", "macos-vm", "enclosing-vm"] {
        assert_eq!(
            run(root, backend, &["--sandbox-endpoint", "/trusted.sock"])
                .status
                .code(),
            Some(2)
        );
        assert!(!root.join("args").exists());
    }
    for endpoint in ["relative", "tcp://example.invalid", "ssh://host"] {
        assert_eq!(
            run(root, "microvm", &["--sandbox-endpoint", endpoint])
                .status
                .code(),
            Some(2)
        );
    }
}
