//! Shared graph algorithms over local, in-memory snapshots.
pub mod build;
pub mod imports;
mod python;
pub mod trace;
mod workspace;
mod xcodegen;

use alchemi_core::audit::Impact;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Files = BTreeMap<String, Facts>;
type Edges = BTreeMap<String, Vec<String>>;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    pub symbols: Vec<Site>,
    pub imports: Vec<Import>,
    pub calls: Vec<Call>,
    pub routes: Vec<Route>,
}

#[derive(Serialize, Deserialize)]
pub struct Site {
    #[serde(
        default,
        rename = "swiftModule",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub swift_module: bool,
    pub name: String,
    pub line: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Import {
    pub name: String,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Call {
    pub name: String,
    pub line: usize,
    pub direct: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Target {
    pub file: String,
    pub line: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Route {
    pub method: String,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
}

impl Facts {
    pub fn dependencies(&self) -> BTreeSet<&str> {
        self.imports
            .iter()
            .filter_map(|i| i.target.as_deref())
            .chain(
                self.calls
                    .iter()
                    .filter_map(|c| c.target.as_ref().map(|t| t.file.as_str())),
            )
            .collect()
    }
    pub fn len(&self) -> usize {
        self.symbols.len() + self.calls.len() + self.imports.len() + self.routes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

// Resolve again against *all* current paths even when the importing file was reused.
// A target is a candidate only. Do not select among overloaded or ambiguous definitions.
pub fn link(files: &mut Files) -> Result<(), &'static str> {
    link_with_build(files, &build::Build::default())
}

pub fn link_with_build(files: &mut Files, build: &build::Build) -> Result<(), &'static str> {
    let paths = files
        .keys()
        .filter(|p| !build::metadata(p))
        .cloned()
        .collect();
    type Names = BTreeMap<String, Option<Target>>;
    let mut defs = BTreeMap::<String, Names>::new();
    let mut targets = BTreeMap::<usize, Names>::new();
    let mut swift_bytes = 64 * 1024 * 1024usize;
    for (file, facts) in files.iter() {
        let owners = build.swift.owners(file);
        let scope = if file.ends_with(".swift") && owners.is_empty() {
            directory(file)
        } else {
            file
        };
        for site in &facts.symbols {
            for owner in owners {
                swift_bytes = swift_bytes
                    .checked_sub(file.len() + site.name.len() + 128)
                    .ok_or("too many XcodeGen symbol candidates")?;
                targets
                    .entry(*owner)
                    .or_default()
                    .entry(site.name.clone())
                    .and_modify(|v| *v = None)
                    .or_insert_with(|| {
                        site.swift_module.then(|| Target {
                            file: file.clone(),
                            line: site.line,
                        })
                    });
            }
            defs.entry(scope.to_owned())
                .or_default()
                .entry(site.name.clone())
                .and_modify(|v| *v = None)
                .or_insert_with(|| {
                    Some(Target {
                        file: file.clone(),
                        line: site.line,
                    })
                });
        }
    }
    let mut budget = 5_000_000usize;
    for (file, facts) in files {
        let swift = file.ends_with(".swift");
        for i in &mut facts.imports {
            i.target = if swift {
                None
            } else {
                build.resolve(file, &i.name, &paths)
            };
        }
        let modules: BTreeSet<_> = facts
            .imports
            .iter()
            // A file loader or search path does not establish a bare function binding.
            .filter(|i| !file.ends_with(".py") || !i.name.contains(':'))
            .filter_map(|i| i.target.as_ref())
            .collect();
        let owners = build.swift.owners(file);
        for call in &mut facts.calls {
            call.target = None;
            if !call.direct {
                continue;
            }
            let scope = if swift && owners.is_empty() {
                directory(file)
            } else {
                file.as_str()
            };
            if let Some(local) = defs.get(scope).and_then(|names| names.get(&call.name)) {
                call.target = local.clone();
                continue;
            }
            // A shared source may be called in several bundles, but cannot
            // bridge their distinct sets of definitions in a single graph.
            if let [owner] = owners {
                call.target = targets
                    .get(owner)
                    .and_then(|names| names.get(&call.name))
                    .cloned()
                    .flatten();
                continue;
            }
            budget = budget
                .checked_sub(modules.len())
                .ok_or("too many candidate call edges")?;
            let mut candidates = modules
                .iter()
                .filter_map(|module| defs.get(*module).and_then(|names| names.get(&call.name)));
            if let Some(Some(target)) = candidates.next()
                && candidates.next().is_none()
            {
                call.target = Some(target.clone());
            }
        }
    }
    Ok(())
}

fn reverse(files: &Files) -> Edges {
    let mut result = Edges::new();
    for (file, facts) in files {
        for target in facts.dependencies() {
            if target != file {
                result
                    .entry(target.to_owned())
                    .or_default()
                    .push(file.clone());
            }
        }
    }
    result
}

pub fn impact(files: &Files, mut updated: BTreeSet<String>, changed: BTreeSet<String>) -> Impact {
    // Relinking after a deletion or a newly ambiguous definition can change a
    // caller without changing its source. Propagate from those sites too.
    updated.extend(changed.iter().cloned());
    let affected = imports::reach(&reverse(files), updated.into_iter().collect());
    let mut result = Impact::default();
    for path in affected {
        if files.contains_key(&path) {
            if imports::test_candidate(&path) || path.ends_with("Tests.swift") {
                result.tests.push(path);
            } else if !changed.contains(&path) {
                result.dependents.push(path);
            }
        }
    }
    result.changed = changed.into_iter().collect();
    result
}
