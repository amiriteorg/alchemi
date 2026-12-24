//! The packages of the project itself, by what their manifests say. Nothing
//! here looks at installed packages or asks a registry.
use crate::{
    imports::{TARGETS, entry, every_file, folders, join, place},
    yaml,
};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::Value;
use std::collections::BTreeMap;

type Files = BTreeMap<String, String>;
/// The files that a package has for each name, under any condition. A name
/// without any is closed.
type Table = BTreeMap<String, Vec<String>>;

/// Where a manifest takes a package from.
#[derive(Clone, PartialEq)]
enum Source {
    Workspace,
    /// This folder of the project.
    Folder(String),
    /// Whoever uses this package brings it.
    Peer,
    /// A registry, another name or more than one of all these.
    Elsewhere,
}

impl alchemi_core::heap::Heap for Source {
    fn heap(&self) -> usize {
        match self {
            Self::Folder(path) => path.heap(),
            _ => 0,
        }
    }
}

struct Manifest {
    name: Option<String>,
    takes: BTreeMap<String, Source>,
    exports: Option<Table>,
    /// Old packages can offer a whole folder without a star.
    folders: bool,
    imports: Table,
    /// What stands for a package without `exports`.
    entries: Vec<String>,
    /// The folders of the workspaces that have this package, the nearest first.
    workspaces: Vec<String>,
}
alchemi_core::heap!(Manifest {
    name,
    takes,
    exports,
    folders,
    imports,
    entries,
    workspaces
});

struct Members {
    /// These are by name as well.
    folders: BTreeMap<String, Option<String>>,
    /// Is this all of them?
    whole: bool,
}
alchemi_core::heap!(Members { folders, whole });

#[derive(Default)]
pub(super) struct Workspace {
    /// By folder. A package ends at a manifest that can't be read as well.
    manifests: BTreeMap<String, Option<Manifest>>,
    /// The packages of each workspace, by its folder.
    members: BTreeMap<String, Members>,
    /// The folder of each package. Two with one name leave it open which counts.
    names: BTreeMap<String, Option<String>>,
}
alchemi_core::heap!(Workspace {
    manifests,
    members,
    names
});

/// Where a package of the project has what a name asks for.
pub(super) enum Found<'a> {
    /// In these files and no others. All of them count.
    Files {
        paths: Vec<String>,
        /// Nobody can tell if these are all.
        open: bool,
        /// Does the name stand for one file and not only for a path below a
        /// folder?
        offered: bool,
    },
    /// The package as a whole, which names these files for that.
    Entry {
        folder: &'a str,
        files: &'a [String],
    },
    /// At a path in a package that doesn't say what it offers.
    Inside(String),
}

fn segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn package_name(name: &str) -> bool {
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, package)| segment(scope) && segment(package)),
            None => segment(name),
        }
}

/// The package that a name starts with, and the path in it if there is one.
fn split(name: &str) -> Option<(&str, Option<&str>)> {
    let mut ends = name.match_indices('/').map(|(n, _)| n);
    let end = ends.nth(usize::from(name.starts_with('@')));
    let (package, path) = match end {
        Some(n) => (&name[..n], Some(&name[n + 1..])),
        None => (name, None),
    };
    package_name(package).then_some((package, path))
}

/// Is this a plain path to something in the folder of a package?
fn inside(path: &str) -> bool {
    let plain = |part| !matches!(part, "" | "." | ".." | "node_modules");
    path.len() <= 2048 && !path.contains(['\\', ':', '*']) && path.split('/').all(plain)
}

/// Every file that a target can mean. Which conditions apply depends on who
/// runs the code. One more than the limit tells that there are too many.
fn targets(value: &Value) -> Vec<String> {
    let mut all = vec![];
    let mut rest = vec![value];
    while let Some(value) = rest.pop() {
        match value {
            Value::String(path) if all.len() <= TARGETS && !all.contains(path) => {
                all.push(path.clone());
            }
            Value::Array(list) => rest.extend(list),
            Value::Object(map) => rest.extend(map.values()),
            _ => {}
        }
    }
    all
}

/// The table of `exports` or `imports`. Without paths in it, it is about the
/// package as a whole.
fn table(value: &Value) -> Table {
    let paths = value.as_object().filter(|map| {
        let mut keys = map.keys();
        keys.any(|key| key.starts_with(['.', '#']))
    });
    let Some(paths) = paths else {
        return Table::from([(".".to_owned(), targets(value))]);
    };
    let paths = paths.iter();
    paths.map(|(path, v)| (path.clone(), targets(v))).collect()
}

/// Read what a manifest in this folder says about one dependency.
fn local(folder: &str, range: &Value) -> Option<Source> {
    let (kind, rest) = range.as_str()?.split_once(':')?;
    match kind {
        // Another name or a path can follow as well.
        "workspace" if !rest.is_empty() && !rest.contains(['@', '/']) => Some(Source::Workspace),
        "link" | "file" | "portal" => {
            let path = place(folder, rest)?;
            Some(Source::Folder(join(&path, "")))
        }
        _ => None,
    }
}

fn takes(folder: &str, data: &Value) -> BTreeMap<String, Source> {
    let mut takes = BTreeMap::new();
    let entries = |section: &str| data[section].as_object().into_iter().flatten();
    for section in ["dependencies", "devDependencies", "optionalDependencies"] {
        for (name, range) in entries(section) {
            let source = local(folder, range).unwrap_or(Source::Elsewhere);
            let old = takes.entry(name.clone()).or_insert(source.clone());
            if *old != source {
                *old = Source::Elsewhere;
            }
        }
    }
    for (name, range) in entries("peerDependencies") {
        let source = local(folder, range).unwrap_or(Source::Peer);
        takes.entry(name.clone()).or_insert(source);
    }
    takes
}

impl Manifest {
    fn new(folder: &str, data: &Value) -> Self {
        let entry = |key: &str| {
            let path = data[key].as_str()?;
            let path = path.strip_prefix("./").unwrap_or(path);
            inside(path.trim_end_matches('/')).then(|| path.to_owned())
        };
        let entries = ["main", "module", "types", "typings"].into_iter();
        let present = |key: &str| Some(&data[key]).filter(|value| !value.is_null());
        let exports = present("exports").map(table);
        let mut names = exports.iter().flat_map(Table::keys);
        Self {
            name: data["name"].as_str().map(str::to_owned),
            takes: takes(folder, data),
            folders: names.any(|name| name.ends_with('/')),
            exports,
            imports: present("imports").map(table).unwrap_or_default(),
            entries: entries.filter_map(entry).collect(),
            workspaces: vec![],
        }
    }
}

/// The folders that a workspace lists.
struct Patterns {
    plain: GlobSet,
    /// A star does not lead into a hidden folder.
    hidden: GlobSet,
    except: GlobSet,
    /// Could all of them be read?
    whole: bool,
}

impl Patterns {
    /// `None` if folders that the workspace leaves out would pass for its own.
    fn new(patterns: &[&str], pnpm: bool) -> Option<Self> {
        let mut sets = [(); 3].map(|()| GlobSetBuilder::new());
        let (mut whole, mut excepts) = (true, false);
        for pattern in patterns {
            let except = pattern.strip_prefix('!');
            // Only in pnpm an exception surely counts for the patterns after it.
            whole &= pnpm || except.is_some() || !excepts;
            excepts |= except.is_some();
            let parts = except.unwrap_or(pattern).split('/');
            let parts: Vec<_> = parts.filter(|part| !matches!(*part, "" | ".")).collect();
            let hidden = parts.iter().any(|part| part.starts_with('.'));
            let path = parts.join("/");
            let glob = GlobBuilder::new(&format!("{path}/package.json"))
                .literal_separator(true)
                .build();
            // Some tools know more kinds of patterns than this.
            let known = !path.contains(['(', '|']) && !parts.contains(&"..");
            match glob.ok().filter(|_| known) {
                Some(glob) if except.is_some() => sets[2].add(glob),
                Some(glob) => sets[usize::from(hidden)].add(glob),
                None if except.is_some() => return None,
                None => {
                    whole = false;
                    continue;
                }
            };
        }
        let [plain, hidden, except] = sets.map(|set| set.build().ok());
        Some(Self {
            plain: plain?,
            hidden: hidden?,
            except: except?,
            whole,
        })
    }

    fn have(&self, manifest: &str) -> bool {
        let hidden = manifest.split('/').any(|part| part.starts_with('.'));
        (!hidden && self.plain.is_match(manifest) || self.hidden.is_match(manifest))
            && !self.except.is_match(manifest)
            && !manifest.split('/').any(|part| part == "node_modules")
    }
}

/// The lists of folders in the files that make a folder a workspace. `None`
/// for one that can't be read.
#[derive(Default)]
struct Lists(BTreeMap<String, Option<Vec<Patterns>>>);

impl Lists {
    fn add(&mut self, folder: &str, patterns: Option<Vec<&str>>, pnpm: bool, budget: &mut usize) {
        let list = patterns.and_then(|patterns| {
            let size = patterns.iter().map(|pattern| pattern.len() + 16).sum();
            *budget = budget.checked_sub(size)?;
            Patterns::new(&patterns, pnpm)
        });
        let all = self.0.entry(folder.to_owned()).or_insert(Some(vec![]));
        *all = all.take().zip(list).map(|(mut all, list)| {
            all.push(list);
            all
        });
    }
}

impl Workspace {
    pub fn read(files: &Files) -> Self {
        let mut workspace = Self::default();
        let lists = workspace.manifests(files);
        workspace.join(&lists, 200_000);
        workspace
    }

    /// Read all manifests and the lists of folders in them.
    fn manifests(&mut self, files: &Files) -> Lists {
        let mut lists = Lists::default();
        // Patterns are costly to compile.
        let mut budget = 64 * 1024;
        for (path, text) in files {
            let folder = folders(path).next().unwrap_or_default();
            match &path[folder.len()..] {
                "package.json" => {
                    let data = serde_json::from_str::<Value>(text).ok();
                    let data = data.filter(Value::is_object);
                    if let Some(data) = &data {
                        let list = &data["workspaces"];
                        let list = list.as_array().or_else(|| list["packages"].as_array());
                        if let Some(list) = list {
                            let list = list.iter().filter_map(Value::as_str).collect();
                            lists.add(folder, Some(list), false, &mut budget);
                        }
                    }
                    let manifest = data.as_ref().map(|data| Manifest::new(folder, data));
                    if let Some(name) = manifest.as_ref().and_then(|m| m.name.as_ref()) {
                        add(&mut self.names, name, folder);
                    }
                    self.manifests.insert(folder.to_owned(), manifest);
                }
                "pnpm-workspace.yaml" => {
                    let data = yaml::read(text);
                    let list = data.as_ref().map(|data| {
                        let list = data.get("packages").and_then(yaml::Value::list);
                        let list = list.unwrap_or_default().iter();
                        list.filter_map(yaml::Value::text).collect()
                    });
                    lists.add(folder, list, true, &mut budget);
                }
                _ => {}
            }
        }
        lists
    }

    /// Find the workspaces of each package.
    fn join(&mut self, lists: &Lists, mut budget: usize) {
        for (folder, manifest) in &mut self.manifests {
            for root in folders(folder) {
                let Some(patterns) = lists.0.get(root) else {
                    continue;
                };
                let Some(rest) = budget.checked_sub(1) else {
                    self.members.values_mut().for_each(|m| m.whole = false);
                    return;
                };
                budget = rest;
                // It could be one of those in a list that can't be read.
                let path = format!("{}package.json", &folder[root.len()..]);
                let lists = |lists: &Vec<Patterns>| lists.iter().any(|list| list.have(&path));
                if root != folder && !patterns.as_ref().is_none_or(lists) {
                    continue;
                }
                let members = self.members.entry(root.to_owned());
                let members = members.or_insert_with(|| {
                    let whole = |lists: &Vec<Patterns>| lists.iter().all(|list| list.whole);
                    Members {
                        folders: BTreeMap::new(),
                        whole: patterns.as_ref().is_some_and(whole),
                    }
                });
                let Some(manifest) = manifest else {
                    // Nobody knows the name of this package.
                    members.whole = false;
                    continue;
                };
                manifest.workspaces.push(root.to_owned());
                if patterns.is_some()
                    && let Some(name) = &manifest.name
                {
                    add(&mut members.folders, name, folder);
                }
            }
        }
    }

    /// The manifests that count for a file, the nearest first.
    fn around(&self, file: &str) -> impl Iterator<Item = (&str, &Option<Manifest>)> {
        folders(file).filter_map(|folder| {
            let (folder, manifest) = self.manifests.get_key_value(folder)?;
            Some((folder.as_str(), manifest))
        })
    }

    /// Where the project has what a name asks for that is no path. `None` if
    /// its packages don't say that they have it.
    pub fn find(&self, file: &str, name: &str) -> Option<Found<'_>> {
        let mut around = self.around(file).peekable();
        if name.starts_with('#') {
            let (folder, manifest) = around.next()?;
            let (targets, star) = entry(&manifest.as_ref()?.imports, name, 1)?;
            return Some(files(folder, targets, star));
        }
        let (package, path) = split(name)?;
        // A package can use its own exports by name.
        if let Some((folder, Some(manifest))) = around.peek()
            && manifest.exports.is_some()
            && manifest.name.as_deref() == Some(package)
        {
            return Some(self.offer(folder, path));
        }
        for (_, manifest) in around {
            let manifest = manifest.as_ref()?;
            match manifest.takes.get(package) {
                Some(Source::Workspace) => {
                    let members = manifest.workspaces.iter();
                    let members: Vec<_> = members.filter_map(|w| self.members.get(w)).collect();
                    let mut folders = members.iter().filter_map(|m| m.folders.get(package));
                    return Some(match folders.next() {
                        Some(Some(folder)) => self.offer(folder, path),
                        // Installing this fails.
                        None if !members.is_empty() && members.iter().all(|m| m.whole) => {
                            nothing(false)
                        }
                        _ => nothing(true),
                    });
                }
                Some(Source::Folder(folder)) => return Some(self.offer(folder, path)),
                Some(Source::Elsewhere) => return None,
                Some(Source::Peer) | None => {}
            }
        }
        None
    }

    fn offer(&self, folder: &str, path: Option<&str>) -> Found<'_> {
        let Some((folder, Some(manifest))) = self.manifests.get_key_value(folder) else {
            return nothing(true);
        };
        if let Some(exports) = &manifest.exports {
            let key = path.map_or_else(|| ".".to_owned(), |path| format!("./{path}"));
            return match entry(exports, &key, 1) {
                Some((targets, star)) => files(folder, targets, star),
                None => nothing(manifest.folders),
            };
        }
        match path {
            None => Found::Entry {
                folder,
                files: &manifest.entries,
            },
            Some(path) if inside(path) => Found::Inside(format!("{folder}{path}")),
            Some(_) => nothing(true),
        }
    }

    /// Does a manifest around a file take the package of this name from
    /// somewhere else?
    pub fn elsewhere(&self, file: &str, name: &str) -> bool {
        let Some((package, _)) = split(name) else {
            return false;
        };
        let mut around = self.around(file).filter_map(|(_, m)| m.as_ref());
        around.any(|manifest| {
            let source = manifest.takes.get(package);
            matches!(source, Some(Source::Peer | Source::Elsewhere))
        })
    }

    /// Would a package of the project offer this name to whoever uses it?
    pub fn offers(&self, name: &str) -> bool {
        let found = split(name).and_then(|(package, path)| {
            let folder = self.names.get(package)?.as_ref();
            Some(folder.map(|folder| self.offer(folder, path)))
        });
        match found {
            Some(Some(found)) => found.offered(),
            // It is one of several packages with this name.
            found => found.is_some(),
        }
    }
}

impl Found<'_> {
    /// Does a manifest name this very thing? Everything else is only a path.
    pub fn offered(&self) -> bool {
        match self {
            Self::Files { offered, .. } => *offered,
            Self::Entry { .. } => true,
            Self::Inside(_) => false,
        }
    }
}

fn add(folders: &mut BTreeMap<String, Option<String>>, name: &str, folder: &str) {
    let entry = folders.entry(name.to_owned());
    let entry = entry.and_modify(|folder| *folder = None);
    entry.or_insert_with(|| Some(folder.to_owned()));
}

/// The files of a package that its targets name.
fn files(folder: &str, targets: &[String], star: Option<&str>) -> Found<'static> {
    let own = |target: &String| {
        let path = target.strip_prefix("./")?;
        let path = match star {
            Some(star) => &path.replacen('*', star, 4),
            None => path,
        };
        inside(path).then(|| format!("{folder}{path}"))
    };
    let whole = targets.len() <= TARGETS;
    let paths = targets.iter().filter(|_| whole).filter_map(own);
    Found::Files {
        paths: paths.collect(),
        // Another package can have it as well.
        open: !whole || targets.iter().any(|target| !target.starts_with('.')),
        offered: !targets.is_empty()
            && (star.is_none() || !targets.iter().any(|target| every_file(target))),
    }
}

/// No file that anybody could name.
fn nothing(open: bool) -> Found<'static> {
    Found::Files {
        paths: vec![],
        open,
        offered: open,
    }
}

#[cfg(test)]
mod tests;
