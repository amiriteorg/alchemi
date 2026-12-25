//! Static Python search roots. Neither installation nor interpreter state is available.
use crate::imports;
use std::collections::{BTreeMap, BTreeSet};

// A duplicate declaration is ambiguous even if only one directory exists.
type Packages = BTreeMap<String, Option<String>>;

#[derive(Default)]
pub(super) struct Projects(BTreeMap<String, Packages>);

impl alchemi_core::heap::Heap for Projects {
    fn heap(&self) -> usize {
        self.0.heap()
    }
}

impl Projects {
    pub fn add(&mut self, dir: &str, text: &str) {
        // Even an unsupported nested project stops inheritance.
        self.0
            .insert(dir.to_owned(), packages(text).unwrap_or_default());
    }

    fn lookup(&self, file: &str, name: &str) -> Option<Option<String>> {
        if self.0.is_empty() {
            return None;
        }
        let mut dir = file;
        for _ in 0..64 {
            dir = dir.rfind('/').map_or("", |n| &dir[..=n]);
            if let Some(packages) = self.0.get(dir) {
                return packages.get(name).map(|p| {
                    p.as_ref()
                        .map(|prefix| format!("{dir}{prefix}").trim_end_matches('/').to_owned())
                });
            }
            dir = dir.strip_suffix('/')?;
        }
        None
    }

    pub fn resolve(&self, file: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
        if let Some(path) = import.strip_prefix("file:") {
            if path.starts_with('/') || !path.ends_with(".py") {
                return None;
            }
            let target = imports::relative(file, path)?;
            return known.contains(&target).then_some(target);
        }
        if import.starts_with('.') {
            return imports::relative_python(file, import, known);
        }
        let (search, module) = match import.strip_prefix("root:") {
            Some(spec) => {
                let (relative, module) = spec.split_once(':')?;
                if relative.starts_with('/') {
                    return None;
                }
                (Some(imports::relative(file, relative)?), module)
            }
            None => (None, import),
        };
        let package = module.split('.').next()?;
        if package.is_empty() || module.contains(['/', ':', '\\']) || module.contains("..") {
            return None;
        }
        let declared = match self.lookup(file, package) {
            Some(dir) => Some(dir?),
            None => None,
        };
        let path = module.replace('.', "/");
        let mut result = None;
        let mut owner = None;
        for root in [Some(""), declared.as_deref(), search.as_deref()]
            .into_iter()
            .flatten()
        {
            let at = |s: &str| {
                if root.is_empty() {
                    s.to_owned()
                } else {
                    format!("{root}/{s}")
                }
            };
            let stem = at(&path);
            if package != module && known.contains(&at(&format!("{package}.py"))) {
                return None;
            }
            let mut found = false;
            for candidate in [format!("{stem}.py"), format!("{stem}/__init__.py")] {
                if known.contains(&candidate) {
                    if result.as_ref().is_some_and(|p| p != &candidate) {
                        return None;
                    }
                    result = Some(candidate);
                    found = true;
                }
            }
            // A top-level package in another root can shadow a nested import.
            if found
                || (package != module && known.contains(&at(&format!("{package}/__init__.py"))))
            {
                if owner.is_some_and(|previous| previous != root) {
                    return None;
                }
                owner = Some(root);
            }
        }
        result
    }
}

fn packages(text: &str) -> Option<Packages> {
    let doc = text.parse::<toml::Table>().ok()?;
    let system = doc.get("build-system")?;
    if system.get("build-backend")?.as_str()? != "hatchling.build"
        || system.get("backend-path").is_some()
    {
        return None;
    }
    let build = doc.get("tool")?.get("hatch")?.get("build")?;
    let wheel = build.get("targets")?.get("wheel")?;
    for settings in [build, wheel] {
        if [
            "sources",
            "force-include",
            "only-include",
            "exclude",
            "include",
            "hooks",
        ]
        .iter()
        .any(|key| settings.get(*key).is_some())
        {
            return None;
        }
    }
    let paths = wheel.get("packages")?.as_array()?;
    if paths.len() > 256 {
        return None;
    }
    let mut result = Packages::new();
    for path in paths {
        let path = path.as_str()?;
        let path = path
            .strip_prefix("./")
            .unwrap_or(path)
            .trim_end_matches('/');
        if path.len() > 1024
            || path.split('/').any(|p| {
                p.is_empty()
                    || matches!(p, "." | "..")
                    || !p
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            })
        {
            return None;
        }
        let (prefix, name) = path.rsplit_once('/').unwrap_or(("", path));
        if name.contains(['.', '-']) {
            return None;
        }
        result
            .entry(name.to_owned())
            .and_modify(|p| *p = None)
            .or_insert(Some(prefix.to_owned()));
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MANIFEST: &str = include_str!("../../../fixtures/python-roots/pyproject.toml");

    #[test]
    fn nearest_project_and_only_declared_packages() {
        let target = "a/src/shop/rates.py";
        let paths = [target, "a/src/other/rates.py"].map(str::to_owned).into();
        let boundary = Projects(BTreeMap::from([(
            String::new(),
            packages(MANIFEST).unwrap(),
        )]));
        for depth in [63, 64] {
            let file = format!("{}test_a.py", "a/".repeat(depth));
            assert_eq!(boundary.lookup(&file, "shop").is_some(), depth == 63);
        }
        let mut projects = Projects::default();
        projects.add("a/", MANIFEST);
        let file = "a/tests/test_a.py";
        assert_eq!(
            projects.resolve(file, "shop.rates", &paths).as_deref(),
            Some(target)
        );
        assert_eq!(projects.resolve(file, "other.rates", &paths), None);
        assert_eq!(projects.resolve("b/test_b.py", "shop.rates", &paths), None);
        assert_eq!(projects.resolve(file, ".shop.rates", &paths), None);
        projects.add("a/tests/", "broken [");
        assert_eq!(projects.resolve(file, "shop.rates", &paths), None);
        for bad in [
            "../src/shop",
            "/src/shop",
            "a//shop",
            "././src/shop",
            "src/*",
            "src/../shop",
            "src/",
            "src/shop.py",
            "src/one-two",
        ] {
            if bad != "src/" {
                assert!(
                    packages(&MANIFEST.replace("src/shop", bad)).is_none(),
                    "{bad}"
                );
            }
            projects.add("a/", &MANIFEST.replace("src/shop", bad));
            assert_eq!(projects.resolve("a/test_a.py", "shop.rates", &paths), None);
        }
        for bad in [
            "sources = ['src']",
            "exclude = ['src/shop']",
            "hooks.custom = {}",
        ] {
            assert!(packages(&format!("{MANIFEST}\n{bad}")).is_none());
        }
        assert!(packages(&MANIFEST.replace("hatchling.build", "other")).is_none());
        assert!(
            packages(
                &MANIFEST.replace("build-backend =", "backend-path = ['src']\nbuild-backend =")
            )
            .is_none()
        );
        assert!(packages(&MANIFEST.replace("src/shop", "src-dir/shop_one")).is_some());
        for count in [256, 257] {
            let entries = "\"src/shop\",".repeat(count);
            assert_eq!(
                packages(&MANIFEST.replace("\"src/shop\"", &entries)).is_some(),
                count == 256
            );
        }
        for len in [1024, 1025] {
            assert_eq!(
                packages(&MANIFEST.replace("src/shop", &"a".repeat(len))).is_some(),
                len == 1024
            );
        }
    }

    #[test]
    fn file_and_module_specifiers_are_distinct() {
        let paths = [
            "tests/helper.py",
            "tests/helper.js",
            "lib/sample.py",
            "tests/helper_test.py",
        ]
        .map(str::to_owned)
        .into();
        let projects = Projects::default();
        let resolve = |name| projects.resolve("tests/test_main.py", name, &paths);
        assert_eq!(
            resolve("file:helper.py").as_deref(),
            Some("tests/helper.py")
        );
        assert_eq!(resolve("file:/helper.py"), None);
        assert_eq!(resolve("file:helper.js"), None);
        assert_eq!(resolve("lib/sample"), None);
        assert_eq!(resolve("lib.sample").as_deref(), Some("lib/sample.py"));
        assert_eq!(
            resolve("root::helper_test").as_deref(),
            Some("tests/helper_test.py")
        );
    }

    #[test]
    fn conflicting_roots_and_module_collisions_remain_unresolved() {
        let mut projects = Projects::default();
        projects.add("", MANIFEST);
        let file = "tests/test_shop.py";
        let target = "src/shop/rates.py";
        let resolve = |other: &str, module: &str| {
            projects.resolve(file, module, &[target.to_owned(), other.to_owned()].into())
        };
        for other in [
            "shop/rates.py",
            "src/shop/rates/__init__.py",
            "shop/__init__.py",
            "shop.py",
            "src/shop.py",
        ] {
            assert_eq!(resolve(other, "shop.rates"), None, "{other}");
        }
        assert_eq!(resolve("alt/shop/rates.py", "root:../alt:shop.rates"), None);
        assert_eq!(
            resolve("src/shop/__init__.py", "root:../src:shop.rates").as_deref(),
            Some(target)
        );
        for module in [
            "root:/src:shop.rates",
            "root:../../src:shop.rates",
            "root:lib",
            "shop..rates",
            "shop/rates",
            "",
        ] {
            assert_eq!(resolve("other.py", module), None);
        }
        projects.add("", &MANIFEST.replace("src/shop", "src/shop\",\"alt/shop"));
        assert_eq!(
            projects.resolve(file, "shop.rates", &[target.to_owned()].into()),
            None
        );
    }
}
