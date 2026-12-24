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

pub fn declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

/// Static impact hints only. These names grant no execution or budget exemption.
pub fn test_candidate(path: &str) -> bool {
    if declaration(path) {
        return false;
    }
    if test_path(path) {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    let Some((stem, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")) =
        name.rsplit_once('.')
    else {
        return false;
    };
    path.split('/').any(|p| p == "e2e")
        || stem.starts_with("test-")
        || stem.ends_with("-test")
        || stem.ends_with("_test")
        || stem.ends_with(".cy")
        || stem.ends_with(".e2e")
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
    module(file, import, known).or_else(|| index(file, import, known))
}

const EXTENSIONS: [&str; 8] = ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];

/// The file that a path names, with or without its extension.
pub(super) fn module(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    // ".", ".." and "./lib/" name a folder, never the file next to it.
    if matches!(import.rsplit('/').next(), Some("" | "." | "..")) {
        return None;
    }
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
    first(&base, known)
}

/// The index of the folder that a path names.
pub(super) fn index(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    first(&join(&relative(file, import)?, "index"), known)
}

fn first(stem: &str, known: &BTreeSet<String>) -> Option<String> {
    let mut candidates = EXTENSIONS.iter().map(|ext| format!("{stem}.{ext}"));
    candidates.find(|candidate| known.contains(candidate))
}

/// A path below a folder. The project root has no name.
pub(super) fn join(folder: &str, path: &str) -> String {
    if folder.is_empty() {
        path.to_owned()
    } else {
        format!("{folder}/{path}")
    }
}

type Edges = BTreeMap<String, Vec<String>>;

pub fn reach(graph: &Edges, stack: Vec<String>) -> BTreeSet<String> {
    walk(graph, stack, |_| true)
}

fn walk(graph: &Edges, mut stack: Vec<String>, include: impl Fn(&str) -> bool) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    while let Some(file) = stack.pop() {
        if include(&file)
            && seen.insert(file.clone())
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
alchemi_core::heap!(Graph { forward, reverse });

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
        // Keep declaration edges for change impact, never as evidence of test reach.
        let reached = walk(&forward, tests, |file| !declaration(file));
        for m in modules {
            if !m.test
                && !declaration(&m.file)
                && !m.file.ends_with(".rs")
                && (python || !m.file.ends_with(".py"))
            {
                m.reached_by_test = Some(reached.contains(&m.file));
            }
        }
        Self { forward, reverse }
    }

    /// The files that this one imports.
    pub fn imports(&self, file: &str) -> &[String] {
        self.forward.get(file).map_or(&[], Vec::as_slice)
    }

    /// The files that import this one.
    pub fn importers(&self, file: &str) -> &[String] {
        self.reverse.get(file).map_or(&[], Vec::as_slice)
    }

    /// Tests with the shortest import path to this file.
    pub fn nearest_tests(&self, file: &str) -> Vec<String> {
        let mut seen = BTreeSet::from([file]);
        let mut level = vec![file];
        while !level.is_empty() {
            level = level
                .iter()
                .filter_map(|file| self.reverse.get(*file))
                .flatten()
                .map(String::as_str)
                .filter(|file| seen.insert(file))
                .collect();
            let tests: BTreeSet<_> = level.iter().filter(|f| test_candidate(f)).collect();
            if !tests.is_empty() {
                return tests.into_iter().map(|f| (*f).to_owned()).collect();
            }
        }
        vec![]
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
            .filter(|f| self.forward.contains_key(*f) && test_candidate(f))
            .cloned()
            .collect();
        let dependents = affected
            .difference(&changed)
            .filter(|f| !test_candidate(f))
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
    crate::python::Projects::default().resolve(file, import, known)
}

pub(super) fn relative_python(
    file: &str,
    import: &str,
    known: &BTreeSet<String>,
) -> Option<String> {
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
    fn static_web_hints_do_not_select_runtime_inputs_or_declarations() {
        for path in [
            "e2e/browser.mjs",
            "src/test-cart.ts",
            "cart-test.cts",
            "price_test.jsx",
            "order.cy.tsx",
            "app.e2e.js",
        ] {
            assert!(test_candidate(path), "{path}");
            assert!(!test_path(path), "{path}");
        }
        for path in [
            "e2e/tsconfig.json",
            "e2e/data.py",
            "e2e/Cargo.toml",
            "e2e-kit/main.ts",
            "cart-test-helper.ts",
            "cart.cy.css",
            "tests/order.d.ts",
            "src/cart.d.mts",
            "test-price.d.cts",
        ] {
            assert!(!test_candidate(path), "{path}");
        }
    }

    #[test]
    fn the_nearest_tests_are_one_import_level_and_survive_a_cycle() {
        let module = |file: &str, imports: &[&str]| Module {
            file: file.into(),
            test: test_candidate(file),
            bytes: 0,
            functions: 0,
            imports: imports.iter().map(|i| (*i).to_owned()).collect(),
            reached_by_test: None,
        };
        let graph = Graph::new(
            &mut [
                module("a.ts", &["b.ts"]),
                module("b.ts", &["a.ts"]),
                module("b.test.ts", &["b.ts"]),
                module("near.test.ts", &["b.ts"]),
                module("far.test.ts", &["b.test.ts"]),
                module("alone.ts", &["alone.ts"]),
            ],
            true,
        );
        assert_eq!(graph.imports("near.test.ts"), ["b.ts"]);
        assert_eq!(
            graph.importers("b.ts"),
            ["a.ts", "b.test.ts", "near.test.ts"]
        );
        assert!(graph.importers("far.test.ts").is_empty());
        assert_eq!(graph.nearest_tests("a.ts"), ["b.test.ts", "near.test.ts"]);
        assert!(graph.nearest_tests("alone.ts").is_empty());
        assert!(graph.nearest_tests("gone.ts").is_empty());
    }

    #[test]
    fn a_path_that_names_a_folder_reads_only_its_index() {
        let known = [
            "index.ts",
            "src.ts",
            "src/index.ts",
            "src/jsx.ts",
            "src/jsx/index.tsx",
            "lib/v1.2/index.js",
            "alone.ts",
        ];
        let known = known.map(str::to_owned).into();
        for (file, name, expected) in [
            ("src/jsx/dom.ts", ".", Some("src/jsx/index.tsx")),
            ("src/jsx/dom.ts", "./", Some("src/jsx/index.tsx")),
            ("src/jsx/dom.ts", "..", Some("src/index.ts")),
            ("src/jsx/dom.ts", "../", Some("src/index.ts")),
            ("src/jsx/dom.ts", "../.", Some("src/index.ts")),
            ("src/jsx/dom.ts", "../..", Some("index.ts")),
            ("src/jsx/dom.ts", "../../", Some("index.ts")),
            ("src/jsx/dom.ts", "../../index", Some("index.ts")),
            ("src/jsx/dom.ts", "../../..", None),
            ("main.ts", ".", Some("index.ts")),
            ("main.ts", "..", None),
            ("main.ts", "./src/", Some("src/index.ts")),
            ("main.ts", "./alone/", None),
            ("lib/v1.2/a.js", ".", Some("lib/v1.2/index.js")),
            // Without a trailing slash a file comes first.
            ("main.ts", "./src", Some("src.ts")),
            ("src/jsx/dom.ts", "../jsx", Some("src/jsx.ts")),
        ] {
            assert_eq!(resolve(file, name, &known).as_deref(), expected, "{name}");
        }
    }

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
            (
                "tests/test_cart.py",
                "file:../shop/rates.py",
                Some("shop/rates.py"),
            ),
            ("tests/test_cart.py", "file:../../shop/rates.py", None),
            ("tests/test_cart.py", "file:/shop/rates.py", None),
            ("tests/test_cart.py", "file:../shop", None),
            ("tests/test_cart.py", "file:../shop/Rates.py", None),
        ] {
            assert_eq!(resolve_python(path, name, &known).as_deref(), expected);
        }
    }
}
