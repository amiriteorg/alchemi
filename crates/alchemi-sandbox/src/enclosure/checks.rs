//! What Alchemi can see for itself of the machine around it. None of this
//! proves a virtual machine. It only stops the mistakes that would be silent.
use super::{landlock, room, statement::Statement};
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    fs::{FsWord, statfs, statvfs},
    process::{DumpableBehavior, geteuid, getuid, set_dumpable_behavior},
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

/// The largest statement that Alchemi reads.
const LARGEST: u64 = 64 * 1024;
/// A file system that lives in memory and ends with the machine.
const TMPFS: FsWord = 0x0102_1994;

/// The statement, if this machine still is what it says.
pub(super) fn current(image: &str, file: &Path) -> Result<Statement> {
    ensure!(
        !getuid().is_root() && !geteuid().is_root(),
        "enclosing-vm requires a user without privileges"
    );
    let context = || format!("cannot use {}", file.display());
    only_root_can_change(file).with_context(context)?;
    let mut bytes = Vec::new();
    File::open(file)
        .and_then(|file| file.take(LARGEST + 1).read_to_end(&mut bytes))
        .with_context(context)?;
    ensure!(
        bytes.len() as u64 <= LARGEST,
        "{} is too large",
        file.display()
    );
    let statement = Statement::parse(&bytes).with_context(context)?;
    ensure!(
        statement.image == image,
        "this machine was started from another image"
    );
    for program in [&statement.node, &statement.python].into_iter().flatten() {
        only_root_can_change(program)
            .with_context(|| format!("cannot use {}", program.display()))?;
    }
    scratch(&statement.scratch)
        .with_context(|| format!("cannot use {}", statement.scratch.display()))?;
    #[cfg(target_arch = "x86_64")]
    ensure!(
        virtual_processor(&fs::read_to_string("/proc/cpuinfo")?),
        "this machine is not virtual"
    );
    if !statement.allowlist {
        only_loopback()?;
    }
    if statement.landlock {
        ensure!(
            landlock::version() >= landlock::OLDEST,
            "this kernel has no Landlock, or an old one"
        );
        for program in [&statement.node, &statement.python].into_iter().flatten() {
            landlock::reachable(file, program)
                .with_context(|| format!("cannot use {}", program.display()))?;
        }
    }
    Ok(statement)
}

/// Keep other processes of the same user out of this one's memory.
pub(super) fn unreadable() -> Result<()> {
    Ok(set_dumpable_behavior(DumpableBehavior::NotDumpable)?)
}

/// Each folder, link and file on the way to `path` belongs to root, and nobody
/// else can write to it. So a stage can't choose what the path leads to.
pub(super) fn only_root_can_change(path: &Path) -> Result<()> {
    let steps = |path: &Path| -> Vec<OsString> {
        let names = path.components().rev().filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_owned()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        });
        names.collect()
    };
    ensure!(path.is_absolute(), "expected an absolute path");
    let mut at = PathBuf::from("/");
    let mut left = steps(path);
    let mut links = 0;
    loop {
        let found = fs::symlink_metadata(&at).with_context(|| at.display().to_string())?;
        ensure!(
            found.uid() == 0 && (found.is_symlink() || found.mode() & 0o022 == 0),
            "somebody other than root can change {}",
            at.display()
        );
        if found.is_symlink() {
            links += 1;
            ensure!(links <= 40, "too many links");
            let target = fs::read_link(&at)?;
            left.extend(steps(&target));
            at.pop();
            if target.is_absolute() {
                at = "/".into();
            }
        }
        match left.pop() {
            Some(name) if name == ".." => {
                at.pop();
            }
            Some(name) => at.push(name),
            None => return Ok(()),
        }
    }
}

fn scratch(folder: &Path) -> Result<()> {
    ensure!(
        fs::canonicalize(folder)? == folder && folder.is_dir(),
        "expected a folder and no link"
    );
    only_root_can_change(folder.parent().context("expected a folder below /")?)?;
    ensure!(statfs(folder)?.f_type == TMPFS, "expected a tmpfs");
    let found = fs::metadata(folder)?;
    let own = found.uid() == getuid().as_raw();
    // As in /tmp, where users can't touch each other's folders.
    let sticky = found.mode() & 0o1000 != 0 && (own || found.uid() == 0);
    ensure!(
        sticky || (own && found.mode() & 0o022 == 0),
        "expected a folder of this user, or one like /tmp"
    );
    let size = statvfs(folder)?;
    ensure!(
        size.f_blocks == 0 || size.f_blocks.saturating_mul(size.f_frsize) >= room::SPACE,
        "expected space for at least {} MB",
        room::SPACE >> 20
    );
    Ok(())
}

/// Processors that belong to a hypervisor's guest say so on x86-64.
#[cfg(any(test, target_arch = "x86_64"))]
fn virtual_processor(cpuinfo: &str) -> bool {
    cpuinfo.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, flags)| {
            name.trim() == "flags" && flags.split_whitespace().any(|flag| flag == "hypervisor")
        })
    })
}

/// The names in this process's own network, from /proc/net/dev.
fn interfaces(devices: &str) -> impl Iterator<Item = &str> {
    let lines = devices.lines().skip(2);
    lines.filter_map(|line| Some(line.split_once(':')?.0.trim()))
}

/// An interface that is down carries nothing. Kernels often come with a few
/// tunnels in that state.
fn only_loopback() -> Result<()> {
    let devices = fs::read_to_string("/proc/net/dev").context("cannot list the network")?;
    for name in interfaces(&devices) {
        if name == "lo" {
            continue;
        }
        let flags = fs::read_to_string(format!("/sys/class/net/{name}/flags"));
        let flags = flags.with_context(|| format!("cannot read the state of {name}"))?;
        let flags = flags.trim().trim_start_matches("0x");
        if u32::from_str_radix(flags, 16)? & 1 != 0 {
            bail!("the statement says no network, but {name} is up");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn a_path_counts_as_safe_only_if_root_owns_every_step() {
        for path in [
            "/",
            "/usr",
            "/usr/bin/env",
            "/bin/sh",
            "/usr/../proc/version",
        ] {
            only_root_can_change(Path::new(path)).unwrap();
        }
        // Everyone may write there, whoever owns the file itself.
        for path in ["/tmp", "/tmp/../usr/bin/env", "usr/bin/env", "/missing"] {
            assert!(only_root_can_change(Path::new(path)).is_err(), "{path}");
        }
        let folder = tempfile::tempdir().unwrap();
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let link = folder.path().join("link");
        symlink("/usr/bin/env", &link).unwrap();
        assert!(only_root_can_change(&link).is_err());
    }

    #[test]
    fn a_virtual_processor_says_so_among_its_flags() {
        let real = "processor\t: 0\nmodel name\t: hypervisor\nflags\t\t: fpu sse2\n";
        assert!(!virtual_processor(real));
        let guest = "processor\t: 0\nflags\t\t: fpu hypervisor sse2\n";
        assert!(virtual_processor(guest));
        assert!(!virtual_processor("flags\t: hypervisor2"));
    }

    #[test]
    fn the_names_of_interfaces_come_without_their_numbers() {
        let devices = "Inter-| Receive\n face |bytes\n    lo:  12 0\n  eth0:0 0\n";
        assert_eq!(interfaces(devices).collect::<Vec<_>>(), ["lo", "eth0"]);
    }
}
