//! Optional isolated verification. No host paths, inherited environment or tool-supplied commands
//! are passed into the container. A fresh copy of the exact same input is sent to every stage.
use crate::sources;
use alchemi_adapters::WebSyntax;
use alchemi_core::{Config, fingerprint};
use alchemi_sandbox::analyzer;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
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
                "Sandbox unavailable or interrupted. Check the local backend, endpoint and pinned image."
            }
            Self::Timeout => "The sandbox stage exceeded its deadline. No patch was verified.",
            Self::Changed => {
                "Project inputs changed during verification. Run alchemi_check_diff again."
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum RustBuild {
    Standard,
    Large,
    Lean,
    Check,
    Release,
}

#[derive(Default, Debug, Clone, Copy, clap::ValueEnum)]
pub enum Backend {
    #[default]
    Docker,
    Rootless,
    Microvm,
    MacosVm,
    /// The virtual machine that this command already runs in.
    EnclosingVm,
}

pub struct Runner {
    pub capture_failure_ids: bool,
    pub workspace: Option<BTreeMap<String, String>>,
    pub scope: &'static str,
    pub identity: String,
    pub image: String,
    generated: bool,
    engine: Box<dyn alchemi_sandbox::Runner>,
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
        && !alchemi_graph::imports::test_candidate(&name)
        && !alchemi_graph::imports::declaration(&name)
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

impl Runner {
    pub fn new(image: String, endpoint: PathBuf, backend: Backend) -> Result<Self> {
        use alchemi_sandbox::{Docker, Isolation, MacVm, enclosure::Enclosure};
        let mut boundary = None;
        let (scope, engine): (&str, Box<dyn alchemi_sandbox::Runner>) = match backend {
            Backend::Docker => (
                "docker-npm",
                Box::new(Docker::new(image.clone(), endpoint, Isolation::Docker)?),
            ),
            Backend::Rootless => (
                "rootless-npm",
                Box::new(Docker::new(image.clone(), endpoint, Isolation::Rootless)?),
            ),
            Backend::Microvm => (
                "microvm-npm",
                Box::new(Docker::new(image.clone(), endpoint, Isolation::Microvm)?),
            ),
            Backend::MacosVm => (
                "macos-vm-npm",
                Box::new(MacVm::new(image.clone(), endpoint)?),
            ),
            Backend::EnclosingVm => {
                let enclosure = Enclosure::new(image.clone(), endpoint)?;
                boundary = Some(enclosure.boundary());
                ("enclosing-vm-npm", Box::new(enclosure))
            }
        };
        // Preserve historical Docker IDs. Never reuse proof from a different backend.
        let identity = match (backend, boundary) {
            (Backend::Docker, _) => image.clone(),
            (_, None) => fingerprint(["sandbox/v1", scope, &image]),
            (_, Some(boundary)) => fingerprint(["sandbox/v1", scope, &image, boundary]),
        };
        Ok(Self {
            generated: false,
            capture_failure_ids: false,
            workspace: None,
            image,
            scope,
            identity,
            engine,
        })
    }
    fn stage(&self, temp: &TempDir, data: &str, stage: &str) -> Result<bool, Failure> {
        let (status, _) = self
            .engine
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
        if self.workspace.is_some() {
            self.stage(&temp, data, &format!("workspace-{stage}"))
        } else {
            self.stage(&temp, data, stage)
        }
    }

    pub fn node_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self.engine.execute(&tempdir()?, data, "node-tests")?;
        ensure!(status.success(), "Node suite unavailable");
        Ok(bytes)
    }

    pub fn python_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self.engine.execute(&tempdir()?, data, "python-tests")?;
        ensure!(status.success(), "Python suite unavailable");
        Ok(bytes)
    }

    pub fn pytest_default(&self, data: &str, full: bool) -> Result<Vec<u8>> {
        let stage = if full {
            "pytest-suite"
        } else {
            "pytest-discovery"
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "{stage} unavailable or incomplete");
        Ok(bytes)
    }

    pub fn python_memory_suite(&self, data: &str, limit: u32) -> Result<Vec<u8>> {
        let stage = match limit {
            512 => "python-memory-512",
            1024 => "python-memory-1024",
            2048 => "python-memory-2048",
            _ => anyhow::bail!("unsupported Python memory limit"),
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "Python memory comparison unavailable");
        Ok(bytes)
    }

    pub fn python_image_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self
            .engine
            .execute(&tempdir()?, data, "python-image-tests")?;
        ensure!(status.success(), "Python image comparison unavailable");
        Ok(bytes)
    }

    pub fn python_helper_comparison(&self, data: &str, executable: bool) -> Result<Vec<u8>> {
        let stage = if executable {
            "python-helper-exec"
        } else {
            "python-helper-noexec"
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "Python helper comparison unavailable");
        Ok(bytes)
    }

    pub fn python_timing_suite(&self, data: &str, helpers: bool) -> Result<Vec<u8>> {
        let stage = if helpers {
            "python-timing-helpers"
        } else {
            "python-timing"
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "Python timing unavailable");
        Ok(bytes)
    }

    pub fn python_helper_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self
            .engine
            .execute(&tempdir()?, data, "python-helper-tests")?;
        ensure!(status.success(), "Python helper suite unavailable");
        Ok(bytes)
    }

    pub fn python_tool_suite(&self, data: &str) -> Result<Vec<u8>> {
        let (status, bytes) = self
            .engine
            .execute(&tempdir()?, data, "python-tool-tests")?;
        ensure!(status.success(), "Python tool suite unavailable");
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
        let (status, bytes) = self.engine.execute(&temp, data, stage).map_err(
            |_| "API sandbox unavailable. Check the backend and the 64 KiB reply limit.",
        )?;
        match status.code() {
            Some(0) => Ok(bytes),
            Some(22) => Err("A response exceeded 16 KiB. Use a smaller example."),
            Some(23) => Err("The HTTP connection ended without a complete response."),
            Some(124) => Err("The request or scenario timed out. Check for a stalled handler."),
            _ => Err("The HTTP server was unavailable. Check the image and exported handler."),
        }
    }

    pub fn generated_browser(image: String, endpoint: PathBuf) -> Result<Self> {
        let mut runner = Self::new(image, endpoint, Backend::Docker)?;
        runner.generated = true;
        Ok(runner)
    }

    pub fn render_html(&self, data: &str) -> Result<String> {
        let (status, bytes) = self.engine.execute(&tempdir()?, data, "render-html")?;
        ensure!(
            status.success(),
            "renderer failed or produced no usable page"
        );
        let page =
            String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("expected a UTF-8 page"))?;
        ensure!(!page.trim().is_empty(), "empty rendered page");
        Ok(page)
    }

    pub fn journey(&self, data: &str) -> Result<Vec<u8>> {
        let stage = if self.generated {
            "render-browser"
        } else {
            "browser"
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "browser unavailable");
        Ok(bytes)
    }

    pub fn command(&self, data: &str, generator: bool) -> Result<Vec<u8>> {
        let stage = if generator {
            "python-generator"
        } else {
            "node-command"
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "command guest unavailable");
        Ok(bytes)
    }

    pub fn rust_tests(&self, data: &str, profile: RustBuild) -> Result<Vec<u8>> {
        let stage = match profile {
            RustBuild::Standard => "rust-tests",
            RustBuild::Large => "rust-tests-large",
            RustBuild::Check => "rust-check",
            RustBuild::Lean => "rust-tests-lean",
            RustBuild::Release => "rust-tests-release",
        };
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "Rust guest unavailable");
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
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        match status.code() {
            Some(0) => Ok(Some(bytes)),
            Some(20) => Ok(None),
            _ => bail!("example unavailable"),
        }
    }

    pub fn analyze(&self, data: &str, stage: &str) -> Result<String> {
        ensure!(
            analyzer(stage) || stage == "swift-build",
            "unsupported scanner"
        );
        let (status, bytes) = self.engine.execute(&tempdir()?, data, stage)?;
        ensure!(status.success(), "scanner stage failed");
        String::from_utf8(bytes).context("invalid scanner encoding")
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
        let snapshot_id = fingerprint([self.identity.as_str(), input.data.as_str()]);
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
        assert!(
            Runner::new(
                "node:latest".into(),
                "/tmp/docker.sock".into(),
                Backend::Docker
            )
            .is_err()
        );
        assert!(Runner::new(id, "tcp://example.test".into(), Backend::Docker).is_err());
        for path in [
            "test.js",
            "test/setup.ts",
            "src/__tests__/test.ts",
            "src/a.test.js",
            "src/a.spec.jsx",
            "src/e2e/setup.mjs",
            "src/order.e2e.ts",
            "src/order-test.js",
            "src/order.d.cts",
            "src/.private/a.ts",
        ] {
            assert!(!eligible_target(path));
        }
        assert!(eligible_target("src/components/price.tsx"));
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
