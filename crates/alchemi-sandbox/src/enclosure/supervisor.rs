//! One process for each stage. It outlives neither the stage nor whoever asked
//! for it, and it takes everything along that the stage has started.
use super::{
    checks,
    folder::{self, Folder},
    landlock, processes,
    room::{self, Room},
    statement::Statement,
};
use crate::guest;
use anyhow::{Context, Result, anyhow, ensure};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    process::{
        Pid, PidfdFlags, Resource, Rlimit, getpid, pidfd_open, set_child_subreaper, setrlimit,
    },
    thread::{CpuSet, sched_getaffinity, sched_getcpu, sched_setaffinity, set_no_new_privs},
};
use std::{
    ffi::OsString,
    fs::File,
    io::{Read, Seek},
    os::{fd::AsFd, unix::process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// The most that the processes of a stage may hold together, as in Docker.
const MEMORY: u64 = 512 << 20;
/// How often to look at the processes of a stage.
const LOOK: Duration = Duration::from_millis(100);
/// How long the processes of a stage may take to end. A thousand that fight for
/// each processor have taken three seconds in a machine with little time.
const END: Duration = Duration::from_secs(10);
/// More than any snapshot.
const INPUT: u64 = 64 << 20;

/// The exit code that Docker gives to a stage without memory.
const TOO_MUCH: u8 = 137;
/// Nobody reads this one.
const ABANDONED: u8 = 125;

pub(super) fn run(stage: &str, image: &str, file: &Path) -> Result<u8> {
    checks::unreadable()?;
    let statement = checks::current(image, file)?;
    // From here on every process of the stage stays below this one.
    set_child_subreaper(Some(getpid()))?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    folder::sweep(&statement.scratch);
    let folder = Folder::create(&statement.scratch).context("cannot make a folder")?;
    let outcome = attempt(&statement, file, stage, &folder);
    // A result only counts if nothing of its stage is left.
    let removed = folder.remove();
    let code = outcome?;
    removed?;
    Ok(code)
}

fn attempt(statement: &Statement, file: &Path, stage: &str, folder: &Folder) -> Result<u8> {
    let lifeline = File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let room = Room::find(&statement.scratch, folder)?;
    let data = receive(&lifeline, &statement.scratch).context("cannot read the input")?;
    let rest = keep_a_processor();
    let guest = start(statement, file, stage, folder, data, rest)?;
    watch(guest, &lifeline, &room)
}

/// Keep the processor that this runs on right now, and give back the others for
/// the stage. A crowd shares those among itself, and this process still gets
/// its time. A machine with a single processor has nothing to keep.
fn keep_a_processor() -> Option<CpuSet> {
    let mut rest = sched_getaffinity(None).ok()?;
    let mut own = CpuSet::new();
    let here = sched_getcpu();
    own.set(here);
    rest.unset(here);
    if rest.count() == 0 {
        return None;
    }
    sched_setaffinity(None, &own).ok()?;
    Some(rest)
}

/// The length, then the data. The pipe stays open after that. When it closes,
/// nobody waits for the result any more.
fn receive(mut lifeline: &File, scratch: &Path) -> Result<File> {
    let mut length = [0; 8];
    lifeline.read_exact(&mut length)?;
    let length = u64::from_le_bytes(length);
    ensure!(length <= INPUT, "too much input for a stage");
    let mut data = tempfile::tempfile_in(scratch)?;
    let received = std::io::copy(&mut lifeline.take(length), &mut data)?;
    ensure!(received == length, "the input of a stage ended too early");
    data.rewind()?;
    Ok(data)
}

fn watch(guest: Pid, lifeline: &File, room: &Room) -> Result<u8> {
    let outcome = wait(guest, lifeline, room);
    let until = Instant::now() + END;
    let ended = processes::stop(until).and_then(|threads| {
        // Others may have missed what a crowd took. It still has that, and they
        // have to know before it goes.
        if threads > room::PLACES {
            room.tell_others();
        }
        processes::end(until)
    });
    let code = outcome?;
    ended?;
    Ok(code)
}

/// The fixed programs name the folders of a container. Give them this one's.
fn relocate(text: &str, folder: &Folder) -> Result<String> {
    let path = |path: std::path::PathBuf| {
        let text = path.into_os_string().into_string();
        text.map_err(|_| anyhow!("expected a plain path"))
    };
    // The scratch folder may have one of these names in its own path.
    let marked = text.replace("/tmp", "\0");
    let marked = marked.replace("/work", &path(folder.work())?);
    Ok(marked.replace('\0', &path(folder.temporary())?))
}

fn start(
    statement: &Statement,
    file: &Path,
    stage: &str,
    folder: &Folder,
    data: File,
    processors: Option<CpuSet>,
) -> Result<Pid> {
    let program = guest::program(stage);
    let interpreter = if program.python {
        statement
            .python
            .as_ref()
            .context("the statement names no python")?
    } else {
        statement
            .node
            .as_ref()
            .context("the statement names no node")?
    };
    let mut command = Command::new(interpreter);
    for argument in &program.args {
        command.arg(relocate(argument, folder)?);
    }
    let mut path = OsString::new();
    if let Some(own) = interpreter.parent() {
        path.push(own);
        path.push(":");
    }
    path.push("/usr/local/bin:/usr/bin:/bin");
    command
        // This process has started without any variables.
        .env("PATH", path)
        .env("HOME", folder.temporary())
        .env("TMPDIR", folder.temporary())
        .env("LANG", "C.UTF-8")
        .env("npm_config_update_notifier", "false")
        .current_dir(folder.work())
        .stdin(data)
        // Standard output leads straight to whoever waits.
        .stderr(Stdio::null())
        // A program may send a signal to its whole group.
        .process_group(0);
    // What this thread gives up, its processes never had. The others keep it.
    thread::scope(|scope| {
        let prepare = || {
            set_no_new_privs(true)?;
            if let Some(processors) = processors {
                sched_setaffinity(None, &processors)?;
            }
            if statement.landlock {
                landlock::restrict(file, &folder.work(), &folder.temporary())
                    .context("cannot restrict a stage")?;
            }
            let child = command.spawn().context("cannot start a stage")?;
            Ok(Pid::from_child(&child))
        };
        let thread = thread::Builder::new().spawn_scoped(scope, prepare)?;
        thread
            .join()
            .map_err(|_| anyhow!("cannot prepare a stage"))?
    })
}

/// Wait for the program of the stage, for as long as somebody wants its result.
fn wait(guest: Pid, lifeline: &File, room: &Room) -> Result<u8> {
    let handle = pidfd_open(guest, PidfdFlags::empty())?;
    let look = Timespec::try_from(LOOK)?;
    let mut weighed = None;
    loop {
        let mut events = [
            PollFd::new(&handle, PollFlags::IN),
            PollFd::new(lifeline, PollFlags::IN),
        ];
        match poll(&mut events, Some(&look)) {
            Ok(_) | Err(Errno::INTR) => (),
            Err(error) => return Err(error.into()),
        }
        if !events[1].revents().is_empty() {
            return Ok(ABANDONED);
        }
        let outcome = processes::outcome(handle.as_fd())?;
        // This comes first, since it is short and a crowd leaves little time.
        if room.is_gone() {
            return Ok(TOO_MUCH);
        }
        // All of this also counts for a stage that has just ended.
        let running = processes::running(guest)?;
        let threads = running.iter().map(|entry| entry.threads).sum();
        if running.len() as u64 > room::PLACES || !room.is_kept(threads)? {
            return Ok(TOO_MUCH);
        }
        if let Some(status) = outcome {
            let signal = || 128 + status.terminating_signal().unwrap_or(127);
            let code = status.exit_status().unwrap_or_else(signal);
            return Ok(u8::try_from(code).unwrap_or(u8::MAX));
        }
        if is_yes(&mut weighed, || processes::weigh(MEMORY, running)) {
            return Ok(TOO_MUCH);
        }
    }
}

/// Ask something and wait for the answer, but not for long. An answer that is
/// late counts at the next look. It still tells what this stage has held.
fn is_yes(asked: &mut Option<Receiver<bool>>, ask: impl FnOnce() -> Receiver<bool>) -> bool {
    let answer = asked.take().unwrap_or_else(ask);
    let found = answer.recv_timeout(LOOK);
    if found == Err(RecvTimeoutError::Timeout) {
        *asked = Some(answer);
    }
    found == Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn nobody_waits_long_for_a_late_answer_and_nobody_loses_it() {
        let (answer, found) = channel();
        let (went_on, waited) = channel();
        let late = thread::spawn(move || {
            // Whoever keeps waiting gets this answer at some point.
            let _ = waited.recv_timeout(Duration::from_secs(10));
            answer.send(true)
        });
        let mut asked = None;
        assert!(!is_yes(&mut asked, || found));
        went_on.send(()).unwrap();
        late.join().unwrap().unwrap();
        assert!(is_yes(&mut asked, || unreachable!()));
        // Nobody answers this one. The next look asks again.
        assert!(!is_yes(&mut asked, || channel().1));
        assert!(asked.is_none());
    }

    /// A container's folders appear in many programs. One that stays would
    /// make a stage read or write somewhere else.
    #[test]
    fn a_program_only_knows_the_folders_of_its_stage() {
        let scratch = tempfile::Builder::new()
            .prefix("tmp-work")
            .tempdir()
            .unwrap();
        let folder = Folder::create(scratch.path()).unwrap();
        let (work, temporary) = (folder.work(), folder.temporary());
        let own = [work.to_str().unwrap(), temporary.to_str().unwrap()];
        let mut seen = 0;
        for stage in [
            "build",
            "typecheck",
            "test",
            "node",
            "node-tests",
            "node-api",
            "python",
            "python-tests",
            "python-api",
            "browser",
        ] {
            assert!(super::super::supported(stage));
            let before = guest::program(stage).args.join("\n");
            let after = relocate(&before, &folder).unwrap();
            let expected = before.matches("/work").count() + before.matches("/tmp").count();
            let found: usize = own.iter().map(|path| after.matches(path).count()).sum();
            assert_eq!(found, expected, "{stage}");
            let rest = own.iter().fold(after, |text, path| text.replace(path, ""));
            assert!(!rest.contains("/work") && !rest.contains("/tmp"), "{stage}");
            seen += expected;
        }
        assert!(seen > 10);
        folder.remove().unwrap();
    }
}
