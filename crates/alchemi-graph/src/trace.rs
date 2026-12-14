//! One deterministic shortest path per candidate, independent of stored indexes.
use crate::{Files, imports};
use alchemi_core::trace::{Kind, Step, TestPath};
use std::collections::{BTreeMap, VecDeque};

pub fn candidate(file: &str) -> bool {
    imports::test_candidate(file) || file.ends_with("Tests.swift")
}

fn incoming(files: &Files) -> BTreeMap<&str, Vec<Step<'_>>> {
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
            edges.entry(target).or_default().push(Step {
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
                    edges.entry(&target.file).or_default().push(Step {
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
    let edges = incoming(files);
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
