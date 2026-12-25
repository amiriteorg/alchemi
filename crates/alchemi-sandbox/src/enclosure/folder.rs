//! The folder of one stage, in memory. It goes when the stage ends, or with
//! the next stage if its supervisor was killed.
use anyhow::{Context, Result, ensure};
use rustix::{
    fs::{
        AtFlags, CWD, Dir, Mode, OFlags, RenameFlags, chmod, openat, renameat_with, statat,
        unlinkat,
    },
    io::Errno,
    path::Arg,
};
use std::{
    ffi::{CStr, OsStr},
    fs::{self, DirBuilder, File, Permissions},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::{DirBuilderExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

const PREFIX: &str = "alchemi-";
/// The promise to a stage that it gets what it may need. The length of this file
/// is the number of threads in the machine at which this one gets no more. The
/// file is gone as soon as anybody has seen that others took too much.
const PROMISE: &str = "promise";
/// Longer than anybody needs between making a folder and locking it.
const AGE: Duration = Duration::from_secs(60);

pub(super) struct Folder {
    path: PathBuf,
    /// Held as long as the folder is in use.
    _lock: File,
}

impl Folder {
    pub(super) fn create(scratch: &Path) -> Result<Self> {
        let path = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(8)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(scratch)?
            .keep();
        let lock = File::open(&path)?;
        lock.try_lock()?;
        let folder = Self { path, _lock: lock };
        for name in [folder.work(), folder.temporary()] {
            DirBuilder::new().mode(0o700).create(name)?;
        }
        Ok(folder)
    }

    pub(super) fn work(&self) -> PathBuf {
        self.path.join("work")
    }

    pub(super) fn temporary(&self) -> PathBuf {
        self.path.join("tmp")
    }

    pub(super) fn promise(&self, threads: u64) -> Result<()> {
        // Only a length, since there may be no space for any content.
        Ok(File::create(self.path.join(PROMISE))?.set_len(threads)?)
    }

    pub(super) fn is_promise_broken(&self) -> bool {
        !self.path.join(PROMISE).exists()
    }

    pub(super) fn remove(self) -> Result<()> {
        remove(&self.path).context("cannot remove the folder of a stage")
    }
}

/// The folders of all stages, also of those that nobody watches any more.
fn stages(scratch: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = fs::read_dir(scratch).into_iter().flatten().flatten();
    let named = |name: &OsStr| name.to_str().is_some_and(|name| name.starts_with(PREFIX));
    let stages = entries.filter(move |entry| named(&entry.file_name()));
    stages.map(|entry| entry.path())
}

/// Break the promise to every stage that gets no more before there are this many
/// threads. This needs no space.
pub(super) fn break_promises(scratch: &Path, threads: u64) {
    for path in stages(scratch) {
        let Ok(folder) = enter(CWD, &path) else {
            continue;
        };
        let promise = statat(&folder, PROMISE, AtFlags::SYMLINK_NOFOLLOW);
        if promise.is_ok_and(|promise| u64::try_from(promise.st_size).unwrap_or(0) < threads) {
            let _ = unlinkat(folder, PROMISE, AtFlags::empty());
        }
    }
}

/// How many threads there may be until the first of the running stages gets no
/// more. Nobody holds the folder of a supervisor that was killed.
pub(super) fn promised(scratch: &Path) -> Option<u64> {
    let promise = |path: PathBuf| {
        let threads = fs::symlink_metadata(path.join(PROMISE)).ok()?.len();
        let held = File::open(path).ok()?.try_lock().is_err();
        held.then_some(threads)
    };
    stages(scratch).filter_map(promise).min()
}

/// Open a folder itself, and nothing that a link of this name leads to.
/// Whoever filled it may have closed it.
fn enter(place: impl AsFd, name: impl Arg) -> rustix::io::Result<OwnedFd> {
    let folder = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let found = openat(place, name, OFlags::PATH | folder, Mode::empty())?;
    // This link comes from the kernel. It leads to what is open here.
    chmod(format!("/proc/self/fd/{}", found.as_raw_fd()), Mode::RWXU)?;
    openat(found, c".", folder, Mode::empty())
}

/// Remove everything in an open folder that is no folder itself, and hand over
/// the names of the others. The answer says whether there was anything.
fn clear(
    folder: &OwnedFd,
    mut inner: impl FnMut(&CStr) -> rustix::io::Result<()>,
) -> rustix::io::Result<bool> {
    let mut any = false;
    for entry in Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        any = true;
        match unlinkat(folder, name, AtFlags::empty()) {
            Err(Errno::ISDIR) => inner(name)?,
            result => result?,
        }
    }
    Ok(any)
}

/// Remove a folder that somebody else filled, with any depth and any modes.
/// Its folders move up before they go. So no path gets long, and nothing here
/// works its way down. A program that still runs in there can put a link in
/// the place of a folder at any moment, but no step follows one.
fn remove(path: &Path) -> rustix::io::Result<()> {
    let top = enter(CWD, path)?;
    let mut number = 0_u64;
    while clear(&top, |name| {
        let folder = enter(&top, name)?;
        clear(&folder, |name| {
            // A folder can only move if its owner may write to it.
            enter(&folder, name)?;
            loop {
                number += 1;
                let new = format!(".{number}");
                match renameat_with(&folder, name, &top, new, RenameFlags::NOREPLACE) {
                    Err(Errno::EXIST) => (),
                    result => return result,
                }
            }
        })?;
        unlinkat(&top, name, AtFlags::REMOVEDIR)
    })? {}
    unlinkat(CWD, path, AtFlags::REMOVEDIR)
}

/// The lock of a folder that nobody has used for a while.
fn abandoned(path: &Path) -> Result<File> {
    let age = fs::symlink_metadata(path)?.modified()?.elapsed()?;
    ensure!(age > AGE, "somebody may be about to lock this folder");
    let lock = File::from(enter(CWD, path)?);
    lock.try_lock()?;
    Ok(lock)
}

/// Remove what supervisors left behind that were killed themselves. Someone
/// else may do the same right now, so nothing here has to work.
pub(super) fn sweep(scratch: &Path) {
    for path in stages(scratch) {
        if let Ok(_lock) = abandoned(&path) {
            let _ = remove(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, symlink},
        },
        thread,
        time::{Instant, SystemTime},
    };

    #[test]
    fn a_folder_goes_whatever_a_stage_left_in_it() {
        // If this fails, the folder stays. The standard library would need more
        // than its stack to remove it.
        let scratch = tempfile::tempdir().unwrap().keep();
        let kept = scratch.join("kept");
        fs::write(&kept, "kept").unwrap();
        let folder = Folder::create(&scratch).unwrap();
        let work = folder.work();
        for path in [&folder.path, &work, &folder.temporary()] {
            assert_eq!(fs::metadata(path).unwrap().mode() & 0o777, 0o700);
        }
        symlink(&kept, work.join("link")).unwrap();
        symlink(&scratch, work.join("folder link")).unwrap();
        fs::write(work.join(OsStr::from_bytes(b"\xff\n")), "text").unwrap();
        for name in [".1", ".2", ".3"] {
            fs::create_dir_all(work.join(name).join(name).join(name)).unwrap();
            // Whichever goes first, what it holds meets a name that is taken.
            fs::create_dir_all(folder.path.join(name).join(name)).unwrap();
        }
        let closed = work.join("closed");
        fs::create_dir_all(closed.join("inside")).unwrap();
        for path in [closed.join("inside"), closed] {
            fs::set_permissions(path, Permissions::from_mode(0o000)).unwrap();
        }
        // Far deeper than a path can name.
        let deep = folder.temporary().join("deep");
        fs::create_dir(&deep).unwrap();
        let mut at = File::open(&deep).unwrap();
        for _ in 0..20_000 {
            use rustix::fs::{Mode, OFlags, mkdirat, openat};
            mkdirat(&at, "d", Mode::RWXU).unwrap();
            at = openat(&at, "d", OFlags::DIRECTORY, Mode::empty())
                .unwrap()
                .into();
        }
        folder.remove().unwrap();
        let left: Vec<_> = fs::read_dir(&scratch).unwrap().collect();
        assert_eq!(left.len(), 1);
        assert_eq!(fs::read(kept).unwrap(), b"kept");
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn a_sweep_only_takes_old_folders_that_nobody_holds() {
        let scratch = tempfile::tempdir().unwrap();
        let at = |name: &str| scratch.path().join(name);
        let age = |path: &Path| {
            let past = SystemTime::now() - AGE * 2;
            File::open(path).unwrap().set_modified(past).unwrap();
        };
        let held = Folder::create(scratch.path()).unwrap();
        age(&held.path);
        for name in ["alchemi-old", "alchemi-new", "other"] {
            fs::create_dir_all(at(name).join("work")).unwrap();
        }
        age(&at("alchemi-old"));
        age(&at("other"));
        fs::write(at("alchemi-file"), "text").unwrap();
        age(&at("alchemi-file"));
        sweep(scratch.path());
        assert!(!at("alchemi-old").exists());
        for path in [
            at("alchemi-new"),
            at("other"),
            at("alchemi-file"),
            held.work(),
        ] {
            assert!(path.exists(), "{}", path.display());
        }
        held.remove().unwrap();
    }

    #[test]
    fn a_promise_holds_until_anybody_breaks_it() {
        let scratch = tempfile::tempdir().unwrap();
        let [first, second, late] = [(); 3].map(|()| Folder::create(scratch.path()).unwrap());
        assert_eq!(promised(scratch.path()), None);
        first.promise(700).unwrap();
        second.promise(600).unwrap();
        assert_eq!(promised(scratch.path()), Some(600));
        break_promises(scratch.path(), 700);
        assert_eq!(
            [&first, &second].map(Folder::is_promise_broken),
            [false, true]
        );
        assert_eq!(promised(scratch.path()), Some(700));
        break_promises(scratch.path(), u64::MAX);
        assert!(first.is_promise_broken());
        // This one has not begun before.
        late.promise(800).unwrap();
        assert!(!late.is_promise_broken());
        assert_eq!(promised(scratch.path()), Some(800));
        // Nobody holds it any more, as if its supervisor had been killed. A
        // process that another test starts has a copy of the lock for a moment.
        let path = late.path.clone();
        drop(late);
        let until = Instant::now() + AGE;
        while promised(scratch.path()).is_some() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
        remove(&path).unwrap();
        first.remove().unwrap();
        second.remove().unwrap();
    }

    #[test]
    fn a_link_never_stands_for_the_folder_that_it_leads_to() {
        let scratch = tempfile::tempdir().unwrap();
        let other = scratch.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("file"), "text").unwrap();
        fs::set_permissions(&other, Permissions::from_mode(0o500)).unwrap();
        let link = scratch.path().join("link");
        symlink(&other, &link).unwrap();
        assert!(enter(CWD, &link).is_err());
        assert!(remove(&link).is_err());
        assert_eq!(fs::metadata(&other).unwrap().mode() & 0o777, 0o500);
        remove(&other).unwrap();
        assert!(!other.exists());
    }
}
