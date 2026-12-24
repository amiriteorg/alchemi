use alchemi_core::audit::{Impact, Module};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound,
};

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

/// Where a path from a file leads. `None` if that is outside of the project.
pub fn relative(file: &str, import: &str) -> Option<String> {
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

/// ".", ".." and "./lib/" name a folder, never the file next to it.
pub(super) fn folder(path: &str) -> bool {
    matches!(path.rsplit('/').next(), Some("" | "." | ".."))
}

/// The file that a path names, with or without its extension.
pub(super) fn module(file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    if folder(import) {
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

pub(super) fn web(file: &str) -> bool {
    let end = file.rsplit_once('.').map(|(_, end)| end);
    end.is_some_and(|end| EXTENSIONS.contains(&end))
}

/// The folders around a file, the nearest first. Each one ends with a slash,
/// but the project root has no name.
pub(super) fn folders(file: &str) -> impl Iterator<Item = &str> {
    let inner = file.rmatch_indices('/').map(|(n, _)| &file[..=n]);
    inner.chain([""]).take(64)
}

/// Where a path from a file in one of these folders leads in the project.
pub(super) fn place(folder: &str, path: &str) -> Option<String> {
    let inside = path.len() <= 1024 && !path.starts_with('/') && !path.contains(['\\', ':']);
    relative(folder, path).filter(|_| inside)
}

/// The entry for a name in a table whose keys can hold one star, and what that
/// stands for. The longest text before a star wins, then the longest after it.
pub(super) fn entry<'a, 'n, V>(
    table: &'a BTreeMap<String, V>,
    name: &'n str,
    least: usize,
) -> Option<(&'a V, Option<&'n str>)> {
    if name.len() > 1024 || name.contains('*') {
        return None;
    }
    if let Some(value) = table.get(name) {
        return Some((value, None));
    }
    let mut key = name.to_owned();
    let mut ends = (0..=name.len()).rev().filter(|&n| name.is_char_boundary(n));
    ends.find_map(|n| {
        key.truncate(n);
        key.push('*');
        let from = (Bound::Included(key.as_str()), Bound::Unbounded);
        let keys = table.range::<str, _>(from);
        let keys = keys.take_while(|(k, _)| k.starts_with(&key)).take(64);
        let found = keys.filter_map(|(k, value)| {
            let end = &k[key.len()..];
            let star = name[n..].strip_suffix(end)?;
            (star.len() >= least).then_some((end.len(), value, star))
        });
        let (_, value, star) = found.max_by_key(|(len, ..)| *len)?;
        Some((value, Some(star)))
    })
}

/// One name can have more targets than this, but nobody looks at the others.
pub(super) const TARGETS: usize = 16;

/// Does a target give a name to every file of a folder? A star further up only
/// stands for one file in each of several folders.
pub(super) fn every_file(target: &str) -> bool {
    let last = target.rsplit('/').next();
    last.is_some_and(|last| last.contains('*'))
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
    fn the_entry_with_the_longest_start_wins() {
        let table: BTreeMap<_, _> = [
            "*",
            "@/*",
            "@/lib/*",
            "@/lib/*.js",
            "@/lib/one",
            "@/a*c",
            "é*",
        ]
        .map(|key| (key.to_owned(), key))
        .into();
        for (name, least, expected) in [
            ("@/lib/one", 0, Some(("@/lib/one", None))),
            ("@/lib/two", 0, Some(("@/lib/*", Some("two")))),
            ("@/lib/two.js", 0, Some(("@/lib/*.js", Some("two")))),
            ("@/lib/", 0, Some(("@/lib/*", Some("")))),
            ("@/lib/", 1, Some(("@/*", Some("lib/")))),
            ("@/abc", 0, Some(("@/a*c", Some("b")))),
            ("@/ac", 1, Some(("@/*", Some("ac")))),
            ("@/a", 0, Some(("@/*", Some("a")))),
            ("ê", 0, Some(("*", Some("ê")))),
            ("éa", 0, Some(("é*", Some("a")))),
            ("@/a*c", 0, None),
        ] {
            let found = entry(&table, name, least);
            assert_eq!(found.map(|(key, star)| (*key, star)), expected, "{name}");
        }
        let long = "a".repeat(1025);
        assert_eq!(entry(&table, &long, 0), None);
        assert_eq!(
            entry(&BTreeMap::from([("a*b*".to_owned(), ())]), "a1b2", 0),
            None
        );
    }

    #[test]
    fn a_path_from_a_folder_stays_in_the_project() {
        let around: Vec<_> = folders("a/b/c.ts").collect();
        assert_eq!(around, ["a/b/", "a/", ""]);
        for (folder, path, expected) in [
            ("a/b/", "./c", Some("a/b/c")),
            ("a/b/", "../../c/", Some("c")),
            ("a/b/", "../..", Some("")),
            ("a/b/", "../../..", None),
            ("", ".", Some("")),
            ("", "/a", None),
            ("", "C:/a", None),
            ("", r"a\b", None),
        ] {
            assert_eq!(place(folder, path).as_deref(), expected, "{path}");
        }
        assert_eq!(place("", &"a/".repeat(600)), None);
        for (target, every) in [
            ("./src/*", true),
            ("./*.ts", true),
            ("./*/a.ts", false),
            ("./a", false),
        ] {
            assert_eq!(every_file(target), every, "{target}");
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
