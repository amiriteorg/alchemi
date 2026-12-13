//! The operator maps a pass to an existing local llama-server socket.
//! No DNS, TCP, proxy variables, redirects, process launch or repository settings.
use super::{Pass, Review};
use alchemi_router::{Session, Slice, Task};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(clap::Args)]
pub struct Options {
    /// Optional per-pass local llama.cpp Unix socket, e.g. efficiency=/private/models/fast.sock.
    #[arg(long = "model", value_name = "PASS=SOCKET")]
    models: Vec<String>,
    /// Per-run cap on local completions. Zero disables calls.
    #[arg(long,default_value_t=4,value_parser=clap::value_parser!(u8).range(0..=8))]
    max_model_calls: u8,
}

#[cfg(unix)]
fn local_path(root: &Path, path: &Path) -> Result<PathBuf> {
    use std::{fs, os::unix::fs::FileTypeExt};
    ensure!(
        path.is_absolute() && fs::symlink_metadata(path)?.file_type().is_socket(),
        "expected absolute model socket"
    );
    let path = path.canonicalize()?;
    ensure!(
        !path.starts_with(root),
        "model socket must be outside the project"
    );
    Ok(path)
}

#[cfg(not(unix))]
fn local_path(_: &Path, _: &Path) -> Result<PathBuf> {
    anyhow::bail!("local model sockets require Unix")
}

#[cfg(unix)]
fn response(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > 32768 {
        return None;
    }
    let split = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let mut headers = std::str::from_utf8(&data[..split]).ok()?.split("\r\n");
    if headers
        .next()?
        .split_ascii_whitespace()
        .take(2)
        .ne(["HTTP/1.1", "200"])
    {
        return None;
    }
    let mut length = None;
    for header in headers {
        let (name, value) = header.split_once(':')?;
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return None;
            }
            length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    let bytes = &data[split + 4..];
    (length? == bytes.len()).then(|| bytes.to_vec())
}

#[cfg(unix)]
fn complete(socket: PathBuf, body: Vec<u8>, timeout: Duration) -> Option<Vec<u8>> {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
        sync::mpsc,
    };
    // Bound the caller's wall time even if a local listener never accepts.
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            let mut stream = UnixStream::connect(socket).ok()?;
            stream.set_read_timeout(Some(timeout)).ok()?;
            stream.set_write_timeout(Some(timeout)).ok()?;
            write!(
                stream,
                concat!(
                    "POST /completion HTTP/1.1\r\nHost: localhost\r\n",
                    "Content-Type: application/json\r\nContent-Length: {}\r\n",
                    "Connection: close\r\n\r\n"
                ),
                body.len()
            )
            .ok()?;
            stream.write_all(&body).ok()?;
            let mut data = Vec::new();
            stream.take(32769).read_to_end(&mut data).ok()?;
            sender.send(response(&data)?).ok()
        })
        .ok()?;
    receiver.recv_timeout(timeout).ok()
}

#[cfg(not(unix))]
fn complete(_: PathBuf, _: Vec<u8>, _: Duration) -> Option<Vec<u8>> {
    None
}

pub fn apply(
    options: Options,
    root: &Path,
    passes: &BTreeSet<Pass>,
    rows: &mut [Review],
) -> Result<(u8, bool)> {
    let mut routes = BTreeMap::new();
    for spec in options.models {
        let (pass, path) = spec.split_once('=').context("expected PASS=SOCKET")?;
        let pass =
            Pass::from_str(pass, false).map_err(|_| anyhow::anyhow!("unknown model pass"))?;
        ensure!(
            passes.contains(&pass),
            "model route must select an active pass"
        );
        let socket = local_path(root, Path::new(path))?;
        ensure!(
            routes.insert(pass, socket).is_none(),
            "duplicate model route"
        );
    }
    let mut session = Session::new(options.max_model_calls);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut incomplete = false;
    for row in rows {
        let Some(socket) = routes.get(&row.pass) else {
            continue;
        };
        let task = match row.pass {
            Pass::Security => Task::Security,
            Pass::Efficiency => Task::Efficiency,
            Pass::Simplification => Task::Simplification,
            Pass::Apple => Task::Apple,
        };
        let [a, b] = &row.citations;
        let slice = Slice {
            task,
            cross_file: a.file != b.file,
            multiple_callers: row.multiple_callers,
        };
        let decision = session.route(slice, |body| {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            complete(socket.clone(), body, remaining.min(Duration::from_secs(8)))
        });
        incomplete |= decision.incomplete();
        row.triage = Some(decision);
    }
    Ok((session.calls(), incomplete))
}

#[cfg(all(test, unix))]
#[test]
fn refuse_redirects_and_ambiguous_or_incomplete_responses() {
    for headers in [
        "302 Found\r\nContent-Length: 2",
        "200 OK\r\nContent-Length: 3",
        "200 OK\r\nContent-Length: 2\r\nContent-Length: 2",
        "200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2",
    ] {
        assert!(response(format!("HTTP/1.1 {headers}\r\n\r\n{{}}").as_bytes()).is_none());
    }
    let large = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: 32768\r\n\r\n{}",
        "a".repeat(32768)
    );
    assert!(response(large.as_bytes()).is_none());
}
