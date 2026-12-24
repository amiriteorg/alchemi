//! Names in scripts that are no path, such as `@/lib/price` or `@shop/price`.
//! The settings of a project say where they lead, and so do its packages.
use super::Build;
use crate::{imports, workspace::Found};
use std::collections::BTreeSet;

type Known = BTreeSet<String>;

/// What the project itself says about a name.
pub struct Lead {
    /// `None` if nothing is there or if nobody can tell which file counts.
    pub target: Option<String>,
    /// Does it come from a package and not from the settings around the file?
    pub package: bool,
    /// Does the name stand for one file that others may use? If not, it is
    /// only another way to write a path.
    pub offered: bool,
}

/// Only people write these. A build can write any other file.
fn source(path: &str) -> bool {
    let end = path.rsplit_once('.').map(|(_, end)| end);
    matches!(end, Some("ts" | "tsx" | "mts" | "cts")) && !imports::declaration(path)
}

impl Build {
    /// Where a name leads that is no path. `None` if the project doesn't say
    /// that it has the module.
    pub fn lead(&self, file: &str, name: &str, known: &Known) -> Option<Lead> {
        let mut lead = self.local(file, name, known)?;
        lead.target = lead.target.and_then(|path| self.end(path, known));
        Some(lead)
    }

    pub(super) fn local(&self, file: &str, name: &str, known: &Known) -> Option<Lead> {
        let places = self.projects.places(file, name);
        let mut found = places.paths.iter().filter_map(|path| self.at(path, known));
        if let Some(target) = found.next() {
            return Some(Lead {
                target: Some(target),
                package: false,
                offered: places.offered || self.workspace.offers(name),
            });
        }
        if let Some(package) = self.workspace.find(file, name) {
            return Some(Lead {
                target: self.unique(&package, known),
                package: !name.starts_with('#'),
                offered: package.offered(),
            });
        }
        let own =
            places.listed || !places.paths.is_empty() && !self.workspace.elsewhere(file, name);
        own.then_some(Lead {
            target: None,
            package: false,
            offered: places.offered,
        })
    }

    /// Has a name that is no path certainly lost the file that it led to? No
    /// other file that exists may count for it, even one that nobody read.
    pub fn gone(&self, file: &str, name: &str, old: &str, files: [&Known; 2]) -> bool {
        let places = self.projects.places(file, name);
        let package = self.workspace.find(file, name);
        let open = match &package {
            Some(Found::Files { open, .. }) => *open,
            Some(_) => false,
            None => self.workspace.elsewhere(file, name),
        };
        let open = open || places.open;
        let leads = |known: &Known| {
            let mut at = places.paths.iter().map(|path| self.at(path, known));
            let has = |package| !self.sources(package, known).is_empty();
            at.any(|path| path.is_some()) || package.as_ref().is_some_and(has)
        };
        let index = |known: &Known| {
            matches!(&package, Some(Found::Entry { folder, .. })
                if imports::index(folder, ".", known).is_some())
        };
        if open || files.iter().any(|known| leads(known) || index(known)) {
            return false;
        }
        let old = Known::from([old.to_owned()]);
        if leads(&old) {
            return true;
        }
        let nobody = |paths: &[String]| paths.iter().all(|path| source(path));
        if places.listed && !nobody(&places.paths) {
            return false;
        }
        match &package {
            None => places.listed && !places.paths.is_empty(),
            // It has no such name, or it says itself which source that is.
            Some(Found::Files { paths, .. }) => {
                paths.is_empty() || paths.iter().any(|path| source(path))
            }
            Some(Found::Entry { files: [], .. }) => index(&old),
            Some(Found::Entry { files, .. }) => nobody(files),
            Some(Found::Inside(path)) => source(path),
        }
    }

    /// The module at a path of the project.
    fn at(&self, path: &str, known: &Known) -> Option<String> {
        self.module("", &format!("./{path}"), known)
    }

    /// The sources of what a package has. A declaration only tells what is in
    /// the code next to it.
    fn sources(&self, package: &Found, known: &Known) -> Known {
        let written = |path: &str| self.projects.source(path, known);
        let file = |path: &String| match imports::declaration(path) {
            true => written(path),
            false => imports::module("", path, known).or_else(|| written(path)),
        };
        let entry = |path: String| match imports::declaration(&path) {
            true => written(&path),
            false => self.at(&path, known),
        };
        match package {
            Found::Files { paths, .. } => paths.iter().filter_map(file).collect(),
            Found::Entry { folder, files } => {
                let paths = files.iter().map(|file| format!("{folder}{file}"));
                paths.filter_map(entry).collect()
            }
            Found::Inside(path) => self.at(path, known).into_iter().collect(),
        }
    }

    /// The source of what a package has, if it can only be one.
    fn unique(&self, package: &Found, known: &Known) -> Option<String> {
        let mut sources = self.sources(package, known);
        if sources.is_empty()
            && let Found::Entry { folder, .. } = package
        {
            // Without any of the files that it names, Node takes the index.
            return imports::index(folder, ".", known);
        }
        let first = sources.pop_first();
        first.filter(|_| sources.is_empty())
    }
}

#[cfg(test)]
mod tests;
