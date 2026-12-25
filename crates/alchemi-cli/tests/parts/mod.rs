//! A repository that several parts work on. Every gate run is repeated with a
//! server, which has to give the same answer.
#![allow(dead_code)]
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
};

pub fn command(p: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(p);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

/// A running `alchemi serve` that ends with the test.
pub struct Server {
    child: Child,
    folder: tempfile::TempDir,
}

impl Server {
    pub fn start(flags: &[&str]) -> Self {
        Self::with(|command| command.args(flags))
    }

    /// Start with other settings.
    pub fn with(change: impl FnOnce(&mut Command) -> &mut Command) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let child = listen(folder.path(), change);
        Self { child, folder }
    }

    /// Start again on the same socket.
    pub fn restart(&mut self) {
        self.child = listen(self.folder.path(), |command| command);
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("own/s")
    }

    /// End the process at once, as a crash would.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    pub fn status(&self) -> Value {
        let out = command(self.folder.path(), env!("CARGO_BIN_EXE_alchemi"))
            .args(["serve", "--status", "--socket", "own/s"])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn listen(folder: &Path, change: impl FnOnce(&mut Command) -> &mut Command) -> Child {
    let mut command = command(folder, env!("CARGO_BIN_EXE_alchemi"));
    command.args(["serve", "--socket", "own/s"]);
    let mut child = change(&mut command).stderr(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    let mut log = BufReader::new(child.stderr.take().unwrap());
    log.read_line(&mut line).unwrap();
    assert!(line.contains("listening"), "{line}");
    child
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Repo {
    folder: tempfile::TempDir,
    server: OnceLock<Server>,
}

impl Repo {
    pub fn new(files: &[(&str, &str)]) -> Self {
        let repo = Self {
            folder: tempfile::tempdir().unwrap(),
            server: OnceLock::new(),
        };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.commit(files);
        repo
    }

    pub fn path(&self) -> &Path {
        self.folder.path()
    }

    pub fn git(&self, args: &[&str]) -> String {
        let identity = [
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ];
        let out = command(self.path(), "git")
            .args(identity)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// Write or, for empty text, delete files and commit the result.
    pub fn commit(&self, files: &[(&str, &str)]) -> String {
        for (name, text) in files {
            let path = self.path().join(name);
            if text.is_empty() {
                fs::remove_file(path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "change"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// One gate run with its exit code, output and messages.
    pub fn run(&self, args: &[&str], input: Option<&Value>) -> (i32, String, String) {
        let mut command = command(self.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["gate", "."]).args(args);
        finish(command, input)
    }

    /// The same twice. A server never changes an answer.
    pub fn raw(&self, args: &[&str], input: Option<&Value>) -> (i32, String, String) {
        let server = self.server.get_or_init(|| Server::start(&[]));
        let socket = server.socket();
        let own = self.run(args, input);
        let shared = [args, &["--server", socket.to_str().unwrap()]].concat();
        assert_eq!(own, self.run(&shared, input), "{args:?}");
        own
    }

    pub fn gate(&self, args: &[&str]) -> Value {
        self.follow(args, None)
    }

    /// Decide again with the earlier decision on standard input.
    pub fn follow(&self, args: &[&str], prior: Option<&Value>) -> Value {
        let mut args = args.to_vec();
        args.extend(["--format", "json"]);
        if prior.is_some() {
            args.extend(["--prior", "-"]);
        }
        let (code, out, err) = self.raw(&args, prior);
        let report: Value =
            serde_json::from_str(&out).unwrap_or_else(|_| panic!("exit {code}: {err}"));
        let expected = match report["decision"].as_str().unwrap() {
            "passed" => 0,
            "failed" => 1,
            _ => 2,
        };
        assert_eq!(code, expected, "{report:#}");
        report
    }
}

pub fn finish(mut command: Command, input: Option<&Value>) -> (i32, String, String) {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if let Some(input) = input {
        // It can refuse its arguments before it reads this.
        let _ = stdin.write_all(input.to_string().as_bytes());
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// Commit a change and review it. The working tree, the commit, the gate and
/// a server have to agree about it.
pub fn change(repo: &Repo, files: &[(&str, &str)]) -> Value {
    changed(repo, files, &[])
}

pub fn changed(repo: &Repo, files: &[(&str, &str)], flags: &[&str]) -> Value {
    repo.commit(files);
    let review = |revisions: &[&str]| {
        let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["review", ".", "--format", "json"]);
        let (code, out, err) = finish(
            {
                command.args(revisions).args(flags);
                command
            },
            None,
        );
        let report: Value =
            serde_json::from_str(&out).unwrap_or_else(|_| panic!("exit {code}: {err}"));
        assert_eq!(code, i32::from(report["findings"] != json!([])));
        report
    };
    let working = review(&["--base", "HEAD~1"]);
    let committed = review(&["--base", "HEAD~1", "--head", "HEAD"]);
    for key in ["findings", "existing", "resolved", "impact"] {
        assert_eq!(working[key], committed[key], "{key}");
    }
    let gate = repo.gate(&[&["--base", "HEAD~1"], flags].concat());
    let tasks = gate["tasks"].as_array().unwrap().iter();
    let tasks: Vec<_> = tasks.map(place).collect();
    let list = committed["findings"].as_array().unwrap().iter();
    assert_eq!(list.map(place).collect::<Vec<_>>(), tasks, "{gate:#}");
    committed
}

pub fn place(issue: &Value) -> (&str, &str, u64) {
    let text = |key: &str| issue[key].as_str().unwrap();
    (text("rule"), text("file"), issue["line"].as_u64().unwrap())
}
