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

pub struct Docker {
    image: String,
    socket: PathBuf,
}

fn wait(child: &mut Child, limit: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Docker operation timed out or failed");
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

impl Docker {
    pub fn new(image: String, socket: PathBuf) -> Result<Self> {
        ensure!(
            image.strip_prefix("sha256:").is_some_and(|s| s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))),
            "expected a full image ID"
        );
        ensure!(
            socket.is_absolute() && socket.to_str().is_some(),
            "expected an absolute local Docker socket path"
        );
        Ok(Self { image, socket })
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
        command
            .args([
                "run",
                "--rm",
                "--interactive",
                "--init",
                "--pull=never",
                "--network=none",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--read-only",
                if stage == "browser" {
                    "--pids-limit=160"
                } else {
                    "--pids-limit=64"
                },
                "--memory=512m",
                "--memory-swap=512m",
                "--cpus=1",
                "--log-driver=none",
                "--user=1000:1000",
                "--workdir=/work",
                "--env=HOME=/tmp",
                "--env=npm_config_update_notifier=false",
                "--label=io.alchemi.sandbox=1",
                "--tmpfs=/work:rw,nosuid,nodev,size=64m,mode=0700,uid=1000,gid=1000",
                "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777",
                if analyzer(stage) || matches!(stage, "python" | "python-tests" | "python-api") {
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
            "node-api" => command.args(["-e", include_str!("guest/api.cjs")]),
            "python-api" => command.args(["-I", "-B", "-c", include_str!("guest/api.py")]),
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
            "python-tests" => command.args(["-I", "-B", "-c", include_str!("guest/suite.py")]),
            "python" => command.args(["-I", "-B", "-c", include_str!("guest/case.py")]),
            _ => command.args(["-e", include_str!("guest/sandbox.cjs"), stage]),
        };
        command
    }
}

impl Runner for Docker {
    fn execute(&self, temp: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)> {
        ensure!(
            analyzer(stage)
                || matches!(
                    stage,
                    "build"
                        | "typecheck"
                        | "test"
                        | "node"
                        | "node-tests"
                        | "python"
                        | "python-tests"
                        | "browser"
                        | "node-api"
                        | "python-api"
                ),
            "unsupported stage"
        );
        let mut stdin = tempfile::tempfile()?;
        stdin.write_all(data.as_bytes())?;
        stdin.rewind()?;
        let mut command = self.stage_command(temp, stage);
        let scanner = analyzer(stage);
        let limit = if scanner { 2 * 1024 * 1024 } else { 65536 };
        if scanner
            || matches!(
                stage,
                "node"
                    | "python"
                    | "node-tests"
                    | "python-tests"
                    | "browser"
                    | "node-api"
                    | "python-api"
            )
        {
            command.stdout(Stdio::piped());
        }
        let mut child = command.stdin(stdin).spawn()?;
        let reader = child.stdout.take().map(|pipe| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.take(limit + 1).read_to_end(&mut bytes)?;
                ensure!(bytes.len() as u64 <= limit, "excessive sandbox output");
                Ok::<_, anyhow::Error>(bytes)
            })
        });
        let result = wait(
            &mut child,
            Duration::from_secs(if scanner { 60 } else { 10 }),
        );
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
        let bytes = match reader {
            Some(handle) => handle
                .join()
                .map_err(|_| anyhow::anyhow!("sandbox reader failed"))??,
            None => Vec::new(),
        };
        Ok((result?, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn fixed_container_has_no_host_mounts_or_network() {
        let image = format!("sha256:{}", "b".repeat(64));
        let runner = Docker::new(image.clone(), "/tmp/test.sock".into()).unwrap();
        let temp = tempdir().unwrap();
        for stage in [
            "test",
            "node",
            "node-tests",
            "python",
            "python-tests",
            "browser",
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
                if stage == "browser" {
                    "--pids-limit=160"
                } else {
                    "--pids-limit=64"
                },
                "--memory=512m",
                "--cpus=1",
                "--env=npm_config_update_notifier=false",
                &image,
            ] {
                assert!(args.contains(&required), "missing {required}");
            }
            assert!(!args.iter().any(|a| {
                ["-v", "--volume", "--mount", "--privileged", "--device"]
                    .iter()
                    .any(|flag| a.starts_with(flag))
            }));
        }
    }
}
