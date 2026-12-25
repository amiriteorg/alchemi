//! Read committed blobs directly. No checkout, filters or project commands.
use super::super::{Files, Selection, browser, layer::Tree};
use crate::{rules, sources};
use alchemi_adapters::WebSyntax;
use alchemi_core::review::Excluded;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).env("GIT_NO_LAZY_FETCH", "1").args([
        "--no-replace-objects",
        "--no-pager",
        "-c",
        "core.fsmonitor=false",
    ]);
    cmd
}

pub(super) fn resolve(root: &Path, revision: &str) -> Result<String> {
    ensure!(
        !revision.starts_with('-') && !revision.is_empty(),
        "expected a local Git revision"
    );
    ensure!(
        sources::git(root, &["rev-parse", "--show-prefix"])? == b"\n",
        "review requires the repository root"
    );
    let result = git(root)
        .args([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])
        .output()?;
    let id = std::str::from_utf8(&result.stdout)?.trim();
    ensure!(
        result.status.success()
            && matches!(id.len(), 40 | 64)
            && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "commit unavailable locally"
    );
    Ok(id.into())
}

pub(super) fn merge_base(root: &Path, target: &str, head: &str) -> Result<String> {
    let output = git(root)
        .args(["merge-base", "--all", target, head])
        .output()?;
    let bases = std::str::from_utf8(&output.stdout)?;
    ensure!(
        output.status.success() && bases.lines().count() == 1,
        "review requires one common ancestor, check local history"
    );
    resolve(root, bases.trim())
}

/// Every commit after `base` that leads to `head`, oldest first with parents.
/// A commit that does not descend from `base` is not listed.
pub(super) fn descent(root: &Path, base: &str, head: &str) -> Result<Vec<(String, Vec<String>)>> {
    let range = format!("{base}..{head}");
    let list = listing(
        root,
        &[
            "rev-list",
            "--topo-order",
            "--reverse",
            "--ancestry-path",
            "--parents",
            &range,
            "--",
        ],
    )?;
    Ok(list
        .lines()
        .filter_map(|line| {
            let mut ids = line.split(' ').map(str::to_owned);
            Some((ids.next()?, ids.collect()))
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Added,
    Changed,
    Removed,
}

/// Every path that differs between two commits. Do not rely on diff drivers,
/// external commands or rename heuristics.
pub(super) fn differing(root: &Path, from: &str, to: &str) -> Result<Vec<(String, Edit)>> {
    let args = ["diff-tree", "-r", "-z", "--no-renames", "--name-status"];
    let list = listing(root, &[&args[..], &[from, to, "--"]].concat())?;
    let mut fields = list.split_terminator('\0');
    let mut paths = Vec::new();
    while let Some(status) = fields.next() {
        let path = fields.next().context("invalid Git comparison")?;
        let edit = match status {
            "A" => Edit::Added,
            "D" => Edit::Removed,
            _ => Edit::Changed,
        };
        paths.push((path.to_owned(), edit));
    }
    Ok(paths)
}

/// Files that moved, by earlier path. A heuristic, so only use it to refuse.
pub(super) fn renames(root: &Path, from: &str, to: &str) -> Result<Vec<(String, String)>> {
    let args = [
        "diff-tree",
        "-r",
        "-z",
        "-M50%",
        "-l2000",
        "--diff-filter=R",
        "--name-status",
    ];
    let list = listing(root, &[&args[..], &[from, to, "--"]].concat())?;
    let fields: Vec<_> = list.split_terminator('\0').collect();
    fields
        .chunks(3)
        .map(|entry| match entry {
            [_, old, new] => Ok(((*old).to_owned(), (*new).to_owned())),
            _ => anyhow::bail!("invalid Git comparison"),
        })
        .collect()
}

pub(super) fn listing(root: &Path, args: &[&str]) -> Result<String> {
    let mut index = git(root).args(args).stdout(Stdio::piped()).spawn()?;
    let mut bytes = Vec::new();
    let result = index
        .stdout
        .take()
        .unwrap()
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes);
    let status = index.wait()?;
    ensure!(
        result? <= 16 * 1024 * 1024 && status.success(),
        "cannot read Git listing within 16 MiB"
    );
    Ok(String::from_utf8(bytes)?)
}

/// All files of the new side. A review doesn't read each one that could use a
/// name, such as a page, a workflow or a notebook.
#[derive(Clone, Copy)]
pub(super) struct Whole<'a> {
    pub root: &'a Path,
    /// The working tree if there is none.
    pub commit: Option<&'a str>,
}

/// Nobody looks for more words than this at once, or for one that is longer.
pub(super) const WORDS: usize = 200;
const LENGTH: usize = 200;
/// The endings of files that only talk about code.
const PROSE: [&str; 5] = ["md", "markdown", "rst", "adoc", "txt"];

impl Whole<'_> {
    /// Which of these words each file has, without prose. `None` if that is too
    /// much to look for, or if Git can't read everything.
    pub fn find<'w>(
        &self,
        words: &'w BTreeSet<String>,
    ) -> Option<BTreeMap<String, BTreeSet<&'w str>>> {
        if words.is_empty() {
            return Some(BTreeMap::new());
        }
        if words.len() > WORDS || words.iter().any(|word| word.len() > LENGTH) {
            return None;
        }
        // Git goes on without a file that it can't read, so read its errors too.
        let (output, input) = std::io::pipe().ok()?;
        let mut command = git(self.root);
        command.args([
            "grep",
            "--text",
            "--no-textconv",
            "--no-recurse-submodules",
            "--full-name",
            "--no-line-number",
            "--no-column",
            "--no-color",
            "-owFz",
            "-f-",
            self.commit.unwrap_or("--untracked"),
            "--",
            ".",
        ]);
        command.args(PROSE.map(|end| format!(":(exclude,icase)*.{end}")));
        command.stdin(Stdio::piped());
        command.stdout(input.try_clone().ok()?).stderr(input);
        let mut child = command.spawn().ok()?;
        // The output only ends after the last writer is gone.
        drop(command);
        let list: String = words.iter().map(|word| format!("{word}\n")).collect();
        let written = child.stdin.take()?.write_all(list.as_bytes());
        let read = || {
            let mut found = BTreeMap::<_, BTreeSet<_>>::new();
            for line in BufReader::new(output).split(b'\n') {
                let line = String::from_utf8(line.ok()?).ok()?;
                let (file, word) = line.split_once('\0')?;
                let file = match self.commit {
                    Some(id) => file.strip_prefix(id)?.strip_prefix(':')?,
                    None => file,
                };
                let word = words.get(word)?.as_str();
                match found.get_mut(file) {
                    Some(all) => all.insert(word),
                    None => found.insert(file.to_owned(), [word].into()).is_none(),
                };
            }
            Some(found)
        };
        let found = read();
        let status = child.wait().ok()?;
        let complete = written.is_ok() && matches!(status.code(), Some(0 | 1));
        found.filter(|_| complete)
    }
}

pub(super) fn eligible(path: &str) -> bool {
    !path
        .split('/')
        .any(|p| matches!(p, ".git" | "node_modules" | "target" | "dist" | "coverage"))
}

fn included(adapter: &WebSyntax, path: &str, selection: Selection) -> bool {
    eligible(path) && selection.includes(adapter, path)
}

// The ordinary inventory respects ignore rules even for tracked files. A new
// ignore rule must never turn a tracked edit into a clean comparison.
pub(super) fn working_tree(
    root: &Path,
    before: &Snapshot,
    selection: Selection,
    scope: &Scope,
) -> Result<Snapshot> {
    let (mut paths, mut links) = sources::entries(root)?;
    paths.retain(|path| !scope.excludes(path));
    let mib = scope.limit().mib();
    let files = super::super::selected_snapshot(root, &paths, selection, mib)?;
    let adapter = WebSyntax::default();
    links.retain(|path| included(&adapter, path, selection) && !scope.excludes(path));
    let listing = listing(root, &["ls-files", "--stage", "-z"])?;
    let mut tracked = BTreeSet::new();
    for record in listing.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid index entry")?;
        let folder = header.starts_with("160000 ");
        if !folder && included(&adapter, path, selection) && !scope.excludes(path) {
            ensure!(
                header.ends_with(" 0") && sources::valid_relative_path(path),
                "unmerged or unsupported source path"
            );
            tracked.insert(path);
        }
    }
    let known = before.files.keys().chain(before.links.keys());
    tracked.extend(known.map(String::as_str));
    for path in tracked.into_iter().filter(|p| !files.contains_key(*p)) {
        match root.join(path).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(entry) if entry.is_symlink() => links.push(path.to_owned()),
            _ => anyhow::bail!("a tracked source is ignored, inaccessible or nonregular"),
        }
    }
    let target = |path: String| {
        ensure!(sources::valid_relative_path(&path), "unsupported link path");
        let target = root.join(&path).read_link()?;
        Ok((path, target.to_string_lossy().into_owned()))
    };
    Ok(Snapshot {
        files,
        links: links.into_iter().map(target).collect::<Result<_>>()?,
        ..Default::default()
    })
}

/// Only regular files, for those who could not tell that a link is missing.
pub(super) fn load(root: &Path, id: &str, selection: Selection) -> Result<Files> {
    Snapshot::load(root, id, selection, &Scope::default())?.regular()
}

/// Operator limits on what a static review reads. Never load these from the
/// reviewed repository, which could otherwise hide its own changes.
#[derive(clap::Args, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Scope {
    /// Leave out this repository file or directory. Repeat for more. The report lists each one.
    #[arg(long, value_name = "PATH")]
    exclude: Vec<String>,
    /// Allow 320 MiB per static review snapshot instead of 64 MiB.
    #[arg(long)]
    large_snapshot: bool,
}

impl Scope {
    pub(super) fn is_default(&self) -> bool {
        self.is_whole() && !self.large_snapshot
    }

    /// Whether nothing is left out.
    pub(super) fn is_whole(&self) -> bool {
        self.exclude.is_empty()
    }

    fn limit(&self) -> SnapshotLimit {
        if self.large_snapshot {
            SnapshotLimit::Large
        } else {
            SnapshotLimit::Standard
        }
    }

    pub(super) fn excludes(&self, path: &str) -> bool {
        self.exclude.iter().any(|prefix| covers(prefix, path))
    }

    /// The flags that select this scope again.
    pub(super) fn flags(&self) -> Vec<String> {
        let mut flags: Vec<_> = self
            .exclude
            .iter()
            .flat_map(|path| ["--exclude".to_owned(), path.clone()])
            .collect();
        if self.large_snapshot {
            flags.push("--large-snapshot".into());
        }
        flags
    }

    /// List every supported file left out of either side. An exclusion that
    /// matches nothing is an error, so a typo cannot pass for a smaller review.
    pub(super) fn excluded(
        &self,
        root: &Path,
        base: &str,
        head: Option<&str>,
        selection: Selection,
    ) -> Result<(Vec<Excluded>, BTreeSet<String>)> {
        if self.is_whole() {
            return Ok(Default::default());
        }
        for path in &self.exclude {
            ensure!(
                sources::valid_relative_path(path.strip_suffix('/').unwrap_or(path)),
                "--exclude requires a path relative to the repository root"
            );
        }
        let adapter = WebSyntax::default();
        let unread = |path: &str| included(&adapter, path, selection) && self.excludes(path);
        // Equal entries name the same bytes.
        let committed = |id: &str| -> Result<BTreeMap<String, String>> {
            let mut entries = BTreeMap::new();
            for row in listing(root, &["ls-tree", "-rz", id])?.split_terminator('\0') {
                let (entry, path) = row.split_once('\t').context("invalid source listing")?;
                if unread(path) {
                    entries.insert(path.to_owned(), entry.to_owned());
                }
            }
            Ok(entries)
        };
        let before = committed(base)?;
        // An inventory names one commit twice and has nothing to compare.
        let after = head.filter(|id| *id != base).map(committed).transpose()?;
        let mut paths: BTreeSet<_> = before.keys().cloned().collect();
        paths.extend(after.iter().flat_map(|after| after.keys().cloned()));
        if head.is_none() {
            let args = [
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ];
            let present = listing(root, &args)?;
            let present = present.split_terminator('\0').filter(|path| unread(path));
            paths.extend(present.map(str::to_owned));
        }
        let mut list = Vec::new();
        for path in &self.exclude {
            let files: Vec<_> = paths.iter().filter(|p| covers(path, p)).collect();
            ensure!(
                !files.is_empty(),
                "--exclude {path:?} matches no supported file"
            );
            let changed = after.as_ref().map(|after| {
                let differs = |file: &&&String| before.get(**file) != after.get(**file);
                files.iter().filter(differs).count()
            });
            list.push(Excluded {
                path: path.clone(),
                files: files.len(),
                changed,
            });
        }
        Ok((list, paths))
    }
}

pub(super) fn covers(prefix: &str, path: &str) -> bool {
    path.strip_prefix(prefix.strip_suffix('/').unwrap_or(prefix))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[derive(Clone, Copy)]
enum SnapshotLimit {
    Standard,
    Large,
}

impl SnapshotLimit {
    fn mib(self) -> usize {
        match self {
            Self::Standard => 64,
            Self::Large => 320,
        }
    }

    fn check(self, total: usize) -> Result<()> {
        let mib = self.mib();
        ensure!(
            total <= mib * 1024 * 1024,
            "base snapshot exceeds {mib} MiB"
        );
        Ok(())
    }
}

/// Symbolic links by path, with what each of them names. A review looks where
/// they lead and never reads one as if it were a file.
pub(super) type Links = BTreeMap<String, String>;

/// The files of one commit, with the object that each of them came from.
#[derive(Default, PartialEq)]
pub(super) struct Snapshot {
    pub files: Files,
    pub links: Links,
    /// Object ID and counted size by path.
    objects: BTreeMap<String, (String, usize)>,
}
alchemi_core::heap!(Snapshot {
    files,
    links,
    objects
});

impl From<Files> for Snapshot {
    fn from(files: Files) -> Self {
        Self {
            files,
            ..Default::default()
        }
    }
}

impl Snapshot {
    pub fn load(root: &Path, id: &str, selection: Selection, scope: &Scope) -> Result<Self> {
        let tree = listing(root, &["ls-tree", "-rz", id])?;
        let (blobs, links) = selected(&tree, selection, scope)?;
        let limit = scope.limit();
        let mut read = read_snapshot(root, blobs, FILE, limit, browser::decode, None)?;
        read.links = targets(root, links)?;
        Ok(read)
    }

    pub fn regular(self) -> Result<Files> {
        ensure!(self.links.is_empty(), "expected a regular base source file");
        Ok(self.files)
    }

    /// The same for another commit, but read only the objects this one lacks.
    /// Every limit still counts all files.
    pub fn next(
        &self,
        root: &Path,
        id: &str,
        selection: Selection,
        scope: &Scope,
    ) -> Result<(Tree<'_>, Links)> {
        let tree = listing(root, &["ls-tree", "-rz", id])?;
        let (blobs, links) = selected(&tree, selection, scope)?;
        let kept: BTreeSet<_> = blobs.iter().map(|(path, _)| *path).collect();
        let gone = self
            .files
            .keys()
            .filter(|path| !kept.contains(path.as_str()));
        let mut edits: BTreeMap<_, _> = gone.map(|path| (path.clone(), None)).collect();
        let (limit, decode) = (scope.limit(), browser::decode);
        let read = read_snapshot(root, blobs, FILE, limit, decode, Some(self))?;
        edits.extend(
            read.files
                .into_iter()
                .map(|(path, text)| (path, Some(text))),
        );
        Ok((Tree::edited(&self.files, edits), targets(root, links)?))
    }
}

/// The largest file that a review reads.
const FILE: usize = 2 * 1024 * 1024;

type Blobs<'a> = Vec<(&'a str, &'a str)>;

/// What each link names. That is no source, so it can be in any encoding.
fn targets(root: &Path, links: Blobs) -> Result<Links> {
    if links.is_empty() {
        return Ok(Links::new());
    }
    let text = |bytes: Vec<u8>, _: &str| Ok(String::from_utf8_lossy(&bytes).into_owned());
    read_blobs_with(root, links, FILE, text)
}

/// The path and object of each file in a listing that this review reads, and
/// the same for symbolic links.
fn selected<'a>(
    tree: &'a str,
    selection: Selection,
    scope: &Scope,
) -> Result<(Blobs<'a>, Blobs<'a>)> {
    let adapter = WebSyntax::default();
    let (mut blobs, mut links) = (Vec::new(), Vec::new());
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid base tree")?;
        if !included(&adapter, path, selection) || scope.excludes(path) {
            continue;
        }
        // A submodule is a folder, even one that is called "three.js".
        let Some((mode, oid)) = header.split_once(" blob ") else {
            continue;
        };
        ensure!(sources::valid_relative_path(path), "unsupported base path");
        let count = blobs.len() + links.len();
        ensure!(count < 20000, "review exceeds 20000 base files");
        match mode {
            "100644" | "100755" => blobs.push((path, oid)),
            "120000" => links.push((path, oid)),
            _ => anyhow::bail!("unsupported base entry"),
        }
    }
    Ok((blobs, links))
}

pub(super) struct Policy {
    pub rules: alchemi_compiler::Scanner,
    pub config: alchemi_core::Config,
}

// Read only policy committed at the comparison base. Never consult the proposed
// checkout, its ignore files or its replacement rules when selecting policy.
pub(super) fn policy(root: &Path, id: &str) -> Result<Policy> {
    let mut config = alchemi_core::Config::default();
    let tree = listing(
        root,
        &["ls-tree", "-rz", id, "--", ".alchemi", ".alchemi.toml"],
    )?;
    let mut blobs = vec![];
    for record in tree.split_terminator('\0') {
        let (header, path) = record.split_once('\t').context("invalid policy tree")?;
        ensure!(
            !matches!(path, ".alchemi" | ".alchemi/rules"),
            "expected rule directories in base"
        );
        ensure!(
            !path.starts_with(".alchemi.toml/"),
            "expected regular base configuration"
        );
        if path == ".alchemi.toml" {
            let (mode, oid) = header
                .split_once(" blob ")
                .context("invalid base configuration")?;
            ensure!(
                matches!(mode, "100644" | "100755"),
                "expected regular base configuration"
            );
            let files = read_blobs(root, vec![(path, oid)], 2 * 1024 * 1024)?;
            // Only additive recognition is allowed. Never import rule suppressions.
            config.jest_globals = sources::parse_config(&files[path])
                .map_err(|_| anyhow::anyhow!("invalid base .alchemi.toml"))?
                .jest_globals;
            continue;
        }
        let Some(name) = path.strip_prefix(".alchemi/rules/") else {
            continue;
        };
        let (mode, oid) = header.split_once(" blob ").context("invalid rule entry")?;
        ensure!(
            matches!(mode, "100644" | "100755")
                && !name.contains('/')
                && name.ends_with(".json")
                && blobs.len() < rules::LIMIT,
            "invalid base rule file or count"
        );
        blobs.push((name, oid));
    }
    if blobs.is_empty() {
        return Ok(Policy {
            rules: alchemi_compiler::Scanner::new(&[])?,
            config,
        });
    }
    let files = read_blobs(root, blobs, rules::MAX_BYTES)?;
    let installed = files
        .iter()
        .map(|(name, body)| rules::parse(name.as_ref(), body))
        .collect::<Result<Vec<_>>>()?;
    Ok(Policy {
        rules: alchemi_compiler::Scanner::new(&installed)?,
        config,
    })
}

pub(super) fn read_blobs(root: &Path, blobs: Vec<(&str, &str)>, limit: usize) -> Result<Files> {
    read_blobs_with(root, blobs, limit, browser::decode)
}

pub(super) fn read_blobs_with(
    root: &Path,
    blobs: Vec<(&str, &str)>,
    limit: usize,
    decode: impl Fn(Vec<u8>, &str) -> Result<String>,
) -> Result<Files> {
    Ok(read_snapshot(root, blobs, limit, SnapshotLimit::Standard, decode, None)?.files)
}

fn read_snapshot(
    root: &Path,
    blobs: Vec<(&str, &str)>,
    limit: usize,
    snapshot: SnapshotLimit,
    decode: impl Fn(Vec<u8>, &str) -> Result<String>,
    known: Option<&Snapshot>,
) -> Result<Snapshot> {
    let mut child = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| -> Result<Snapshot> {
        let mut input = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut found = Snapshot::default();
        let mut total = 0;
        for (path, oid) in blobs {
            let same = known.and_then(|known| known.objects.get(path));
            if let Some((_, size)) = same.filter(|(object, _)| object == oid) {
                total += size;
                snapshot.check(total)?;
                continue;
            }
            writeln!(input, "{oid}")?;
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let n = line
                .trim_end()
                .strip_prefix(&format!("{oid} blob "))
                .context("missing base blob")?
                .parse::<usize>()?;
            ensure!(
                n <= limit,
                "cannot read {path:?}: file exceeds {limit} byte limit"
            );
            let mut data = vec![0; n + 1];
            reader.read_exact(&mut data)?;
            ensure!(data.pop() == Some(b'\n'), "invalid Git blob framing");
            let value = decode(data, path).with_context(|| format!("cannot read {path:?}"))?;
            let size = path.len() + value.len().max(n);
            total += size;
            snapshot.check(total)?;
            found.files.insert(path.to_owned(), value);
            found.objects.insert(path.to_owned(), (oid.into(), size));
        }
        Ok(found)
    })();
    let status = child.wait()?;
    let found = result?;
    ensure!(status.success(), "cannot read base blobs");
    Ok(found)
}

pub(super) fn first_parent(root: &Path, good: &str, bad: &str) -> Result<Vec<String>> {
    use alchemi_core::bisect::MAX_DISTANCE;
    // Both endpoints are already resolved to full local object IDs.
    let max = format!("--max-count={}", MAX_DISTANCE + 1);
    let list = listing(root, &["rev-list", "--first-parent", &max, bad, "--"])?;
    let mut history = Vec::new();
    for oid in list.lines() {
        ensure!(
            oid.len() == bad.len() && oid.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid Git history"
        );
        history.push(oid.to_owned());
        if oid == good {
            break;
        }
    }
    ensure!(
        history.len() >= 2 && history[0] == bad && history.last().is_some_and(|id| id == good),
        "good must be a distinct first-parent ancestor within {MAX_DISTANCE} steps of bad"
    );
    history.reverse();
    Ok(history)
}

// Compare every path, including directories (even empty ones), modes and
// gitlinks. Do not rely on diff drivers, rename heuristics or submodule config.
pub(super) fn fix_scope(
    root: &Path,
    original: &str,
    head: &str,
    allowed: BTreeSet<&str>,
) -> Result<usize> {
    let before = listing(root, &["ls-tree", "-rtz", original])?;
    let after = listing(root, &["ls-tree", "-rtz", head])?;
    let mut remaining = after.split_terminator('\0');
    let mut changed = 0;
    for entry in before.split_terminator('\0') {
        let next = remaining.next().context("deletion outside fix scope")?;
        if entry == next {
            continue;
        }
        let (old, name) = entry.split_once('\t').context("invalid Git listing")?;
        let (new, path) = next.split_once('\t').context("invalid Git listing")?;
        let old_kind = old.rsplit_once(' ').context("invalid tree entry")?.0;
        let new_kind = new.rsplit_once(' ').context("invalid tree entry")?.0;
        ensure!(
            name == path && old_kind == new_kind,
            "path or mode change outside fix scope"
        );
        if old_kind != "040000 tree" {
            ensure!(
                matches!(old_kind, "100644 blob" | "100755 blob") && allowed.contains(name),
                "file change outside fix scope"
            );
            changed += 1;
        }
    }
    ensure!(
        remaining.next().is_none() && changed > 0,
        "invalid or empty fix scope"
    );
    Ok(changed)
}

#[test]
fn snapshot_caps_are_inclusive_and_bounded() {
    for (limit, mib) in [(SnapshotLimit::Standard, 64), (SnapshotLimit::Large, 320)] {
        let bytes = mib * 1024 * 1024;
        assert!(limit.check(bytes).is_ok());
        assert!(limit.check(bytes + 1).is_err());
    }
}
