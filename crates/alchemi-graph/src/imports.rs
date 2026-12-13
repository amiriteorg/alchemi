use alchemi_core::audit::{Impact, Module};
use std::collections::{BTreeMap, BTreeSet};

pub fn test_path(path: &str) -> bool {
    if crate::build::metadata(path) {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    path.split('/')
        .any(|p| matches!(p, "tests" | "test" | "__tests__" | "spec" | "specs"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.starts_with("test.")
        || name.starts_with("test_")
        || name.ends_with("_test.py")
        || (name.ends_with(".py") && name.starts_with("test"))
        || name == "conftest.py"
}

pub(super) fn relative(file: &str, import: &str) -> Option<String> {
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
    Some(parts.join("/"))
}

pub fn resolve(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    let base = relative(file, import)?;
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

pub fn reach(graph: &Edges, mut stack: Vec<String>) -> BTreeSet<String> {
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
    pub fn new(modules: &mut [Module], python: bool) -> Self {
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
            if !m.test && !m.file.ends_with(".rs") && (python || !m.file.ends_with(".py")) {
                m.reached_by_test = Some(reached.contains(&m.file));
            }
        }
        Self { forward, reverse }
    }

    pub fn affected(&self, changed: BTreeSet<String>) -> Impact {
        self.affected_from(changed, Vec::new())
    }

    pub fn affected_with_relinks(&self, other: &Self, changed: BTreeSet<String>) -> Impact {
        let seeds = self
            .forward
            .iter()
            .filter(|(file, edges)| {
                other
                    .forward
                    .get(*file)
                    .is_some_and(|prior| prior != *edges)
            })
            .map(|(file, _)| file.clone())
            .collect();
        self.affected_from(changed, seeds)
    }

    fn affected_from(&self, changed: BTreeSet<String>, mut seeds: Vec<String>) -> Impact {
        seeds.extend(changed.iter().cloned());
        let affected = reach(&self.reverse, seeds);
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

// Resolve dotted imports against the snapshot only. Never invoke Python's import machinery.
pub fn resolve_python(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    let levels = import.bytes().take_while(|&b| b == b'.').count();
    let mut parts = vec![];
    if levels > 0 {
        parts.extend(file.split('/'));
        for _ in 0..levels {
            parts.pop()?;
        }
    }
    parts.extend(import[levels..].split('.').filter(|s| !s.is_empty()));
    if parts.is_empty() {
        return None;
    }
    let path = parts.join("/");
    [format!("{path}.py"), format!("{path}/__init__.py")]
        .into_iter()
        .find(|p| known.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_relative_modules_packages_and_absolute_python_imports() {
        let known = BTreeSet::from(["shop/__init__.py".to_owned(), "shop/rates.py".to_owned()]);
        for (path, name, expected) in [
            ("tests/test_cart.py", "shop.rates", Some("shop/rates.py")),
            ("shop/cart.py", ".rates", Some("shop/rates.py")),
            ("shop/v2/cart.py", "..rates", Some("shop/rates.py")),
            ("app.py", "shop", Some("shop/__init__.py")),
            ("app.py", "..shop", None),
            ("app.py", "decimal", None),
        ] {
            assert_eq!(resolve_python(path, name, &known).as_deref(), expected);
        }
    }
}
