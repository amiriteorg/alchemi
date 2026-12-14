//! One deterministic shortest path per candidate, independent of stored indexes.
use crate::{Files, imports};
use alchemi_core::trace::{Assignment, Kind, PlannedTest, Step, TestPath};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, VecDeque},
};

pub fn candidate(file: &str) -> bool {
    imports::test_candidate(file) || file.ends_with("Tests.swift")
}

/// Keep subprocess hints outside Facts. The argument directory must supply
/// the target itself, with no ambiguity from other known search roots.
pub fn embedded_target(
    build: &crate::build::Build,
    known: &BTreeSet<String>,
    test: &str,
    directory: &str,
    module: &str,
) -> Option<String> {
    let dir = imports::relative(test, directory)?;
    let target = build.resolve(test, &format!("root:{directory}:{module}"), known)?;
    let path = module.replace('.', "/");
    let stem = if dir.is_empty() {
        path
    } else {
        format!("{dir}/{path}")
    };
    matches!(target.strip_prefix(&stem), Some(".py" | "/__init__.py")).then_some(target)
}

fn edges(files: &Files, by_target: bool) -> BTreeMap<&str, Vec<Step<'_>>> {
    let mut edges = BTreeMap::<&str, Vec<Step<'_>>>::new();
    for (file, facts) in files {
        if imports::declaration(file) {
            continue;
        }
        for site in &facts.imports {
            let Some(target) = site.target.as_deref() else {
                continue;
            };
            let kind = if file.ends_with(".rs") {
                Kind::RustDependency
            } else if file.ends_with(".py") {
                if site.name.starts_with("file:") {
                    Kind::FileLoad
                } else {
                    Kind::Import
                }
            } else if site.name.starts_with('.') {
                Kind::Import
            } else {
                Kind::WorkspaceImport
            };
            edges
                .entry(if by_target { target } else { file })
                .or_default()
                .push(Step {
                    file,
                    line: site.line,
                    kind,
                    target,
                });
        }
        // Swift sources in one compilation unit can call each other without imports.
        if file.ends_with(".swift") {
            for call in &facts.calls {
                if let Some(target) = &call.target {
                    edges
                        .entry(if by_target { &target.file } else { file })
                        .or_default()
                        .push(Step {
                            file,
                            line: call.line,
                            kind: Kind::SwiftCall,
                            target: &target.file,
                        });
                }
            }
        }
    }
    edges
}

pub const LIMIT: usize = 50;

pub fn paths<'a>(
    files: &'a Files,
    focus: &'a str,
    test: Option<&str>,
) -> Result<(usize, Vec<TestPath<'a>>), &'static str> {
    let edges = edges(files, true);
    // Keep only the next step toward the focus. Shared suffixes and cycles
    // cost at most one entry per file, even when many tests reach the file.
    let mut queue = VecDeque::from([focus]);
    let mut next = BTreeMap::new();
    let mut found = Vec::new();
    let mut total = 0;
    while let Some(target) = queue.pop_front() {
        for &step in edges.get(target).into_iter().flatten() {
            if step.file == focus || next.contains_key(step.file) {
                continue;
            }
            next.insert(step.file, step);
            queue.push_back(step.file);
            if !candidate(step.file) || test.is_some_and(|t| t != step.file) {
                continue;
            }
            total += 1;
            if found.len() >= LIMIT {
                continue;
            }
            let mut file = step.file;
            let mut steps = Vec::new();
            while let Some(&edge) = next.get(file) {
                if steps.len() >= 256 {
                    return Err("test path exceeds 256 steps");
                }
                steps.push(edge);
                file = edge.target;
            }
            found.push(TestPath {
                test: step.file,
                steps,
            });
        }
    }
    Ok((total, found))
}

pub struct Selection<'a> {
    pub tests: Vec<PlannedTest<'a>>,
    pub unlinked: Vec<&'a str>,
}

/// One forward breadth-first walk from all tests. The first predecessor
/// fixes a shortest path even when multiple tests share a cyclic subgraph.
pub fn plan<'a>(
    files: &'a Files,
    focus: &BTreeSet<&'a str>,
) -> Result<Selection<'a>, &'static str> {
    let outgoing = edges(files, false);
    let mut seeds: Vec<_> = files
        .keys()
        .map(String::as_str)
        .filter(|f| candidate(f))
        .collect();
    // Break equal-distance ties in favor of a requested test, then a test
    // importing more of the requested sources. Count duplicate sites once.
    seeds.sort_by_cached_key(|&file| {
        let hits = outgoing
            .get(file)
            .into_iter()
            .flatten()
            .map(|s| s.target)
            .filter(|f| focus.contains(f) && !candidate(f))
            .collect::<BTreeSet<_>>()
            .len();
        (!focus.contains(file), Reverse(hits), file)
    });
    let mut queue = VecDeque::from(seeds);
    let mut previous = BTreeMap::new();
    while let Some(file) = queue.pop_front() {
        for &step in outgoing.get(file).into_iter().flatten() {
            if candidate(step.target) || previous.contains_key(step.target) {
                continue;
            }
            previous.insert(step.target, step);
            queue.push_back(step.target);
        }
    }
    let mut groups = BTreeMap::<&str, Vec<Assignment>>::new();
    let mut unlinked = Vec::new();
    for &source in focus {
        if candidate(source) {
            groups.entry(source).or_default();
            continue;
        }
        let mut steps = Vec::new();
        let mut file = source;
        while let Some(&step) = previous.get(file) {
            if steps.len() >= 256 {
                return Err("test path exceeds 256 steps");
            }
            steps.push(step);
            file = step.file;
        }
        if steps.is_empty() {
            unlinked.push(source);
            continue;
        }
        steps.reverse();
        groups.entry(file).or_default().push(Assignment {
            focus: source,
            steps,
        });
    }
    let mut tests: Vec<_> = groups
        .into_iter()
        .map(|(test, paths)| PlannedTest {
            test,
            requested: focus.contains(test),
            paths,
        })
        .collect();
    tests.sort_by_key(|t| Reverse(t.paths.len()));
    Ok(Selection { tests, unlinked })
}
