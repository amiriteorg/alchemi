//! One process keeps bases for many gate runs. That may only change the time.
#![cfg(unix)]
mod parts;

use parts::{Repo, Server, command, finish};
use serde_json::{Value, json};
use std::{
    fs::{self, Permissions},
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Stdio,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CLEAN: &str = "export function load() {\n  return read();\n}\n";
const BAD: &str = "export function load() {\n  try { return read(); } catch {}\n}\n";
const TEST: &str =
    "import { load } from './a';\ntest('loads', () => {\n  expect(load()).toBe(1);\n});\n";

/// A base commit and one more with a finding.
fn change() -> (Repo, String) {
    let repo = Repo::new(&[("src/a.ts", CLEAN), ("src/a.test.ts", TEST)]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[("src/a.ts", BAD)]);
    (repo, base)
}

fn ask(root: &Path, base: &str, head: &str, socket: &Path) -> (i32, String, String) {
    let mut command = command(root, env!("CARGO_BIN_EXE_alchemi"));
    command.args(["gate", ".", "--base", base, "--head", head, "--server"]);
    command.arg(socket);
    finish(command, None)
}

fn index(server: &Server) -> Value {
    server.status()["index"].clone()
}

#[test]
fn all_parts_and_the_whole_share_one_reading_of_the_base() {
    let (repo, base) = change();
    repo.git(&["branch", "part-0"]);
    for n in 1..6 {
        repo.git(&["checkout", "-q", "-b", &format!("part-{n}"), &base]);
        repo.commit(&[(&format!("src/{n}.ts"), BAD)]);
    }
    // Parts work in worktrees of one repository.
    let folder = tempfile::tempdir().unwrap();
    let tree = folder.path().join("tree");
    let place = tree.to_str().unwrap();
    repo.git(&["worktree", "add", "-q", "--detach", place, &base]);
    let server = Server::start(&[]);
    thread::scope(|scope| {
        for n in 0..6 {
            let root = if n % 2 == 0 { repo.path() } else { &tree };
            let (repo, base, socket) = (&repo, &base, server.socket());
            scope.spawn(move || {
                let head = format!("part-{n}");
                let own = repo.run(&["--base", base, "--head", &head], None);
                assert_eq!(own.0, 1);
                assert_eq!(ask(root, base, &head, &socket), own);
            });
        }
    });
    let status = server.status();
    assert_eq!(status["requests"], 6);
    let index = &status["index"];
    assert_eq!([&index["misses"], &index["hits"]], [1, 5]);
    assert_eq!(index["bytes"], index["peakBytes"]);
    // Only the base stays. A branch that moves is seen at once.
    repo.git(&["checkout", "-q", "part-1"]);
    repo.commit(&[("src/1.ts", CLEAN), ("src/1.test.ts", "import './1';\n")]);
    assert_eq!(ask(&tree, &base, "part-1", &server.socket()).0, 0);
    // Another copy of the project never gets what this one has.
    let copy = folder.path().join("copy");
    repo.git(&["clone", "-q", ".", copy.to_str().unwrap()]);
    assert_eq!(ask(&copy, &base, "HEAD", &server.socket()).0, 0);
    assert_eq!(self::index(&server)["misses"], 2);
}

#[test]
fn other_exclusions_or_limits_need_another_base() {
    let (repo, base) = change();
    let server = Server::start(&[]);
    let socket = server.socket();
    let socket = socket.to_str().unwrap();
    for (flags, misses) in [
        (&["--exclude", "src/a.test.ts"][..], 1),
        (&["--large-snapshot"], 2),
        (&[], 3),
        (&["--large-snapshot"], 3),
    ] {
        let args = [&["--base", &base], flags].concat();
        let shared = [&args[..], &["--server", socket]].concat();
        assert_eq!(repo.run(&shared, None), repo.run(&args, None));
        assert_eq!(index(&server)["misses"], misses, "{flags:?}");
    }
}

#[test]
fn the_index_stays_within_its_limit() {
    // Each base takes a bit more than 600 KiB, so only one fits.
    let filler = format!("// {}\n", "x".repeat(600 * 1024));
    let repo = Repo::new(&[("src/a.ts", CLEAN), ("src/big.ts", &filler)]);
    let bases: Vec<_> = (0..2)
        .map(|n| repo.commit(&[("src/a.ts", &format!("{CLEAN}// {n}\n"))]))
        .collect();
    repo.commit(&[("src/a.ts", BAD)]);
    let server = Server::start(&["--memory-mib", "1"]);
    for base in [&bases[0], &bases[1], &bases[1], &bases[0]] {
        let own = repo.run(&["--base", base], None);
        assert_eq!(ask(repo.path(), base, "HEAD", &server.socket()), own);
    }
    let kept = index(&server);
    assert_eq!([&kept["misses"], &kept["hits"]], [3, 1]);
    assert_eq!([&kept["evictions"], &kept["bases"]], [2, 1]);
    assert_eq!(kept["capBytes"], 1024 * 1024);
    let peak = kept["peakBytes"].as_u64().unwrap();
    assert!((600 * 1024..=1024 * 1024).contains(&peak));

    // A base over the limit still gets its answer and is forgotten.
    let base = repo.commit(&[("src/more.ts", &filler)]);
    repo.commit(&[("src/a.ts", CLEAN)]);
    for _ in 0..2 {
        assert_eq!(ask(repo.path(), &base, "HEAD", &server.socket()).0, 0);
    }
    let kept = index(&server);
    assert_eq!([&kept["unkept"], &kept["bases"]], [2, 1]);
    assert_eq!(kept["peakBytes"], peak);
}

/// Answer one request with these bytes, after the client sent all of its own.
fn stand_in(socket: &Path, reply: impl FnOnce(&mut UnixStream) + Send + 'static) {
    let listener = UnixListener::bind(socket).unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.read_to_end(&mut Vec::new()).unwrap();
        reply(&mut stream);
    });
}

#[test]
fn without_a_usable_server_the_run_decides_itself() {
    let (repo, base) = change();
    let own = repo.run(&["--base", &base], None);
    let folder = tempfile::tempdir().unwrap();
    fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
    // The decision comes first and the reason for the detour after it.
    let detour = |socket: &Path, reason: &str| {
        let (code, out, err) = ask(repo.path(), &base, "HEAD", socket);
        assert_eq!((code, &out), (own.0, &own.1), "{reason}");
        assert!(err.contains("did not use the server"), "{reason}: {err}");
        assert!(err.contains(reason), "{reason}: {err}");
    };
    detour(&folder.path().join("nothing"), "no server listens");
    detour(&folder.path().join("gone/s"), "cannot open the folder");

    let mut dead = Server::start(&[]);
    dead.kill();
    assert!(dead.socket().exists());
    detour(&dead.socket(), "no server listens");

    let place = |name: &str| folder.path().join(name);
    let reply = |name: &str, bytes: &'static [u8]| {
        stand_in(&place(name), move |s| s.write_all(bytes).unwrap());
        place(name)
    };
    detour(&reply("other", b"\"other_build\""), "another build");
    detour(&reply("failed", b"  \"failed\""), "could not decide");
    detour(&reply("ended", b"   "), "did not reply");
    detour(
        &reply("half", b" {\"decided\":{\"code\":0"),
        "did not reply",
    );
    detour(
        &reply("odd", b"{\"code\":0,\"out\":\"fine\"}"),
        "did not reply",
    );

    // Only its owner may answer, and never from inside the project.
    fs::set_permissions(folder.path(), Permissions::from_mode(0o750)).unwrap();
    detour(&reply("open", b"\"failed\""), "open to other users");
    let inside = repo.path().join("own");
    fs::create_dir(&inside).unwrap();
    fs::set_permissions(&inside, Permissions::from_mode(0o700)).unwrap();
    detour(&inside.join("s"), "inside the project");
}

/// Hand one question to a real server and keep what it sent back.
fn relay(
    place: &Path,
    server: PathBuf,
    change: impl FnOnce(String) -> String + Send + 'static,
) -> JoinHandle<Vec<u8>> {
    let listener = UnixListener::bind(place).unwrap();
    thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        let mut question = String::new();
        client.read_to_string(&mut question).unwrap();
        let mut stream = UnixStream::connect(server).unwrap();
        stream.write_all(change(question).as_bytes()).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        let (mut sent, mut byte) = (Vec::new(), [0]);
        while stream.read(&mut byte).unwrap() == 1 {
            client.write_all(&byte).unwrap();
            sent.push(byte[0]);
        }
        sent
    })
}

#[test]
fn a_server_never_decides_for_another_build() {
    let (repo, base) = change();
    let own = repo.run(&["--base", &base], None);
    let folder = tempfile::tempdir().unwrap();
    fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
    let server = Server::start(&[]);
    let build = server.status()["scanner"].as_str().unwrap().to_owned();
    let between = folder.path().join("s");
    let sent = relay(&between, server.socket(), move |question| {
        assert_eq!(question.matches(&build).count(), 1);
        question.replace(&build, &"0".repeat(64))
    });
    let (code, out, err) = ask(repo.path(), &base, "HEAD", &between);
    assert_eq!((code, &out), (own.0, &own.1));
    assert!(err.contains("another build"), "{err}");
    assert!(sent.join().unwrap().ends_with(b"\"other_build\""));
    // It refuses before it reads anything.
    assert_eq!(server.status()["requests"], 1);
    assert_eq!(index(&server)["misses"], 0);
}

#[test]
fn a_silent_server_is_given_up_but_a_busy_one_is_not() {
    let (repo, base) = change();
    let own = repo.run(&["--base", &base], None);
    let folder = tempfile::tempdir().unwrap();
    fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            let socket = folder.path().join("silent");
            stand_in(&socket, |_| thread::sleep(Duration::from_secs(30)));
            let (code, out, err) = ask(repo.path(), &base, "HEAD", &socket);
            assert_eq!((code, &out), (own.0, &own.1));
            assert!(err.contains("did not reply"), "{err}");
        });
        scope.spawn(|| {
            let socket = folder.path().join("busy");
            stand_in(&socket, |stream| {
                for _ in 0..7 {
                    thread::sleep(Duration::from_secs(1));
                    stream.write_all(b" ").unwrap();
                }
                let reply = json!({"decided": {"code": 1, "out": "busy\n"}});
                stream.write_all(reply.to_string().as_bytes()).unwrap();
            });
            let busy = ask(repo.path(), &base, "HEAD", &socket);
            assert_eq!(busy, (1, "busy\n".into(), String::new()));
        });
    });
    assert!(start.elapsed() < Duration::from_secs(25));
}

#[test]
fn a_server_shows_that_it_works_while_git_is_slow() {
    let (repo, base) = change();
    let folder = tempfile::tempdir().unwrap();
    fs::set_permissions(folder.path(), Permissions::from_mode(0o700)).unwrap();
    // Files of the base take longer to read than the time between two signs.
    let path = std::env::var("PATH").unwrap();
    let slow = "#!/bin/sh\ncase \"$*\" in *cat-file*) sleep 2;; esac\nPATH=$REAL exec git \"$@\"\n";
    fs::write(folder.path().join("git"), slow).unwrap();
    fs::set_permissions(folder.path().join("git"), Permissions::from_mode(0o700)).unwrap();
    let server = Server::with(|command| {
        let first = format!("{}:{path}", folder.path().display());
        command.env("PATH", first).env("REAL", &path)
    });
    let between = folder.path().join("s");
    let sent = relay(&between, server.socket(), |question| question);
    let own = repo.run(&["--base", &base], None);
    assert_eq!(ask(repo.path(), &base, "HEAD", &between), own);
    let sent = sent.join().unwrap();
    assert!(sent.starts_with(b"  "), "{:?}", sent.first());
}

#[test]
fn a_connection_without_a_question_holds_nobody_up_and_ends() {
    let (repo, base) = change();
    let server = Server::start(&[]);
    let connect = |_| {
        let stream = UnixStream::connect(server.socket()).unwrap();
        let limit = Some(Duration::from_secs(20));
        stream.set_read_timeout(limit).unwrap();
        stream
    };
    let mut idle: Vec<_> = (0..40).map(connect).collect();
    let own = repo.run(&["--base", &base], None);
    assert_eq!(ask(repo.path(), &base, "HEAD", &server.socket()), own);
    for stream in &mut idle {
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
    }
}

#[test]
fn git_settings_of_one_process_never_reach_the_server() {
    let (repo, base) = change();
    let server = Server::start(&[]);
    let run = |name: &str, value: &Path| {
        let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["gate", ".", "--base", &base, "--server"]);
        command.arg(server.socket()).env(name, value);
        finish(command, None)
    };
    let own = repo.run(&["--base", &base], None);
    assert_eq!(run("GIT_EDITOR", Path::new("true")), own);
    assert_eq!(run("GIT_CONFIG_GLOBAL", Path::new("/dev/null")), own);
    assert_eq!(server.status()["requests"], 2);
    let git = repo.path().join(".git");
    for (name, value) in [
        ("GIT_DIR", git.as_path()),
        ("GIT_ALTERNATE_OBJECT_DIRECTORIES", git.as_path()),
        ("GIT_CONFIG_COUNT", Path::new("0")),
    ] {
        let (code, out, err) = run(name, value);
        assert_eq!((code, &out), (own.0, &own.1), "{name}");
        assert!(err.contains(&format!("{name} is set")), "{err}");
    }
    assert_eq!(server.status()["requests"], 2);
}

#[test]
fn a_wrong_question_gets_the_same_message_as_without_a_server() {
    let (repo, base) = change();
    let server = Server::start(&[]);
    for (base, head) in [("missing", "HEAD"), ("HEAD", &base), (&base, "missing")] {
        let own = repo.run(&["--base", base, "--head", head], None);
        assert_eq!((own.0, own.1.as_str()), (2, ""));
        assert_eq!(ask(repo.path(), base, head, &server.socket()), own);
    }
    assert_eq!(index(&server)["bases"], 0);
}

#[test]
fn a_server_starts_only_where_nobody_else_can_answer() {
    let folder = tempfile::tempdir().unwrap();
    let refused = |socket: &str, git: Option<&str>, reason: &str| {
        let mut command = command(folder.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["serve", "--socket", socket]);
        command.envs(git.map(|name| (name, "x")));
        let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut said = String::new();
        let mut log = BufReader::new(child.stderr.take().unwrap());
        log.read_line(&mut said).unwrap();
        if said.contains("listening") {
            // It started after all and would never end.
            child.kill().unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(said.contains(reason), "{reason}: {said}");
        assert_eq!(out.status.code(), Some(2), "{reason}");
        assert!(out.stdout.is_empty(), "{reason}");
    };
    let open = folder.path().join("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, Permissions::from_mode(0o755)).unwrap();
    refused("open/s", None, "open to other users");
    assert_eq!(fs::read_dir(&open).unwrap().count(), 0);
    refused("new/s", Some("GIT_OBJECT_DIRECTORY"), "is set");
    refused("missing/new/s", None, "cannot create the folder");
    // A name alone is in the current folder.
    fs::set_permissions(folder.path(), Permissions::from_mode(0o755)).unwrap();
    refused("s", None, "open to other users");

    let mut server = Server::start(&[]);
    let socket = server.socket();
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);
    refused(socket.to_str().unwrap(), None, "another server listens");
    // Nothing but the socket and an empty lock file is ever written.
    let mut names: Vec<_> = fs::read_dir(socket.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["s", "s.lock"]);
    assert_eq!(socket.with_extension("lock").metadata().unwrap().len(), 0);

    // A socket that a dead server left is replaced, any other file is not.
    server.kill();
    server.restart();
    assert_eq!(server.status()["requests"], 0);
    server.kill();
    fs::remove_file(&socket).unwrap();
    fs::write(&socket, "keep").unwrap();
    refused(socket.to_str().unwrap(), None, "another file");
    assert_eq!(fs::read_to_string(&socket).unwrap(), "keep");
}
