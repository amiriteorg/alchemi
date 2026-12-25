//! A stage reads the programs of the image and writes to its own folder. The
//! kernel enforces that, and nobody needs a privilege to ask for it.
//! See <https://docs.kernel.org/userspace-api/landlock.html>.
use anyhow::{Context, Result, ensure};
use rustix::fs::{FileType, Mode, OFlags, fstat, open};
use std::{
    fs, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
};

/// The first version that can refuse to empty a file.
pub(super) const OLDEST: u32 = 3;
/// The first version that keeps signals inside.
const SIGNALS: u32 = 6;

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
const TRUNCATE: u64 = 1 << 14;
/// All rights of version 3. Whatever no rule grants is refused.
const ALL: u64 = (1 << 15) - 1;
const READ: u64 = EXECUTE | READ_FILE | READ_FOLDER;
/// A rule for a single file can't contain the rights of a folder.
const FILE: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;

/// Where images keep programs, libraries and their settings.
const PROGRAMS: [&str; 10] = [
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/opt",
    "/node_modules",
    "/var/cache/fontconfig",
];

#[repr(C)]
struct Ruleset {
    files: u64,
    network: u64,
    scopes: u64,
}

#[repr(C, packed)]
struct Below {
    allowed: u64,
    parent: i32,
}

/// 0 stands for a kernel without Landlock.
pub(super) fn version() -> u32 {
    // SAFETY: With this flag the call takes no attributes and only answers.
    let answer = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<Ruleset>(),
            0_usize,
            1_u32,
        )
    };
    u32::try_from(answer).unwrap_or(0)
}

struct Rules(OwnedFd);

impl Rules {
    fn new() -> Result<Self> {
        let signals = version() >= SIGNALS;
        let rules = Ruleset {
            files: ALL,
            // Tests talk to their own servers on the loopback interface.
            network: 0,
            // No signals to, and no abstract sockets of, processes outside.
            scopes: if signals { 0b11 } else { 0 },
        };
        // SAFETY: The kernel reads one structure of this size.
        let answer = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &raw const rules,
                size_of::<Ruleset>(),
                0_u32,
            )
        };
        let descriptor = i32::try_from(answer)?;
        ensure!(descriptor >= 0, io::Error::last_os_error());
        // SAFETY: The call has just made this descriptor for us.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(descriptor) }))
    }

    /// Grant rights to a file, or to a folder with everything below it.
    fn allow(&self, path: &Path, rights: u64) -> Result<()> {
        // This only names the place, so it needs no right to read there. With
        // musl the standard library drops the flag.
        let place = open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
            .with_context(|| path.display().to_string())?;
        let folder = FileType::from_raw_mode(fstat(&place)?.st_mode).is_dir();
        let rule = Below {
            allowed: if folder { rights } else { rights & FILE },
            parent: place.as_raw_fd(),
        };
        // SAFETY: Both descriptors are open, and the kernel copies the rule.
        let answer = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                self.0.as_raw_fd(),
                1_u32,
                &raw const rule,
                0_u32,
            )
        };
        ensure!(answer == 0, io::Error::last_os_error());
        Ok(())
    }

    /// Let a stage read everything below `path` except for some folders. A
    /// folder that contains one of those can't be listed.
    fn allow_around(&self, path: &Path, closed: &[PathBuf]) -> Result<()> {
        if closed.iter().any(|folder| path.starts_with(folder)) {
            return Ok(());
        }
        if !closed.iter().any(|folder| folder.starts_with(path)) {
            return self.allow(path, READ);
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            // A link grants nothing. Its target needs a rule of its own.
            if !entry.file_type()?.is_symlink() {
                self.allow_around(&entry.path(), closed)?;
            }
        }
        Ok(())
    }

    /// Hold back this thread and whatever it starts, for good.
    fn enforce(&self) -> Result<()> {
        // SAFETY: The call only takes a descriptor that is open.
        let answer =
            unsafe { libc::syscall(libc::SYS_landlock_restrict_self, self.0.as_raw_fd(), 0_u32) };
        ensure!(answer == 0, io::Error::last_os_error());
        Ok(())
    }
}

/// The path in a line of /proc/self/mountinfo. A space, a tab, a line break
/// and a backslash are three octal digits after a backslash there.
fn mount_point(line: &[u8]) -> Option<PathBuf> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let field = line.split(|&c| c == b' ').nth(4)?;
    let mut path = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        let digits = (first == b'\\').then(|| after.get(..3)).flatten();
        if let Some(digits) = digits {
            let digits = std::str::from_utf8(digits).ok()?;
            path.push(u8::from_str_radix(digits, 8).ok()?);
            rest = &after[3..];
        } else {
            path.push(first);
        }
    }
    Some(OsString::from_vec(path).into())
}

/// What a stage can't read although it lies among the programs: the folder of
/// the statement, where operators may keep their contracts too, and folders
/// that somebody mounted there. Those are no part of the image. A project may
/// be at /usr/src/app, for example.
fn closed(statement: &Path, roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let folder = fs::canonicalize(statement)?;
    let folder = folder.parent().context("expected a folder")?;
    ensure!(
        !roots.iter().any(|root| root.starts_with(folder)),
        "the statement needs a folder of its own"
    );
    let list = fs::read("/proc/self/mountinfo").context("cannot list the mounts")?;
    let mut closed: Vec<_> = list
        .split(|&c| c == b'\n')
        .filter_map(mount_point)
        // A folder mounted in place of a root is there on purpose.
        .filter(|point| !roots.contains(point) && roots.iter().any(|root| point.starts_with(root)))
        .filter(|point| point.is_dir())
        .collect();
    closed.push(folder.into());
    Ok(closed)
}

/// Some of these are links to another one, and some don't exist.
fn roots() -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for root in PROGRAMS {
        match fs::canonicalize(root) {
            Ok(path) => found.push(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error).context(root),
        }
    }
    Ok(found)
}

/// A program in a closed folder would only fail later, and without a reason.
pub(super) fn reachable(statement: &Path, program: &Path) -> Result<()> {
    let real = fs::canonicalize(program)?;
    let roots = roots()?;
    let closed = closed(statement, &roots)?;
    ensure!(
        roots.iter().any(|root| real.starts_with(root))
            && !closed.iter().any(|folder| real.starts_with(folder)),
        "a stage can only start programs of the image, below {}",
        PROGRAMS[..8].join(", ")
    );
    Ok(())
}

/// From here on this thread and its processes only have the image's programs
/// and `work` and `temporary`. As in a container, nothing that lies in the
/// temporary folder can be started.
pub(super) fn restrict(statement: &Path, work: &Path, temporary: &Path) -> Result<()> {
    let rules = Rules::new()?;
    let roots = roots()?;
    let closed = closed(statement, &roots)?;
    for root in &roots {
        rules.allow_around(root, &closed)?;
    }
    for system in ["/proc", "/sys"] {
        rules.allow(Path::new(system), READ)?;
    }
    rules.allow(Path::new("/dev/null"), READ_FILE | WRITE_FILE | TRUNCATE)?;
    for device in ["/dev/zero", "/dev/full", "/dev/random", "/dev/urandom"] {
        rules.allow(Path::new(device), READ_FILE | WRITE_FILE)?;
    }
    rules.allow(work, ALL)?;
    rules.allow(temporary, ALL & !EXECUTE)?;
    rules.enforce()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mount_point_keeps_its_unusual_characters() {
        let line = br"36 35 98:0 /a /opt/two\040words\134n rw,noatime - ext4 /dev/x rw";
        assert_eq!(mount_point(line), Some(PathBuf::from("/opt/two words\\n")));
        assert_eq!(mount_point(b""), None);
        assert_eq!(mount_point(br"1 2 3 4 /a\0"), Some("/a\\0".into()));
    }

    #[test]
    fn a_thread_only_keeps_what_the_rules_grant() {
        if version() < OLDEST {
            eprintln!("skipped: this kernel has no Landlock, or an old one");
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        for name in ["statement", "work", "temporary", "other"] {
            fs::create_dir(at(name)).unwrap();
        }
        fs::write(at("statement/file"), "{}").unwrap();
        fs::write(at("other/secret"), "secret").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                rustix::thread::set_no_new_privs(true).unwrap();
                restrict(&at("statement/file"), &at("work"), &at("temporary")).unwrap();
                fs::write(at("work/new"), "text").unwrap();
                fs::write(at("temporary/new"), "text").unwrap();
                fs::write("/dev/null", "text").unwrap();
                assert!(fs::read_dir("/usr").is_ok());
                for (outcome, name) in [
                    (fs::read(at("other/secret")).map(drop), "read"),
                    (fs::write(at("other/new"), "text"), "write"),
                    (fs::File::create(at("other/secret")).map(drop), "empty"),
                    (fs::remove_file(at("other/secret")), "remove"),
                    (fs::rename(at("other/secret"), at("work/taken")), "take"),
                    (fs::hard_link(at("other/secret"), at("work/link")), "link"),
                    (
                        fs::read(at("statement/file")).map(drop),
                        "read the statement",
                    ),
                    (fs::read_dir(at("other")).map(drop), "list"),
                ] {
                    let error = outcome.expect_err(name);
                    assert!(
                        matches!(
                            error.kind(),
                            io::ErrorKind::PermissionDenied | io::ErrorKind::CrossesDevices
                        ),
                        "{name}: {error}"
                    );
                }
            });
        });
        // Only that thread gave something up.
        assert_eq!(fs::read(at("other/secret")).unwrap(), b"secret");
        assert_eq!(fs::read(at("work/new")).unwrap(), b"text");
    }
}
