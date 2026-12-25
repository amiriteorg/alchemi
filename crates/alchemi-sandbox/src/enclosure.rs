//! Stages inside the virtual machine that Alchemi itself runs in. The machine
//! is the boundary: it owns the network, and nothing outlives it. Alchemi adds
//! what a container gives elsewhere: a fresh folder for each stage, no way to
//! the project or to the expected answers, limits and a clean end.
use crate::{Runner, validate};
#[cfg(not(target_os = "linux"))]
use anyhow::bail;
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::ExitStatus,
};
use tempfile::TempDir;

#[cfg(target_os = "linux")]
mod checks;
#[cfg(target_os = "linux")]
mod folder;
#[cfg(target_os = "linux")]
mod landlock;
#[cfg(target_os = "linux")]
mod processes;
#[cfg(target_os = "linux")]
mod room;
#[cfg(target_os = "linux")]
mod stage;
#[cfg(any(test, target_os = "linux"))]
mod statement;
#[cfg(target_os = "linux")]
mod supervisor;

/// The hidden command that supervises one stage.
pub const COMMAND: &str = "enclosed-stage";

/// These need nothing but an interpreter, a browser or npm. The others bring
/// tools, mounts or limits of their own and stay with Docker.
fn supported(stage: &str) -> bool {
    matches!(
        stage,
        "build"
            | "typecheck"
            | "test"
            | "node"
            | "node-tests"
            | "node-api"
            | "python"
            | "python-tests"
            | "python-api"
            | "browser"
    )
}

#[cfg_attr(not(target_os = "linux"), expect(dead_code))]
pub struct Enclosure {
    image: String,
    file: PathBuf,
    boundary: &'static str,
}

impl Enclosure {
    /// Check this machine against the statement in `file` and against the
    /// image that the operator expects.
    pub fn new(image: String, file: PathBuf) -> Result<Self> {
        validate(&image, &file)?;
        let boundary = boundary(&image, &file)?;
        Ok(Self {
            image,
            file,
            boundary,
        })
    }

    /// What holds a stage back here. A result belongs to exactly this.
    pub fn boundary(&self) -> &'static str {
        self.boundary
    }
}

#[cfg(target_os = "linux")]
fn boundary(image: &str, file: &Path) -> Result<&'static str> {
    let statement = checks::current(image, file)?;
    // The expected answers are in this process. No stage may read them there.
    checks::unreadable()?;
    Ok(match (statement.allowlist, statement.landlock) {
        (false, true) => "network=none landlock",
        (true, true) => "network=allowlist landlock",
        (false, false) => "network=none",
        (true, false) => "network=allowlist",
    })
}

#[cfg(not(target_os = "linux"))]
fn boundary(_: &str, _: &Path) -> Result<&'static str> {
    bail!("enclosing-vm requires Linux")
}

impl Runner for Enclosure {
    fn execute(&self, _: &TempDir, data: &str, stage: &str) -> Result<(ExitStatus, Vec<u8>)> {
        let limit = crate::limit(stage)?;
        ensure!(supported(stage), "stage requires a Linux container");
        start(self, data, stage, limit)
    }
}

#[cfg(target_os = "linux")]
use stage::start;

#[cfg(not(target_os = "linux"))]
fn start(_: &Enclosure, _: &str, _: &str, _: u64) -> Result<(ExitStatus, Vec<u8>)> {
    bail!("enclosing-vm requires Linux")
}

/// Run one stage for the process at the other end of standard input, and give
/// back the exit code of its program.
#[cfg(target_os = "linux")]
pub fn supervise(stage: &str, image: &str, file: &Path) -> Result<u8> {
    ensure!(supported(stage), "stage requires a Linux container");
    supervisor::run(stage, image, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_with_mounts_or_limits_of_their_own_stay_with_docker() {
        for stage in ["build", "test", "node-tests", "python-api", "browser"] {
            assert!(supported(stage), "{stage}");
        }
        for stage in [
            "workspace-test",
            "python-helper-tests",
            "python-tool-tests",
            "python-memory-512",
            "pytest-suite",
            "rust-tests",
            "render-browser",
            "node-command",
            "semgrep",
            "swift-build",
            "",
        ] {
            assert!(!supported(stage), "{stage}");
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn other_systems_refuse_before_they_read_the_statement() {
        let error = Enclosure::new(format!("sha256:{}", "a".repeat(64)), "/missing".into());
        assert!(error.err().unwrap().to_string().contains("requires Linux"));
    }
}
