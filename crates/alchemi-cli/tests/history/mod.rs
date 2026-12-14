use std::{fs, path::Path, process::Command};

pub fn command(root: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

pub fn git(root: &Path, args: &[&str]) -> String {
    let result = command(root, "git").args(args).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

pub fn project(spec: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("contract.json"), spec).unwrap();
    git(dir.path(), &["init", "-q", "repo"]);
    dir
}

pub fn commit(p: &Path, file: &str, content: &str) -> String {
    fs::write(p.join(file), content).unwrap();
    git(p, &["add", "."]);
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
            "--allow-empty",
            "-qm",
            "PRIVATE_MESSAGE",
        ],
    );
    git(p, &["rev-parse", "HEAD"])
}
