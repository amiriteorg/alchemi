use alchemi_core::audit::{Impact, Module};
use std::collections::{BTreeMap, BTreeSet};

pub fn test_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    path.split('/')
        .any(|p| matches!(p, "tests" | "test" | "__tests__" | "spec" | "specs"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.starts_with("test.")
        || name.starts_with("test_")
        || name.ends_with("_test.py")
}

pub fn resolve(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    let mut parts: Vec<_> = file.split('/').collect();
    parts.pop();
    for part in import.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    let base = parts.join("/");
    if known.contains(&base) {
        return Some(base);
    }
    if let Some((stem, ext)) = base.rsplit_once('.') {
        let options: &[_] = match ext {
            "js" => &["ts", "tsx"],
            "mjs" => &["mts"],
            "cjs" => &["cts"],
            _ => &[],
        };
        for alt in options {
            let candidate = format!("{stem}.{alt}");
            if known.contains(&candidate) {
                return Some(candidate);
            }
        }
    }
    for suffix in ["", "/index"] {
        for ext in ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"] {
            let candidate = format!("{base}{suffix}.{ext}");
            if known.contains(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

type Edges = BTreeMap<String, Vec<String>>;

pub(super) fn reach(graph: &Edges, mut stack: Vec<String>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    while let Some(file) = stack.pop() {
        if seen.insert(file.clone())
            && let Some(next) = graph.get(&file)
        {
            stack.extend(next.iter().cloned());
        }
    }
    seen
}

pub struct Graph {
    forward: Edges,
    reverse: Edges,
}

impl Graph {
    pub fn new(modules: &mut [Module]) -> Self {
        let mut forward = Edges::new();
        let mut reverse = Edges::new();
        let mut tests = vec![];
        for m in modules.iter() {
            if m.test {
                tests.push(m.file.clone());
            }
            forward.insert(m.file.clone(), m.imports.clone());
            for dep in &m.imports {
                reverse.entry(dep.clone()).or_default().push(m.file.clone());
            }
        }
        let reached = reach(&forward, tests);
        for m in modules {
            if !m.test && !m.file.ends_with(".py") {
                m.reached_by_test = Some(reached.contains(&m.file));
            }
        }
        Self { forward, reverse }
    }

    pub fn affected(&self, changed: BTreeSet<String>) -> Impact {
        let affected = reach(&self.reverse, changed.iter().cloned().collect());
        let tests = affected
            .iter()
            .filter(|f| self.forward.contains_key(*f) && test_path(f))
            .cloned()
            .collect();
        let dependents = affected
            .difference(&changed)
            .filter(|f| !test_path(f))
            .cloned()
            .collect();
        Impact {
            changed: changed.into_iter().collect(),
            dependents,
            tests,
        }
    }
}
