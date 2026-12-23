//! Keep the bases of many gate runs in one process. Only a base is shared.
//! Everything else is read from Git for each request, and nothing is stored.
mod cache;

use super::{Answer, trail::Base};
use crate::sources;
use anyhow::{Context, Result, bail, ensure};
use cache::{Cache, Stats, lock};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{BufReader, BufWriter, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Condvar, Mutex, PoisonError, mpsc},
    thread,
    time::Duration,
};

/// Either side gives up after this long without a byte from the other one.
const SILENCE: Duration = Duration::from_secs(5);
/// The server sends a space this often while it works.
const BEAT: Duration = Duration::from_secs(1);
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 256;

#[derive(clap::Args)]
pub struct Args {
    /// Listen on this Unix socket. Its folder has to belong to you alone.
    #[arg(long, value_name = "PATH")]
    socket: PathBuf,
    /// Most memory for the bases that are kept.
    #[arg(long, value_name = "MIB", default_value_t = 1024,
        value_parser = clap::value_parser!(u32).range(1..=65536))]
    memory_mib: u32,
    /// Print what the server on this socket keeps, as JSON.
    #[arg(long, conflicts_with = "memory_mib")]
    status: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Request<'a> {
    Gate {
        /// Another build can have other rules and other arguments.
        scanner: String,
        root: PathBuf,
        /// The arguments as JSON, read only after the build was compared.
        args: String,
        prior: Option<Cow<'a, str>>,
    },
    Status,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Decided(Answer),
    /// The client has to do the work and finds the reason itself.
    Failed,
    OtherBuild,
}

/// The repository, the base and the files left out of it.
type Key = (PathBuf, String, Vec<String>);

/// What all requests share.
pub(super) struct Shared {
    bases: Cache<Key, Base>,
    /// How many more requests can compare commits at the same time.
    free: Mutex<usize>,
    freed: Condvar,
    connections: Mutex<Connections>,
}

#[derive(Default)]
struct Connections {
    open: usize,
    requests: usize,
}

pub(super) struct Turn<'a>(&'a Shared);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *lock(&self.0.free) += 1;
        self.0.freed.notify_one();
    }
}

impl Shared {
    fn new(memory_mib: u32) -> Self {
        let threads = thread::available_parallelism().map_or(1, usize::from);
        Self {
            bases: Cache::new(memory_mib as usize * 1024 * 1024),
            free: Mutex::new((threads / 2).clamp(1, 8)),
            freed: Condvar::new(),
            connections: Mutex::default(),
        }
    }

    /// A worktree shares the bases of its repository.
    pub fn base(
        &self,
        root: &Path,
        id: &str,
        scope: Vec<String>,
        read: impl FnOnce() -> Result<Base>,
    ) -> Result<Arc<Base>> {
        let output = sources::git(root, &["rev-parse", "--git-common-dir"])?;
        let folder = root.join(std::str::from_utf8(&output)?.trim_end_matches('\n'));
        self.bases
            .get(&(folder.canonicalize()?, id.to_owned(), scope), read)
    }

    /// Wait until few enough other requests compare commits.
    pub fn turn(&self) -> Turn<'_> {
        let free = lock(&self.free);
        let mut free = self
            .freed
            .wait_while(free, |free| *free == 0)
            .unwrap_or_else(PoisonError::into_inner);
        *free -= 1;
        Turn(self)
    }

    fn reply(&self, request: &Request) -> Reply {
        let Request::Gate {
            scanner,
            root,
            args,
            prior,
        } = request
        else {
            return Reply::Failed;
        };
        if scanner != super::SCANNER {
            return Reply::OtherBuild;
        }
        let decided = serde_json::from_str(args)
            .map_err(anyhow::Error::from)
            .and_then(|args| super::answer(root, &args, prior.as_deref(), Some(self)));
        decided.map_or(Reply::Failed, Reply::Decided)
    }

    fn connection(&self, mut stream: &UnixStream) -> Result<()> {
        stream.set_read_timeout(Some(SILENCE))?;
        stream.set_write_timeout(Some(SILENCE))?;
        let request = serde_json::from_reader(BufReader::new(stream.take(MAX_BYTES)))?;
        if matches!(request, Request::Status) {
            serde_json::to_writer(stream, &self.status())?;
            return Ok(());
        }
        lock(&self.connections).requests += 1;
        let (done, waiting) = mpsc::channel::<()>();
        let reply = thread::scope(|scope| {
            let work = thread::Builder::new()
                // As much as the main thread of a run without a server has.
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    let _done = done;
                    self.reply(&request)
                })?;
            while waiting.recv_timeout(BEAT) == Err(mpsc::RecvTimeoutError::Timeout) {
                // A client that is gone does not end work that others wait for.
                let _ = stream.write_all(b" ");
            }
            anyhow::Ok(work.join().unwrap_or(Reply::Failed))
        })?;
        let mut out = BufWriter::new(stream);
        serde_json::to_writer(&mut out, &reply)?;
        Ok(out.flush()?)
    }

    fn status(&self) -> Status {
        let connections = lock(&self.connections);
        Status {
            scanner: super::SCANNER.into(),
            process: std::process::id(),
            requests: connections.requests,
            index: self.bases.stats(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    scanner: String,
    process: u32,
    requests: usize,
    index: Stats,
}

fn folder(socket: &Path) -> &Path {
    match socket.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    }
}

/// Whoever can write to this folder can answer in the name of the server.
fn private(folder: &Path) -> Result<PathBuf> {
    let folder = folder
        .canonicalize()
        .context("cannot open the folder of the socket")?;
    let found = fs::metadata(&folder)?;
    let own = tempfile::tempfile()?.metadata()?;
    ensure!(
        found.is_dir() && found.uid() == own.uid() && found.mode() & 0o077 == 0,
        "the folder of the socket is open to other users"
    );
    Ok(folder)
}

/// Git reads these variables, but what it says about a commit does not depend on
/// them. Settings of a user or a machine can only make it refuse a repository.
fn harmless(name: &str) -> bool {
    let people = ["GIT_AUTHOR_", "GIT_COMMITTER_", "GIT_SSH"];
    let tools = [
        "GIT_ASKPASS",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_SYSTEM",
        "GIT_EDITOR",
        "GIT_MERGE_AUTOEDIT",
        "GIT_NO_LAZY_FETCH",
        "GIT_OPTIONAL_LOCKS",
        "GIT_PAGER",
        "GIT_SEQUENCE_EDITOR",
        "GIT_TERMINAL_PROMPT",
    ];
    tools.contains(&name) || people.iter().any(|start| name.starts_with(start))
}

/// The server and its clients have to see the same repository.
fn plain_git() -> Result<()> {
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("GIT_") && !harmless(&name) {
            bail!("{name} is set");
        }
    }
    Ok(())
}

pub fn run(args: Args) -> Result<ExitCode> {
    if args.status {
        let status: serde_json::Value = exchange(&args.socket, &Request::Status)?;
        println!("{status:#}");
        return Ok(ExitCode::SUCCESS);
    }
    plain_git().context("a server reads repositories by their path")?;
    let place = folder(&args.socket);
    if !place.try_exists()? {
        DirBuilder::new()
            .mode(0o700)
            .create(place)
            .context("cannot create the folder of the socket")?;
    }
    private(place)?;
    // Held as long as the process lives. The empty file stays behind.
    let mut name = args.socket.clone().into_os_string();
    name.push(".lock");
    let mut options = OpenOptions::new();
    let options = options.create(true).truncate(false).write(true).mode(0o600);
    let held = options.open(name).context("cannot create the lock file")?;
    ensure!(
        held.try_lock().is_ok(),
        "another server listens on this socket"
    );
    if let Ok(left) = fs::symlink_metadata(&args.socket) {
        ensure!(
            left.file_type().is_socket(),
            "there is another file at the path of the socket"
        );
        fs::remove_file(&args.socket)?;
    }
    let listener = UnixListener::bind(&args.socket).context("cannot listen on the socket")?;
    fs::set_permissions(&args.socket, Permissions::from_mode(0o600))?;
    // A message can quote source text, so name only the place of a failure.
    std::panic::set_hook(Box::new(|failure| {
        let place = failure.location().map(ToString::to_string);
        eprintln!("alchemi: a request failed at {}", place.unwrap_or_default());
    }));
    eprintln!("alchemi: listening on {}", args.socket.display());
    listen(&listener, &Arc::new(Shared::new(args.memory_mib)))
}

fn listen(listener: &UnixListener, shared: &Arc<Shared>) -> ! {
    loop {
        let Ok((stream, _)) = listener.accept() else {
            // Out of file handles, most likely. Requests that end free some.
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let mut connections = lock(&shared.connections);
        if connections.open == MAX_CONNECTIONS {
            continue;
        }
        connections.open += 1;
        drop(connections);
        let own = shared.clone();
        let started = thread::Builder::new().spawn(move || {
            // Without a reply the client does the work itself.
            let _ = own.connection(&stream);
            lock(&own.connections).open -= 1;
        });
        if started.is_err() {
            lock(&shared.connections).open -= 1;
        }
    }
}

/// Send one request and read the reply behind the spaces.
fn exchange<R: serde::de::DeserializeOwned>(socket: &Path, request: &Request) -> Result<R> {
    private(folder(socket))?;
    let stream = UnixStream::connect(socket).context("no server listens on this socket")?;
    stream.set_read_timeout(Some(SILENCE))?;
    stream.set_write_timeout(Some(SILENCE))?;
    let mut out = BufWriter::new(&stream);
    serde_json::to_writer(&mut out, request)?;
    out.flush()?;
    stream.shutdown(Shutdown::Write)?;
    serde_json::from_reader(BufReader::new((&stream).take(MAX_BYTES)))
        .context("the server did not reply")
}

/// Let the server on this socket decide.
pub(super) fn ask(
    socket: &Path,
    root: &Path,
    args: &super::Args,
    prior: Option<&str>,
) -> Result<Answer> {
    plain_git()?;
    // The author of the change can write to the project.
    ensure!(
        !private(folder(socket))?.starts_with(root),
        "its socket is inside the project"
    );
    let request = Request::Gate {
        scanner: super::SCANNER.into(),
        root: root.into(),
        args: serde_json::to_string(args)?,
        prior: prior.map(Into::into),
    };
    match exchange(socket, &request)? {
        Reply::Decided(answer) => Ok(answer),
        Reply::Failed => bail!("the server could not decide"),
        Reply::OtherBuild => bail!("the server is another build of Alchemi"),
    }
}
