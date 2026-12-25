//! Every process below the supervisor, whatever it calls itself and whoever
//! started it. Processes that lose their parent come back to the supervisor,
//! so nothing gets out of this tree.
use anyhow::{Result, ensure};
use rustix::{
    io::Errno,
    process::{
        Pid, PidfdFlags, Signal, WaitId, WaitIdOptions, WaitIdStatus, WaitOptions, getpid,
        pidfd_open, pidfd_send_signal, wait, waitid, waitpid,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::fd::BorrowedFd,
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

/// The number alone may belong to another process a moment later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Process {
    number: i32,
    start: u64,
}

pub(super) struct Entry {
    process: Process,
    parent: i32,
    pub(super) threads: u64,
    /// Only its outcome is left, for its parent.
    ended: bool,
}

/// A program can put spaces and parentheses into its name, which stands
/// between the first and the last one.
fn entry(number: i32, stat: &str) -> Option<Entry> {
    let mut fields = stat[stat.rfind(')')? + 1..].split_whitespace();
    let ended = matches!(fields.next()?, "Z" | "X");
    let parent = fields.next()?.parse().ok()?;
    let threads = fields.nth(15)?.parse().ok()?;
    let start = fields.nth(1)?.parse().ok()?;
    Some(Entry {
        process: Process { number, start },
        parent,
        threads,
        ended,
    })
}

/// None for a process that is gone.
fn look(number: i32) -> Option<Entry> {
    let stat = fs::read(format!("/proc/{number}/stat")).ok()?;
    entry(number, &String::from_utf8_lossy(&stat))
}

fn numbers() -> Result<impl Iterator<Item = i32>> {
    let entries = fs::read_dir("/proc")?;
    Ok(entries.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok()))
}

/// Everything below this process, as far as one look can tell.
fn below() -> Result<Vec<Entry>> {
    let mut children: BTreeMap<i32, Vec<Entry>> = BTreeMap::new();
    for entry in numbers()?.filter_map(look) {
        children.entry(entry.parent).or_default().push(entry);
    }
    let mut found = Vec::new();
    let mut parents = vec![getpid().as_raw_pid()];
    while let Some(parent) = parents.pop() {
        for entry in children.remove(&parent).unwrap_or_default() {
            parents.push(entry.process.number);
            found.push(entry);
        }
    }
    Ok(found)
}

/// The value of a line such as `RssAnon:     1024 kB`.
fn status(text: &str, name: &str) -> Option<u64> {
    let mut lines = text.lines();
    let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
    value.split_whitespace().next()?.parse().ok()
}

/// The sum of some lines in a file about each process, in bytes. None stands
/// for a file that this user can't read.
fn bytes(entry: &Entry, file: &str, names: [&str; 2]) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{}/{file}", entry.process.number)).ok()?;
    let kilobytes = names.map(|name| status(&text, name));
    Some(kilobytes.into_iter().flatten().sum::<u64>() * 1024)
}

/// Find out whether these processes hold more memory together, without files
/// that they only map. Memory that several of them share counts once.
///
/// Nobody waits in here. The kernel needs a lock in each process for a part of
/// this, and a crowd may leave the one that holds it no time for many seconds.
pub(super) fn weigh(limit: u64, processes: Vec<Entry>) -> Receiver<bool> {
    let quick = |entry: &Entry| bytes(entry, "status", ["RssAnon", "RssShmem"]).unwrap_or(0);
    let exact = move |entry: &Entry| {
        let shared = bytes(entry, "smaps_rollup", ["Pss_Anon", "Pss_Shmem"]);
        shared.unwrap_or_else(|| quick(entry))
    };
    let (answer, found) = channel();
    let look = move || {
        // The quick sum counts shared memory for each of them.
        let over = processes.iter().map(quick).sum::<u64>() > limit
            && processes.iter().map(exact).sum::<u64>() > limit;
        let _ = answer.send(over);
    };
    // Without a place for one more thread there is no answer. Then this stage
    // is about to end anyway.
    let _ = thread::Builder::new().spawn(look);
    found
}

/// The threads that count toward this user's limit now.
pub(super) fn threads(user: u32) -> Result<u64> {
    let texts = numbers()?
        .filter_map(|number| fs::read_to_string(format!("/proc/{number}/status")).ok())
        .filter(|text| status(text, "Uid") == Some(user.into()));
    Ok(texts.filter_map(|text| status(&text, "Threads")).sum())
}

/// Send a signal to exactly this process, if it still exists.
fn send(process: Process, signal: Signal) -> Result<()> {
    let Some(number) = Pid::from_raw(process.number) else {
        return Ok(());
    };
    let handle = match pidfd_open(number, PidfdFlags::empty()) {
        Ok(handle) => handle,
        Err(Errno::SRCH) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    // The handle stays with one process. Is it still the one we mean?
    if look(process.number).is_some_and(|now| now.process == process) {
        match pidfd_send_signal(&handle, signal) {
            Ok(()) | Err(Errno::SRCH) => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// How the guest has ended, if it has.
pub(super) fn outcome(guest: BorrowedFd<'_>) -> Result<Option<WaitIdStatus>> {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG;
    loop {
        match waitid(WaitId::PidFd(guest), options) {
            Err(Errno::INTR) => (),
            result => return Ok(result?),
        }
    }
}

/// Everything below this process that still runs. What the guest started and
/// left alone counts toward the limit of the user until somebody takes it in,
/// also after its end. The guest itself stays for whoever asks for its outcome.
pub(super) fn running(guest: Pid) -> Result<Vec<Entry>> {
    let own = getpid().as_raw_pid();
    let mut found = below()?;
    found.retain(|entry| {
        let number = Pid::from_raw(entry.process.number);
        if entry.ended && entry.parent == own && number != Some(guest) {
            // It may be gone already. That is fine too.
            let _ = waitpid(number, WaitOptions::NOHANG);
        }
        !entry.ended
    });
    Ok(found)
}

/// Make everything below this process stand still, or fail at some point. The
/// answer says how many threads these are.
pub(super) fn stop(until: Instant) -> Result<u64> {
    // A process that only stands still keeps its place under the limit. So the
    // others run out of places, and then this list is whole.
    let mut still = BTreeSet::new();
    loop {
        let found = below()?;
        let processes = found.iter().map(|entry| entry.process);
        let moving: Vec<_> = processes.filter(|one| !still.contains(one)).collect();
        if moving.is_empty() {
            return Ok(found.iter().map(|entry| entry.threads).sum());
        }
        ensure!(Instant::now() < until, "processes of a stage keep starting");
        for process in moving {
            send(process, Signal::STOP)?;
            still.insert(process);
        }
    }
}

/// End everything below this process, or fail at some point.
pub(super) fn end(until: Instant) -> Result<()> {
    loop {
        // One after the other. Hundreds that end in the same moment get in each
        // other's way, and that has taken longer than a whole stage may.
        for entry in below()? {
            send(entry.process, Signal::KILL)?;
        }
        loop {
            match wait(WaitOptions::NOHANG) {
                Ok(Some(_)) | Err(Errno::INTR) => (),
                Ok(None) => break,
                // Nothing is left. Orphans would have come back to this process.
                Err(Errno::CHILD) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
        ensure!(Instant::now() < until, "a process of a stage does not end");
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process::Command, sync::mpsc::TryRecvError};

    #[test]
    fn a_program_cannot_hide_behind_its_name() {
        let stat = "7 (a) R 1 (b) S 42 7 7 0 -1 4194304 100 0 0 0 1 2 0 0 20 0 3 0 98765 1 2";
        let entry = entry(7, stat).unwrap();
        assert_eq!((entry.parent, entry.threads, entry.ended), (42, 3, false));
        assert_eq!(
            entry.process,
            Process {
                number: 7,
                start: 98765
            }
        );
        let ended = stat.replacen(") S", ") Z", 1);
        assert!(super::entry(7, &ended).unwrap().ended);
        assert!(super::entry(7, "7 (cut").is_none());
        assert!(super::entry(7, "7 (cut) S 1").is_none());
    }

    #[test]
    fn a_status_is_read_by_its_whole_name() {
        let text = "Name:\tRssAnon\nUid:\t1000\t0\t0\t0\nRssAnon:\t    12 kB\nThreads:\t3\n";
        assert_eq!(status(text, "RssAnon"), Some(12));
        assert_eq!(status(text, "Uid"), Some(1000));
        assert_eq!(status(text, "Rss"), None);
        assert_eq!(status(text, "RssShmem"), None);
    }

    #[test]
    fn this_process_finds_its_own_child_and_its_memory() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let mut found = below().unwrap();
        found.retain(|entry| entry.process.number == child.id() as i32);
        assert_eq!(found.len(), 1);
        let own = found[0].process;
        assert!(!weigh(1 << 40, below().unwrap()).recv().unwrap());
        assert!(weigh(0, found).recv().unwrap());
        // This one takes a while, and nobody waits for it.
        let many = (0..20_000).filter_map(|_| look(own.number)).collect();
        let answer = weigh(0, many);
        assert_eq!(answer.try_recv(), Err(TryRecvError::Empty));
        assert!(answer.recv().unwrap());
        assert!(threads(rustix::process::getuid().as_raw()).unwrap() > 0);
        // Another process has the number now, as far as this can tell.
        let other = Process {
            start: own.start + 1,
            ..own
        };
        send(other, Signal::KILL).unwrap();
        thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none());
        send(own, Signal::KILL).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn a_look_takes_in_what_has_ended_but_not_the_guest() {
        // It takes in every child of this process, also those of other tests.
        // So this test runs again in a process of its own.
        const ALONE: &str = "ALCHEMI_TEST_ALONE";
        if env::var_os(ALONE).is_none() {
            let name =
                "enclosure::processes::tests::a_look_takes_in_what_has_ended_but_not_the_guest";
            let mut again = Command::new(env::current_exe().unwrap());
            let done = again
                .args(["--exact", name])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&done.stdout);
            assert!(done.status.success() && text.contains("1 passed"), "{text}");
            return;
        }
        let start = |script| Command::new("sh").args(["-c", script]).spawn().unwrap();
        let (mut guest, mut orphan) = (start("exit 7"), start("exit 0"));
        let mut other = start("exec sleep 30");
        let until = Instant::now() + Duration::from_secs(10);
        while below().unwrap().iter().filter(|entry| entry.ended).count() < 2 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        let found = running(Pid::from_child(&guest)).unwrap();
        let numbers: Vec<_> = found.iter().map(|entry| entry.process.number).collect();
        assert_eq!(numbers, [other.id() as i32]);
        assert_eq!(guest.wait().unwrap().code(), Some(7));
        assert!(orphan.wait().is_err());
        other.kill().unwrap();
        other.wait().unwrap();
    }
}
