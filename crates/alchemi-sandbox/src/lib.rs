//! Disposable stage transport. No repository discovery, verdicts or patch handling.
use anyhow::{Result, bail, ensure};
use std::{
    fs,
    io::{Read, Seek, Write},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub trait Runner {
    fn execute(&self, temp: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)>;
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Isolation {
    Docker,
    Rootless,
    Microvm,
}

pub struct Docker {
    isolation: Isolation,
    image: String,
    socket: PathBuf,
}

/// The host still observed a running child at the process deadline.
/// A guest exit code, output or failed wait cannot produce this error.
#[derive(Debug)]
pub struct ProcessDeadline(Duration);

impl ProcessDeadline {
    pub fn seconds(&self) -> u64 {
        self.0.as_secs()
    }
}

impl std::fmt::Display for ProcessDeadline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sandbox process exceeded its deadline")
    }
}

impl std::error::Error for ProcessDeadline {}

fn wait(child: &mut Child, limit: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(20)),
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                outcome?;
                return Err(ProcessDeadline(limit).into());
            }
        }
    }
}

pub fn analyzer(stage: &str) -> bool {
    matches!(
        stage,
        "semgrep" | "gitleaks" | "osv" | "swiftlint" | "apple"
    )
}

// Compose only trusted, embedded programs. The WSGI loader belongs inside
// its child service, not in the process running the loopback client.
fn python_guest(source: &str) -> String {
    source.replace(
        "# insert trusted imports.py",
        include_str!("guest/imports.py"),
    )
}

fn helper_comparison(stage: &str) -> bool {
    matches!(stage, "python-helper-noexec" | "python-helper-exec")
}

fn timing_stage(stage: &str) -> bool {
    matches!(stage, "python-timing" | "python-timing-helpers")
}

fn memory_stage(stage: &str) -> bool {
    matches!(
        stage,
        "python-memory-512" | "python-memory-1024" | "python-memory-2048"
    )
}

fn rust_stage(stage: &str) -> bool {
    matches!(
        stage,
        "rust-tests" | "rust-tests-large" | "rust-tests-lean" | "rust-tests-release" | "rust-check"
    )
}

fn workspace(stage: &str) -> bool {
    matches!(
        stage,
        "workspace-build" | "workspace-test" | "workspace-typecheck"
    )
}

fn uses_xcode(stage: &str) -> bool {
    matches!(stage, "swift-build" | "xcode-test")
}

pub fn validate_image(image: &str) -> Result<()> {
    ensure!(
        image.strip_prefix("sha256:").is_some_and(|s| s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))),
        "expected a full image ID"
    );
    Ok(())
}

fn validate(image: &str, socket: &std::path::Path) -> Result<()> {
    validate_image(image)?;
    ensure!(
        socket.is_absolute() && socket.to_str().is_some(),
        "expected an absolute sandbox endpoint"
    );
    Ok(())
}

pub struct MacVm {
    image: String,
    bundle: PathBuf,
}

impl MacVm {
    pub fn new(image: String, bundle: PathBuf) -> Result<Self> {
        validate(&image, &bundle)?;
        ensure!(
            cfg!(all(target_os = "macos", target_arch = "aarch64")),
            "macos-vm requires Apple silicon"
        );
        ensure!(bundle.is_dir(), "expected an offline macOS VM bundle");
        Ok(Self { image, bundle })
    }
}

impl Docker {
    pub fn new(image: String, socket: PathBuf, isolation: Isolation) -> Result<Self> {
        validate(&image, &socket)?;
        Ok(Self {
            image,
            socket,
            isolation,
        })
    }

    fn docker(&self, temp: &TempDir) -> Command {
        let mut command = Command::new("docker");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", temp.path())
            .current_dir(temp.path())
            .arg("--host")
            .arg(format!("unix://{}", self.socket.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn stage_command(&self, temp: &TempDir, stage: &str) -> Command {
        let mut command = self.docker(temp);
        command.arg("run");
        if self.isolation == Isolation::Microvm {
            command.arg("--runtime=io.containerd.kata.v2");
        }
        if rust_stage(stage) {
            command.args(
                if matches!(
                    stage,
                    "rust-tests-large" | "rust-tests-lean" | "rust-tests-release" | "rust-check"
                ) {
                    [
                        "--memory=6g",
                        "--memory-swap=6g",
                        "--cpus=4",
                        match stage {
                            "rust-tests-lean" => "--env=CARGO_BUILD_JOBS=1",
                            "rust-check" => "--env=CARGO_BUILD_JOBS=2",
                            _ => "--env=CARGO_BUILD_JOBS=3",
                        },
                        "--tmpfs=/build:rw,exec,nosuid,nodev,size=3g,mode=0700,uid=1000,gid=1000",
                    ]
                } else {
                    [
                        "--memory=2g",
                        "--memory-swap=2g",
                        "--cpus=2",
                        "--env=CARGO_BUILD_JOBS=2",
                        "--tmpfs=/build:rw,exec,nosuid,nodev,size=1g,mode=0700,uid=1000,gid=1000",
                    ]
                },
            );
            if matches!(stage, "rust-tests-lean" | "rust-check") {
                command.arg("--env=CARGO_PROFILE_TEST_CODEGEN_UNITS=512");
            }
            command.args([
                "--pids-limit=128",
                "--env=CARGO_TARGET_DIR=/build",
                "--env=CARGO_NET_OFFLINE=true",
                "--env=CARGO_INCREMENTAL=0",
                "--env=CARGO_PROFILE_TEST_DEBUG=0",
            ]);
        } else if workspace(stage) {
            command.args([
                "--pids-limit=256",
                "--memory=3g",
                "--memory-swap=3g",
                "--cpus=3",
                "--env=CI=true",
                "--env=GOMAXPROCS=3",
            ]);
        } else if stage == "render-browser" {
            command.args([
                "--pids-limit=160",
                "--memory=1g",
                "--memory-swap=1g",
                "--cpus=2",
            ]);
        } else if stage == "python-memory-1024" || stage == "python-memory-2048" {
            let large = stage == "python-memory-2048";
            command.args([
                "--pids-limit=64",
                if large { "--memory=2g" } else { "--memory=1g" },
                if large {
                    "--memory-swap=2g"
                } else {
                    "--memory-swap=1g"
                },
                "--cpus=1",
            ]);
        } else {
            command.args([
                if stage == "browser" {
                    "--pids-limit=160"
                } else {
                    "--pids-limit=64"
                },
                "--memory=512m",
                "--memory-swap=512m",
                "--cpus=1",
            ]);
        }
        if workspace(stage)
            || matches!(stage, "python-helper-tests" | "python-timing-helpers")
            || helper_comparison(stage)
        {
            command.args([
                "--env=TMPDIR=/fixtures",
                if stage == "python-helper-noexec" {
                    "--tmpfs=/fixtures:rw,noexec,nosuid,nodev,size=16m,mode=0700,uid=1000,gid=1000"
                } else {
                    "--tmpfs=/fixtures:rw,exec,nosuid,nodev,size=16m,mode=0700,uid=1000,gid=1000"
                },
            ]);
        }
        command
            .args([
                "--rm",
                "--interactive",
                "--init",
                "--pull=never",
                "--network=none",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--read-only",
                "--log-driver=none",
                "--user=1000:1000",
                "--workdir=/work",
                "--env=HOME=/tmp",
                "--env=npm_config_update_notifier=false",
                "--label=io.alchemi.sandbox=1",
                "--tmpfs=/work:rw,nosuid,nodev,size=64m,mode=0700,uid=1000,gid=1000",
                "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777",
                if analyzer(stage)
                    || memory_stage(stage)
                    || helper_comparison(stage)
                    || timing_stage(stage)
                    || rust_stage(stage)
                    || matches!(
                        stage,
                        "python"
                            | "pytest-discovery"
                            | "pytest-suite"
                            | "python-tests"
                            | "python-tool-tests"
                            | "python-image-tests"
                            | "python-helper-tests"
                            | "python-api"
                            | "python-generator"
                            | "render-html"
                    )
                {
                    "--entrypoint=python3"
                } else {
                    "--entrypoint=node"
                },
                "--cidfile",
            ])
            .arg(temp.path().join(stage))
            .arg(&self.image);
        match stage {
            name if analyzer(name) => {
                command.args(["-I", "-B", "-c", include_str!("guest/local.py"), name])
            }
            name if rust_stage(name) => {
                command.args(["-I", "-B", "-c", include_str!("guest/rust.py")]);
                if name == "rust-check" {
                    command.arg("check");
                } else if name == "rust-tests-lean" {
                    command.arg("lean");
                } else if name == "rust-tests-release" {
                    command.arg("release");
                }
                &mut command
            }
            "render-html" => command.args(["-I", "-B", "-c", include_str!("guest/render.py")]),
            "render-browser" => command.args(["-e", include_str!("guest/browser.cjs"), "render"]),
            "python-generator" => {
                command.args(["-I", "-B", "-c", include_str!("guest/generator.py")])
            }
            "node-command" => command.args(["-e", include_str!("guest/command.cjs")]),
            "node-api" => command.args(["-e", include_str!("guest/api.cjs")]),
            "python-api" => command.args([
                "-I",
                "-B",
                "-c",
                &python_guest(include_str!("guest/api.py")),
            ]),
            "browser" => command.args(["-e", include_str!("guest/browser.cjs")]),
            "node" => command.args(["-e", include_str!("guest/case.cjs")]),
            // Use a file entry point for node:test. Inheriting the eval
            // invocation in test workers can stall native collection.
            "node-tests" => command.args([
                "-e",
                r#"const {spawnSync} = require("node:child_process");
                const main = "/tmp/alchemi-suite.cjs";
                require("node:fs").writeFileSync(main, process.argv[1], {flag:"wx"});
                const child = spawnSync(process.execPath, [main], {
                    stdio:"inherit", timeout:7000, killSignal:"SIGKILL"
                });
                process.exit(child.status === 0 ? 0 : 125);"#,
                include_str!("guest/suite.cjs"),
            ]),
            "pytest-discovery" => {
                command.args(["-I", "-B", "-c", include_str!("guest/discovery.py")])
            }
            "pytest-suite" => command.args([
                "-I",
                "-B",
                "-c",
                include_str!("guest/discovery.py"),
                "suite",
            ]),
            name if memory_stage(name) => command.args([
                "-I",
                "-B",
                "-c",
                include_str!("guest/memory.py"),
                &name["python-memory-".len()..],
                &python_guest(include_str!("guest/suite.py")),
            ]),
            name if helper_comparison(name) || timing_stage(name) => command.args([
                "-I",
                "-B",
                "-c",
                &python_guest(include_str!("guest/suite.py")),
                name,
            ]),
            "python-image-tests" => command.args([
                "-I",
                "-B",
                "-c",
                &python_guest(include_str!("guest/suite.py")),
                "image-comparison",
            ]),
            "python-tests" | "python-tool-tests" | "python-helper-tests" => command.args([
                "-I",
                "-B",
                "-c",
                &python_guest(include_str!("guest/suite.py")),
            ]),
            "python" => command.args([
                "-I",
                "-B",
                "-c",
                &python_guest(include_str!("guest/case.py")),
            ]),
            _ => command.args(["-e", include_str!("guest/sandbox.cjs"), stage]),
        };
        command
    }
}

// A rootless daemon may silently ignore resource flags without cgroup delegation.
// Probe before every stage. Never send source to an unconfirmed daemon.
fn rootless(info: &[u8]) -> bool {
    let Ok(line) = std::str::from_utf8(info) else {
        return false;
    };
    let Some(options) = line
        .trim_end()
        .strip_suffix(" 2 systemd true true true true")
    else {
        return false;
    };
    serde_json::from_str::<Vec<String>>(options)
        .is_ok_and(|values| values.iter().any(|v| v == "name=rootless"))
}

fn run(mut command: Command, deadline: Duration, limit: u64) -> Result<(ExitStatus, Vec<u8>)> {
    let until = Instant::now() + deadline;
    if limit > 0 {
        command.stdout(Stdio::piped());
    }
    let mut child = command.spawn()?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    if let Some(pipe) = child.stdout.take() {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if pipe.take(limit + 1).read_to_end(&mut bytes).is_ok() && bytes.len() as u64 <= limit {
                let _ = sender.send(bytes);
            }
        });
    }
    let status = wait(&mut child, deadline)?;
    let bytes = if limit == 0 {
        Vec::new()
    } else {
        receiver
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .map_err(|_| anyhow::anyhow!("incomplete or excessive sandbox output"))?
    };
    Ok((status, bytes))
}

fn input(data: &str, stage: &str) -> Result<(std::fs::File, u64)> {
    let limit = match stage {
        "build" | "typecheck" | "test" => 0,
        name if workspace(name) => 0,
        "node-command" => 512,
        "pytest-discovery" | "pytest-suite" => 4096,
        "python-generator" => 160 * 1024,
        name if rust_stage(name) || helper_comparison(name) || timing_stage(name) => 65536,
        name if memory_stage(name) => 65536 + 32,
        "node"
        | "node-tests"
        | "python"
        | "python-tests"
        | "python-tool-tests"
        | "python-image-tests"
        | "python-helper-tests"
        | "browser"
        | "node-api"
        | "python-api"
        | "render-browser" => 65536,
        "render-html" => 8 * 1024 * 1024,
        name if analyzer(name) || uses_xcode(name) => 2 * 1024 * 1024,
        _ => bail!("unsupported stage"),
    };
    let mut stdin = tempfile::tempfile()?;
    stdin.write_all(data.as_bytes())?;
    stdin.rewind()?;
    Ok((stdin, limit))
}

fn docker_deadline(stage: &str) -> Duration {
    Duration::from_secs(match stage {
        "rust-tests-large" | "rust-tests-lean" | "rust-tests-release" | "rust-check" => 240,
        "rust-tests" | "render-browser" | "render-html" => 60,
        name if analyzer(name) || workspace(name) => 60,
        "python-tool-tests" | "pytest-discovery" => 36,
        "pytest-suite" | "python-image-tests" => 126,
        name if memory_stage(name) || timing_stage(name) => 126,
        "python-helper-tests" | "python-helper-noexec" | "python-helper-exec" => 66,
        _ => 10,
    })
}

impl Runner for Docker {
    fn execute(&self, temp: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)> {
        let (stdin, limit) = input(data, stage)?;
        ensure!(!uses_xcode(stage), "Xcode stages require the macOS worker");
        ensure!(
            !workspace(stage) || self.isolation == Isolation::Docker,
            "workspace requires Docker"
        );
        ensure!(
            !memory_stage(stage) || self.isolation == Isolation::Docker,
            "memory comparisons require Docker"
        );
        ensure!(
            !(helper_comparison(stage)
                || timing_stage(stage)
                || matches!(
                    stage,
                    "python-helper-tests"
                        | "python-image-tests"
                        | "pytest-discovery"
                        | "pytest-suite"
                ))
                || self.isolation == Isolation::Docker,
            "generated helpers, extended image checks and default pytest checks require Docker"
        );
        if self.isolation == Isolation::Rootless {
            let mut info = self.docker(temp);
            info.args([
                "info",
                "--format",
                concat!(
                    "{{json .SecurityOptions}} {{.CgroupVersion}} {{.CgroupDriver}} ",
                    "{{.MemoryLimit}} {{.PidsLimit}} {{.CPUCfsQuota}} {{.SwapLimit}}"
                ),
            ]);
            let (status, bytes) = run(info, Duration::from_secs(2), 4096)?;
            ensure!(
                status.success() && rootless(&bytes),
                "rootless Docker with delegated cgroup v2 limits required"
            );
        }
        let mut command = self.stage_command(temp, stage);
        command.stdin(stdin);
        let result = run(command, docker_deadline(stage), limit);
        if result.is_err()
            && let Ok(id) = fs::read_to_string(temp.path().join(stage))
            && id.len() == 64
            && id.bytes().all(|c| c.is_ascii_hexdigit())
        {
            // Only clean up the ID Docker wrote into this invocation's private directory.
            if let Ok(mut cleanup) = self.docker(temp).args(["rm", "--force", &id]).spawn() {
                let _ = wait(&mut cleanup, Duration::from_secs(2));
            }
        }
        result
    }
}

impl Runner for MacVm {
    fn execute(&self, temp: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)> {
        ensure!(
            !analyzer(stage)
                && !workspace(stage)
                && !memory_stage(stage)
                && !helper_comparison(stage)
                && !timing_stage(stage)
                && !matches!(
                    stage,
                    "python-helper-tests"
                        | "python-image-tests"
                        | "pytest-discovery"
                        | "pytest-suite"
                )
                && !rust_stage(stage)
                && !matches!(stage, "browser" | "render-html" | "render-browser"),
            "stage requires a Linux guest"
        );
        let (stdin, limit) = input(data, stage)?;
        // Use only the companion beside the trusted installation. Never search PATH.
        let worker = std::env::current_exe()?.with_file_name("alchemi-macos-vm");
        ensure!(
            worker.symlink_metadata()?.file_type().is_file(),
            "expected an installed VM companion"
        );
        let mut command = Command::new(worker);
        command
            .env_clear()
            .current_dir(temp.path())
            .arg(&self.bundle)
            .args([&self.image, stage])
            .stdin(stdin)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        run(
            command,
            Duration::from_secs(if uses_xcode(stage) { 420 } else { 120 }),
            limit,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn reject_unknown_stages_before_any_process_starts() {
        for name in ["", "custom", "npm install", "../test", "node --inspect"] {
            assert!(input("{}", name).is_err());
        }
        assert_eq!(input("{}", "test").unwrap().1, 0);
        assert_eq!(input("{}", "python-api").unwrap().1, 65536);
        assert_eq!(input("{}", "swiftlint").unwrap().1, 2 * 1024 * 1024);
    }

    #[test]
    fn helper_stage_rejects_other_backends_before_launch() {
        let temp = tempdir().unwrap();
        let image = format!("sha256:{}", "a".repeat(64));
        for mode in [Isolation::Rootless, Isolation::Microvm] {
            let runner = Docker::new(image.clone(), temp.path().into(), mode).unwrap();
            for stage in [
                "python-helper-tests",
                "python-helper-noexec",
                "python-helper-exec",
                "python-timing",
                "python-timing-helpers",
                "python-image-tests",
                "python-memory-512",
                "python-memory-1024",
                "python-memory-2048",
                "pytest-discovery",
                "pytest-suite",
            ] {
                let err = runner.execute(&temp, "{}", stage).unwrap_err();
                assert!(err.to_string().contains("require Docker"));
            }
        }
        let mac = MacVm {
            image,
            bundle: temp.path().into(),
        };
        for stage in [
            "python-helper-tests",
            "python-helper-noexec",
            "python-helper-exec",
            "python-timing",
            "python-timing-helpers",
            "python-image-tests",
            "python-memory-512",
            "python-memory-1024",
            "python-memory-2048",
            "pytest-discovery",
            "pytest-suite",
        ] {
            let err = mac.execute(&temp, "{}", stage).unwrap_err();
            assert!(err.to_string().contains("requires a Linux guest"));
        }
    }

    #[test]
    fn xcode_is_mac_only() {
        let temp = tempdir().unwrap();
        let docker = Docker::new(
            format!("sha256:{}", "a".repeat(64)),
            temp.path().into(),
            Isolation::Docker,
        )
        .unwrap();
        for stage in ["swift-build", "xcode-test"] {
            assert_eq!(input("{}", stage).unwrap().1, 2 * 1024 * 1024);
            assert!(
                docker
                    .execute(&temp, "{}", stage)
                    .unwrap_err()
                    .to_string()
                    .contains("macOS worker")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn host_wait_distinguishes_deadline_from_exit_code_and_invalid_output() {
        let mut sleep = Command::new("/bin/sleep");
        sleep.arg("10");
        let error = run(sleep, Duration::from_secs(1), 32).unwrap_err();
        assert_eq!(
            error.downcast_ref::<ProcessDeadline>().unwrap().seconds(),
            1
        );
        let mut exit = Command::new("/bin/sh");
        exit.args(["-c", "exit 124"]);
        assert_eq!(
            run(exit, Duration::from_secs(2), 32).unwrap().0.code(),
            Some(124)
        );
        let mut excess = Command::new("/usr/bin/printf");
        excess.arg("12345");
        assert!(
            !run(excess, Duration::from_secs(2), 4)
                .unwrap_err()
                .is::<ProcessDeadline>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_transport_does_not_truncate_oversize_replies_into_valid_results() {
        let reply = || {
            let mut command = Command::new("/usr/bin/printf");
            command.arg("12345");
            command
        };
        let duration = Duration::from_secs(2);
        assert_eq!(run(reply(), duration, 5).unwrap().1, b"12345");
        assert!(run(reply(), duration, 4).is_err());
    }

    #[test]
    fn fixed_container_has_no_host_mounts_or_network() {
        let image = format!("sha256:{}", "b".repeat(64));
        let runner =
            Docker::new(image.clone(), "/tmp/test.sock".into(), Isolation::Docker).unwrap();
        let temp = tempdir().unwrap();
        for stage in [
            "test",
            "workspace-test",
            "workspace-build",
            "workspace-typecheck",
            "node",
            "node-tests",
            "rust-tests",
            "rust-tests-large",
            "rust-tests-lean",
            "rust-check",
            "rust-tests-release",
            "python",
            "python-tests",
            "python-tool-tests",
            "python-image-tests",
            "python-memory-512",
            "python-memory-1024",
            "python-memory-2048",
            "python-helper-tests",
            "python-helper-noexec",
            "python-helper-exec",
            "python-timing",
            "python-timing-helpers",
            "pytest-discovery",
            "pytest-suite",
            "python-api",
            "python-generator",
            "node-command",
            "browser",
            "render-html",
            "render-browser",
            "semgrep",
            "osv",
            "gitleaks",
            "swiftlint",
            "apple",
        ] {
            let cmd = runner.stage_command(&temp, stage);
            let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
            for required in [
                "--pull=never",
                "--network=none",
                "--cap-drop=ALL",
                "--read-only",
                "--security-opt=no-new-privileges",
                "--user=1000:1000",
                "--rm",
                if stage.starts_with("workspace-") {
                    "--pids-limit=256"
                } else if rust_stage(stage) {
                    "--pids-limit=128"
                } else if matches!(stage, "browser" | "render-browser") {
                    "--pids-limit=160"
                } else {
                    "--pids-limit=64"
                },
                if stage.starts_with("workspace-") {
                    "--memory=3g"
                } else if matches!(
                    stage,
                    "rust-tests-large" | "rust-tests-lean" | "rust-tests-release" | "rust-check"
                ) {
                    "--memory=6g"
                } else if matches!(stage, "rust-tests" | "python-memory-2048") {
                    "--memory=2g"
                } else if matches!(stage, "render-browser" | "python-memory-1024") {
                    "--memory=1g"
                } else {
                    "--memory=512m"
                },
                if stage.starts_with("workspace-") {
                    "--cpus=3"
                } else if matches!(
                    stage,
                    "rust-tests-large" | "rust-tests-lean" | "rust-tests-release" | "rust-check"
                ) {
                    "--cpus=4"
                } else if matches!(stage, "render-browser" | "rust-tests") {
                    "--cpus=2"
                } else {
                    "--cpus=1"
                },
                "--env=npm_config_update_notifier=false",
                &image,
            ] {
                assert!(args.contains(&required), "missing {required}");
            }
            assert_eq!(
                args.iter().any(|a| a.starts_with("--tmpfs=/fixtures:")),
                workspace(stage)
                    || matches!(stage, "python-helper-tests" | "python-timing-helpers")
                    || helper_comparison(stage)
            );
            assert_eq!(
                args.contains(&"--env=TMPDIR=/fixtures"),
                workspace(stage)
                    || matches!(stage, "python-helper-tests" | "python-timing-helpers")
                    || helper_comparison(stage)
            );
            assert!(args.contains(&"--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777"));
            if timing_stage(stage) {
                assert_eq!(docker_deadline(stage), Duration::from_secs(126));
                assert_eq!(input("{}", stage).unwrap().1, 65536);
                assert!(args.contains(&"--entrypoint=python3"));
                assert_eq!(args.contains(&"--tmpfs=/fixtures:rw,exec,nosuid,nodev,size=16m,mode=0700,uid=1000,gid=1000"),stage=="python-timing-helpers");
                assert!(args.ends_with(&[
                    "-I",
                    "-B",
                    "-c",
                    &python_guest(include_str!("guest/suite.py")),
                    stage
                ]));
            }
            if helper_comparison(stage) {
                let mode = if stage == "python-helper-noexec" {
                    "noexec"
                } else {
                    "exec"
                };
                let expected = format!(
                    "--tmpfs=/fixtures:rw,{mode},nosuid,nodev,size=16m,mode=0700,uid=1000,gid=1000"
                );
                assert_eq!(
                    args.iter()
                        .copied()
                        .filter(|v| v.starts_with("--tmpfs=/fixtures:"))
                        .collect::<Vec<_>>(),
                    [expected.as_str()]
                );
                assert!(args.contains(&"--entrypoint=python3"));
                assert!(args.ends_with(&[
                    "-I",
                    "-B",
                    "-c",
                    &python_guest(include_str!("guest/suite.py")),
                    stage
                ]));
                assert_eq!(docker_deadline(stage), Duration::from_secs(66));
                assert_eq!(input("{}", stage).unwrap().1, 65536);
            }
            if stage == "python-helper-tests" {
                assert!(args.contains(
                    &"--tmpfs=/fixtures:rw,exec,nosuid,nodev,size=16m,mode=0700,uid=1000,gid=1000"
                ));
                assert_eq!(docker_deadline(stage), Duration::from_secs(66));
                assert_eq!(input("{}", stage).unwrap().1, 65536);
            }
            if matches!(
                stage,
                "python"
                    | "python-tests"
                    | "python-tool-tests"
                    | "python-helper-tests"
                    | "python-api"
            ) {
                let script = args.last().unwrap();
                assert_eq!(script.matches("def load_project(target):").count(), 1);
                assert!(!script.contains("# insert trusted imports.py"));
                assert!(args.windows(3).any(|a| a == ["-I", "-B", "-c"]));
            }
            if memory_stage(stage) {
                let (limit, swap) = if stage == "python-memory-512" {
                    ("512", "--memory-swap=512m")
                } else if stage == "python-memory-1024" {
                    ("1024", "--memory-swap=1g")
                } else {
                    ("2048", "--memory-swap=2g")
                };
                assert!(args.contains(&"--entrypoint=python3") && args.contains(&swap));
                let program = python_guest(include_str!("guest/suite.py"));
                assert!(args.ends_with(&[
                    "-I",
                    "-B",
                    "-c",
                    include_str!("guest/memory.py"),
                    limit,
                    &program
                ]));
                assert_eq!(docker_deadline(stage), Duration::from_secs(126));
                assert_eq!(input("{}", stage).unwrap().1, 65536 + 32);
            }
            if stage == "python-image-tests" {
                assert!(args.contains(&"--entrypoint=python3"));
                let program = python_guest(include_str!("guest/suite.py"));
                assert!(args.ends_with(&["-I", "-B", "-c", &program, "image-comparison"]));
                assert_eq!(docker_deadline(stage), Duration::from_secs(126));
                assert_eq!(input("{}", stage).unwrap().1, 65536);
            }
            if stage == "pytest-discovery" {
                assert!(args.contains(&"--entrypoint=python3"));
                assert_eq!(*args.last().unwrap(), include_str!("guest/discovery.py"));
                assert_eq!(docker_deadline(stage), Duration::from_secs(36));
                assert_eq!(input("{}", stage).unwrap().1, 4096);
            }
            if stage == "pytest-suite" {
                assert!(args.contains(&"--entrypoint=python3"));
                assert!(args.ends_with(&[
                    "-I",
                    "-B",
                    "-c",
                    include_str!("guest/discovery.py"),
                    "suite"
                ]));
                assert_eq!(docker_deadline(stage), Duration::from_secs(126));
                assert_eq!(input("{}", stage).unwrap().1, 4096);
            }
            if stage == "python-generator" {
                assert!(args.contains(&"--entrypoint=python3"));
                assert_eq!(*args.last().unwrap(), include_str!("guest/generator.py"));
                assert_eq!(docker_deadline(stage), Duration::from_secs(10));
                assert_eq!(input("{}", stage).unwrap().1, 160 * 1024);
            }
            if rust_stage(stage) {
                let (seconds, memory, jobs, size) = match stage {
                    "rust-tests-lean" => (240, 6, 1, 3),
                    "rust-check" => (240, 6, 2, 3),
                    "rust-tests-large" | "rust-tests-release" => (240, 6, 3, 3),
                    _ => (60, 2, 2, 1),
                };
                assert_eq!(docker_deadline(stage), Duration::from_secs(seconds));
                assert_eq!(input("{}", stage).unwrap().1, 65536);
                assert!(args.contains(&"--env=CARGO_NET_OFFLINE=true"));
                assert!(args.contains(&"--entrypoint=python3"));
                assert!(args.contains(&include_str!("guest/rust.py")));
                assert_eq!(args.last() == Some(&"check"), stage == "rust-check");
                assert_eq!(args.last() == Some(&"lean"), stage == "rust-tests-lean");
                assert_eq!(
                    args.last() == Some(&"release"),
                    stage == "rust-tests-release"
                );
                assert_eq!(
                    args.contains(&"--env=CARGO_PROFILE_TEST_CODEGEN_UNITS=512"),
                    matches!(stage, "rust-tests-lean" | "rust-check")
                );
                assert!(args.contains(&format!("--env=CARGO_BUILD_JOBS={jobs}").as_str()));
                assert!(args.contains(&format!("--memory-swap={memory}g").as_str()));
                assert!(args.contains(&format!(
                    "--tmpfs=/build:rw,exec,nosuid,nodev,size={size}g,mode=0700,uid=1000,gid=1000"
                ).as_str()));
            }
            assert!(input("{}", stage).is_ok());
            assert!(!args.iter().any(|a| {
                ["-v", "--volume", "--mount", "--privileged", "--device"]
                    .iter()
                    .any(|flag| a.starts_with(flag))
            }));
        }
    }
}
