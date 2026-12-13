//! Optional Docker verification. No host paths, inherited environment or tool-supplied commands
//! are passed into the container. A fresh copy of the exact same input is sent to every stage.
use crate::sources;
use alchemi_adapters::WebSyntax;
use alchemi_core::{Config, fingerprint};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempdir};

// Do not expose paths, subprocess output or raw project data across the MCP boundary.
#[derive(Debug)]
pub enum Failure {
    Snapshot,
    Runtime,
    Timeout,
    Changed,
}

impl Failure {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Snapshot => {
                "Cannot prepare the npm snapshot. Check the src target, root build/test scripts and file limits."
            }
            Self::Runtime => {
                "Sandbox unavailable or interrupted. Check the local Docker socket and pinned Node image."
            }
            Self::Timeout => "The sandbox stage exceeded its deadline. No patch was verified.",
            Self::Changed => {
                "Project inputs changed during verification. Run alchemi_check_diff again."
            }
        }
    }
}

pub struct Runner {
    pub image: String,
    socket: PathBuf,
}

pub struct Outcome {
    pub sandbox_id: String,
    pub duration_ms: u64,
    pub build: bool,
    pub tests: Option<bool>,
    pub typecheck: Option<bool>,
    pub snapshot_id: String,
}

struct Bundle {
    data: String,
    typecheck: bool,
}

fn eligible_target(file: &str) -> bool {
    let name = file.to_ascii_lowercase();
    name.starts_with("src/")
        && !name.split('/').any(|p| {
            matches!(p, "test" | "tests" | "__tests__" | "spec" | "specs")
                || p.starts_with('.')
                || p.starts_with("test.")
                || p.contains(".test.")
                || p.contains(".spec.")
        })
}

fn bundle(
    root: &Path,
    file: &str,
    original: &str,
    candidate: &str,
    config: &Config,
) -> Result<Bundle> {
    ensure!(
        eligible_target(file),
        "only non-test src files are supported"
    );
    ensure!(sources::config(root)?.same_policy(config), "policy changed");
    let manifest = sources::read(&root.join("package.json"))?;
    let package: Value = serde_json::from_str(&manifest)?;
    let scripts = package["scripts"]
        .as_object()
        .context("missing npm scripts")?;
    let valid = |name: &str| {
        scripts
            .get(name)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    let typecheck = scripts.contains_key("typecheck");
    ensure!(
        valid("build") && valid("test") && (!typecheck || valid("typecheck")),
        "invalid npm scripts"
    );

    let mut files = BTreeMap::new();
    files.insert("package.json".to_string(), manifest);
    let tsconfig = root.join("tsconfig.json");
    match fs::symlink_metadata(&tsconfig) {
        Ok(_) => {
            files.insert("tsconfig.json".to_string(), sources::read(&tsconfig)?);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let mut size: usize = files.values().map(String::len).sum();
    let paths = sources::files(root, None, &WebSyntax::default(), Default::default())?;
    for (name, _) in paths {
        if name.split('/').any(|s| s.starts_with('.')) {
            continue;
        }
        ensure!(
            sources::valid_relative_path(&name) && files.len() < 1000,
            "unsupported path or too many files"
        );
        let text = sources::read(&root.join(&name))?;
        let content = if name == file {
            ensure!(text == original, "stale target");
            candidate.to_owned()
        } else {
            text
        };
        size += content.len() + name.len();
        ensure!(size <= 8 * 1024 * 1024, "snapshot too large");
        files.insert(name, content);
    }
    ensure!(files.contains_key(file), "target no longer selected");
    Ok(Bundle {
        data: serde_json::to_string(&files)?,
        typecheck,
    })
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

fn analyzer(stage: &str) -> bool {
    matches!(
        stage,
        "semgrep" | "gitleaks" | "osv" | "swiftlint" | "apple"
    )
}

impl Runner {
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
                command.args(["-I", "-B", "-c", include_str!("analyzers/local.py"), name])
            }
            "node-api" => command.args(["-e", include_str!("audit/api.cjs")]),
            "python-api" => command.args(["-I", "-B", "-c", include_str!("audit/api.py")]),
            "browser" => command.args(["-e", include_str!("audit/browser.cjs")]),
            "node" => command.args(["-e", include_str!("audit/case.cjs")]),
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
                include_str!("audit/suite.cjs"),
            ]),
            "python-tests" => command.args(["-I", "-B", "-c", include_str!("audit/suite.py")]),
            "python" => command.args(["-I", "-B", "-c", include_str!("audit/case.py")]),
            _ => command.args(["-e", include_str!("sandbox.cjs"), stage]),
        };
        command
    }

    fn stage(&self, temp: &TempDir, data: &str, stage: &str) -> Result<bool, Failure> {
        let (status, _) = self
            .execute(temp, data, stage)
            .map_err(|_| Failure::Runtime)?;
        match status.code() {
            Some(0) => Ok(true),
            Some(20) => Ok(false),
            Some(124) => Err(Failure::Timeout),
            _ => Err(Failure::Runtime),
        }
    }

    pub fn npm(&self, data: &str, stage: &str) -> Result<bool, Failure> {
        if !matches!(stage, "build" | "typecheck" | "test") {
            return Err(Failure::Runtime);
        }
        let temp = tempdir().map_err(|_| Failure::Runtime)?;
        self.stage(&temp, data, stage)
    }

    pub fn node_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self.execute(&tempdir()?, data, "node-tests")?;
        ensure!(status.success(), "Node suite unavailable");
        Ok(bytes)
    }

    pub fn python_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self.execute(&tempdir()?, data, "python-tests")?;
        ensure!(status.success(), "Python suite unavailable");
        Ok(bytes)
    }

    pub fn api(
        &self,
        runtime: alchemi_core::audit::Runtime,
        data: &str,
    ) -> Result<Vec<u8>, &'static str> {
        use alchemi_core::audit::Runtime;
        let stage = match runtime {
            Runtime::Node => "node-api",
            Runtime::Python => "python-api",
        };
        let temp = tempdir().map_err(|_| "Cannot prepare an isolated API run.")?;
        let (status, bytes) = self
            .execute(&temp, data, stage)
            .map_err(|_| "API sandbox unavailable. Check Docker and the 64 KiB reply limit.")?;
        match status.code() {
            Some(0) => Ok(bytes),
            Some(22) => Err("A response exceeded 16 KiB. Use a smaller example."),
            Some(23) => Err("The HTTP connection ended without a complete response."),
            Some(124) => Err("The request or scenario timed out. Check for a stalled handler."),
            _ => Err("The HTTP server was unavailable. Check the image and exported handler."),
        }
    }

    pub fn journey(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self.execute(&tempdir()?, data, "browser")?;
        ensure!(status.success(), "browser unavailable");
        Ok(bytes)
    }

    pub fn example(
        &self,
        runtime: alchemi_core::audit::Runtime,
        data: &str,
    ) -> Result<Option<Vec<u8>>> {
        use alchemi_core::audit::Runtime;
        let stage = match runtime {
            Runtime::Python => "python",
            Runtime::Node => "node",
        };
        let (status, bytes) = self.execute(&tempdir()?, data, stage)?;
        match status.code() {
            Some(0) => Ok(Some(bytes)),
            Some(20) => Ok(None),
            _ => bail!("example unavailable"),
        }
    }

    pub fn analyze(&self, data: &str, stage: &str) -> Result<String> {
        ensure!(analyzer(stage), "unsupported scanner");
        let (status, bytes) = self.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "scanner stage failed");
        String::from_utf8(bytes).context("invalid scanner encoding")
    }

    fn execute(&self, temp: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)> {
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

    pub fn verify(
        &self,
        root: &Path,
        file: &str,
        original: &str,
        candidate: &str,
        config: &Config,
    ) -> Result<Outcome, Failure> {
        let start = Instant::now();
        let temp = tempdir().map_err(|_| Failure::Runtime)?;
        let input =
            bundle(root, file, original, candidate, config).map_err(|_| Failure::Snapshot)?;
        let snapshot_id = fingerprint([self.image.as_str(), input.data.as_str()]);
        let build = self.stage(&temp, &input.data, "build")?;
        let typecheck = if build && input.typecheck {
            Some(self.stage(&temp, &input.data, "typecheck")?)
        } else {
            None
        };
        let tests = if build && typecheck != Some(false) {
            Some(self.stage(&temp, &input.data, "test")?)
        } else {
            None
        };
        let current =
            bundle(root, file, original, candidate, config).map_err(|_| Failure::Changed)?;
        if current.data != input.data {
            return Err(Failure::Changed);
        }
        Ok(Outcome {
            sandbox_id: format!(
                "alchemi-{}",
                temp.path()
                    .file_name()
                    .ok_or(Failure::Runtime)?
                    .to_string_lossy()
            ),
            duration_ms: start.elapsed().as_millis() as u64,
            build,
            tests,
            typecheck,
            snapshot_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_mutable_images_remote_endpoints_and_non_source_targets() {
        let id = format!("sha256:{}", "b".repeat(64));
        assert!(Runner::new("node:latest".into(), "/tmp/docker.sock".into()).is_err());
        assert!(Runner::new(id, "tcp://example.test".into()).is_err());
        for path in [
            "test.js",
            "test/setup.ts",
            "src/__tests__/test.ts",
            "src/a.test.js",
            "src/a.spec.jsx",
            "src/.private/a.ts",
        ] {
            assert!(!eligible_target(path));
        }
        assert!(eligible_target("src/components/price.tsx"));
    }

    #[test]
    fn fixed_container_has_no_host_mounts_or_network() {
        let image = format!("sha256:{}", "b".repeat(64));
        let runner = Runner::new(image.clone(), "/tmp/test.sock".into()).unwrap();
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

    #[test]
    fn snapshot_excludes_private_data_and_rejects_stale_input() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/app.js"), "debugger;").unwrap();
        fs::write(root.join("src/.hidden.js"), "private").unwrap();
        fs::write(root.join("src/ignored.js"), "private").unwrap();
        fs::write(root.join(".gitignore"), "ignored.js\n").unwrap();
        fs::write(root.join(".env"), "private").unwrap();
        let build =
            |original: &str| bundle(root, "src/app.js", original, "ok();", &Config::default());
        assert!(build("debugger;").is_err());
        fs::write(
            root.join("package.json"),
            r#"{"scripts":{"build":"node build.js","test":"node --test"}}"#,
        )
        .unwrap();
        assert!(build("changed").is_err());
        let snapshot = build("debugger;").unwrap();
        assert!(!snapshot.typecheck);
        assert!(snapshot.data.contains("ok();"));
        assert!(!snapshot.data.contains("private"));
        assert!(!snapshot.data.contains("debugger;"));
        fs::write(
            root.join(".alchemi.toml"),
            include_str!("../../../fixtures/arena/project.toml"),
        )
        .unwrap();
        assert_eq!(
            build("debugger;").err().unwrap().to_string(),
            "policy changed"
        );
    }
}
