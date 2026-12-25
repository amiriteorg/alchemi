//! Which Rust files Cargo compiles into what, and under which conditions.
//! Only the manifests and the sources of one snapshot count. Nothing here
//! runs Cargo or reads a package from a registry.
mod builds;
mod doubts;
mod features;
mod links;
mod manifest;
mod missing;
mod targets;
mod when;

pub use doubts::{Doubt, Rule};
pub use targets::Crates;
pub use when::When;

use std::cell::Cell;

/// What one file shows about its crate.
#[derive(Default)]
pub struct Source {
    /// The whole file first, and then each part with a condition of its own.
    pub scopes: Vec<Scope>,
    /// The file itself first, and then each `mod name { .. }`.
    pub inline: Vec<Module>,
    /// Each `mod name;`, with the code in another file.
    pub modules: Vec<Module>,
    /// The features that conditions ask for.
    pub features: Vec<Named>,
    /// Paths that start with what can only be another crate.
    pub crates: Vec<Named>,
    /// Names of its modules that some builds do not have.
    pub declared: Vec<Declared>,
    /// Macros that other crates can use.
    pub exported: Vec<Declared>,
    /// Scopes in which a build ends with an error on purpose.
    pub refused: Vec<usize>,
    /// It can turn on features that no manifest declares.
    pub script: bool,
    /// It ends for a reason that has to do with features.
    pub strict: bool,
    pub doubts: Vec<Doubt>,
}
alchemi_core::heap!(Source {
    scopes,
    inline,
    modules,
    features,
    crates,
    declared,
    exported,
    refused,
    script,
    strict,
    doubts
});

pub struct Scope {
    pub parent: usize,
    /// `None` if nobody can tell.
    pub when: Option<When>,
}
alchemi_core::heap!(Scope { parent, when });

#[derive(Default)]
pub struct Module {
    pub name: String,
    /// The module of this file that it is in.
    pub within: usize,
    /// From its `path` attribute, and `?` if nobody can tell.
    pub path: Option<String>,
    pub scope: usize,
}
alchemi_core::heap!(Module {
    name,
    within,
    path,
    scope
});

pub struct Named {
    pub name: String,
    pub line: usize,
    pub scope: usize,
}
alchemi_core::heap!(Named { name, line, scope });

/// An item, or something else that brings a name into a module.
pub struct Declared {
    /// Empty if nobody can tell the name.
    pub name: String,
    /// The module of this file that it is in.
    pub within: usize,
    pub scope: usize,
}
alchemi_core::heap!(Declared {
    name,
    within,
    scope
});

/// Deeper than any known project.
const DEPTH: usize = 64;

impl Source {
    /// Whether a feature can decide if a build has the code in a scope.
    pub fn gated(&self, mut scope: usize) -> bool {
        for _ in 0..DEPTH {
            let Some(one) = self.scopes.get(scope).filter(|_| scope > 0) else {
                return false;
            };
            let when = one.when.as_ref();
            if when.is_some_and(|when| !when.features().is_empty()) {
                return true;
            }
            scope = one.parent;
        }
        true
    }

    /// Where a module has its code, such as "a/b" for `mod a { mod b; }`, and
    /// whether that is below the folder with the name of this file.
    fn path<'a>(&'a self, mut module: &'a Module) -> Option<(String, bool)> {
        let part = |one: &Module| one.path.clone().unwrap_or_else(|| one.name.clone());
        let mut path = part(module);
        for _ in 0..DEPTH {
            if module.within == 0 {
                return Some((path, module.path.is_none()));
            }
            module = self.inline.get(module.within)?;
            path = format!("{}/{path}", part(module));
        }
        None
    }
}

fn folder(file: &str) -> &str {
    file.rfind('/').map_or("", |at| &file[..=at])
}

/// How much work a review may still put into the packages of a project. No
/// real one needs a hundredth of it. What comes later is not judged.
struct Work(Cell<usize>);

impl Work {
    const ALL: usize = 100_000_000;

    /// Whether there is enough left for so many steps.
    fn on(&self, steps: usize) -> bool {
        let left = self.0.get();
        self.0.set(left.saturating_sub(steps));
        left >= steps
    }
}
