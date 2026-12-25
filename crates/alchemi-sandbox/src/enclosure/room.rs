//! Places for processes, space for files and memory. Everybody in the machine
//! takes them from the same supply. A program that gets an error because others
//! took the rest shows nothing about its project. So a stage starts with enough
//! or not at all, and it proves nothing once something has run out.
use super::{
    folder::{self, Folder},
    processes,
};
use anyhow::{Context, Result, ensure};
use rustix::{
    fs::statvfs,
    process::{Resource, Rlimit, getrlimit, getuid, setrlimit},
};
use std::{
    fs::{self, File},
    path::Path,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

/// As many threads as Docker lets the largest stage here have.
pub(super) const PLACES: u64 = 160;
/// Both folders of a stage in Docker together, and more files than a snapshot
/// can have.
pub(super) const SPACE: u64 = 96 << 20;
const FILES: u64 = 25_000;

/// The system counts all threads of a user together. So many can join them
/// while a stage runs, and it still has its places. After those nothing new
/// starts in there, however fast a program multiplies. A larger crowd that
/// fights for the processors would outlast its supervisor.
const OTHERS: u64 = 1024;

/// Others may be about to end.
const WAIT: Duration = Duration::from_secs(2);
const STACK: usize = 16 << 10;

/// The room of one stage.
pub(super) struct Room<'a> {
    scratch: &'a Path,
    folder: &'a Folder,
    /// The number of threads at which this stage gets no more.
    limit: u64,
    /// How many processes had to end for lack of memory before it began.
    killed: u64,
}

impl<'a> Room<'a> {
    /// Find room for one more stage.
    pub(super) fn find(scratch: &'a Path, folder: &'a Folder) -> Result<Self> {
        let killed = killed();
        let most = getrlimit(Resource::Nproc).maximum;
        ensure!(
            most.is_none_or(|most| most >= PLACES),
            "this user may not start enough processes"
        );
        let door = File::open(scratch)?;
        let until = Instant::now() + WAIT;
        loop {
            // One stage at a time tries this out. Many at once would take each
            // other's places.
            door.lock()?;
            let found = look(scratch, most);
            if let Ok(limit) = found {
                folder.promise(limit)?;
            }
            door.unlock()?;
            if found.is_ok() || Instant::now() >= until {
                return Ok(Self {
                    scratch,
                    folder,
                    limit: found.context("no room for a stage")?,
                    killed,
                });
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether anybody has seen something run out since this stage began. Who
    /// sees it first tells the others. One of them may have got an error from
    /// it, and there may be enough again by the time that one looks.
    pub(super) fn is_gone(&self) -> bool {
        let thread = thread::Builder::new().stack_size(STACK).spawn(|| ());
        if thread.is_err() || !has_space(self.scratch, 1 << 20, 1).unwrap_or(false) {
            folder::break_promises(self.scratch, u64::MAX);
            return true;
        }
        self.folder.is_promise_broken() || killed() != self.killed
    }

    /// Whether the others leave this stage its places. A single free one would
    /// not tell. A stage that got no more can free some just by ending.
    pub(super) fn is_kept(&self, own_threads: u64) -> Result<bool> {
        let others = there()?.saturating_sub(own_threads);
        Ok(others + PLACES <= self.limit)
    }

    /// Break the promise to every stage that may have too little left right now.
    pub(super) fn tell_others(&self) {
        let there = there().unwrap_or(u64::MAX);
        folder::break_promises(self.scratch, there.saturating_add(PLACES));
    }
}

/// All threads of this user.
fn there() -> Result<u64> {
    processes::threads(getuid().as_raw())
}

/// Find out whether one more stage fits, and how many threads there may be
/// until it gets no more.
fn look(scratch: &Path, most: Option<u64>) -> Result<u64> {
    let there = there()?;
    let limit = there + OTHERS + PLACES;
    let limit = most.map_or(limit, |most| most.min(limit));
    let set = |maximum| {
        let limits = Rlimit {
            current: Some(limit),
            maximum,
        };
        setrlimit(Resource::Nproc, limits)
    };
    set(most)?;
    ensure!(has_space(scratch, SPACE, FILES)?, "too little space");
    // Trying it out takes these places for a moment. The stages that run already
    // keep theirs meanwhile.
    let kept = folder::promised(scratch).is_none_or(|first| there + 2 * PLACES <= first);
    // A limit of the machine itself must lie above this one. Nobody here would
    // see that others have reached it.
    let below = free().is_none_or(|free| limit <= there + free);
    let fits = below && kept && fits(PLACES);
    ensure!(fits, "too few places for processes");
    // From here on nobody in this stage can raise it again.
    set(Some(limit))?;
    Ok(limit)
}

/// How many more threads the machine itself allows, all users together.
fn free() -> Option<u64> {
    let number = |name: &str| -> Option<u64> {
        let text = fs::read_to_string(Path::new("/sys/fs/cgroup").join(name)).ok()?;
        text.trim().parse().ok()
    };
    Some(number("pids.max")?.saturating_sub(number("pids.current")?))
}

/// How many processes the kernel has ended because there was no memory left.
fn killed() -> u64 {
    let text = fs::read_to_string("/proc/vmstat").unwrap_or_default();
    let mut lines = text.lines();
    let count = lines.find_map(|line| line.strip_prefix("oom_kill ")?.parse().ok());
    count.unwrap_or(0)
}

/// Whether this many more threads can exist at the same time.
fn fits(threads: u64) -> bool {
    let gate = Mutex::new(());
    thread::scope(|scope| {
        let closed = gate.lock();
        let wait = || drop(gate.lock());
        let fits = (0..threads).all(|_| {
            let thread = thread::Builder::new().stack_size(STACK);
            thread.spawn_scoped(scope, wait).is_ok()
        });
        drop(closed);
        fits
    })
}

/// A file system without limits says that it has no size at all.
pub(super) fn has_space(folder: &Path, bytes: u64, files: u64) -> Result<bool> {
    let found = statvfs(folder)?;
    Ok(
        (found.f_blocks == 0 || found.f_bavail.saturating_mul(found.f_frsize) >= bytes)
            && (found.f_files == 0 || found.f_favail >= files),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_the_space_that_it_says() {
        let folder = tempfile::tempdir().unwrap();
        assert!(has_space(folder.path(), 1, 1).unwrap());
        assert!(!has_space(folder.path(), u64::MAX, 1).unwrap());
        assert!(!has_space(folder.path(), 1, u64::MAX).unwrap());
        assert!(has_space(&folder.path().join("missing"), 1, 1).is_err());
    }
}
