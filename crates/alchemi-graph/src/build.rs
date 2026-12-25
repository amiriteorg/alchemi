//! Build relationships inferred only from the same immutable input as the imports.
mod names;

pub use names::Lead;

use crate::imports;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

type Sources = BTreeMap<String, String>;

pub fn xcodegen(path: &str) -> bool {
    matches!(
        path.rsplit('/').next(),
        Some("project.yml" | "project.yaml")
    )
}

pub fn python_manifest(path: &str) -> bool {
    path.rsplit('/').next() == Some("pyproject.toml")
}

/// The main settings of a project or a package. No tests can take them for
/// ordinary data.
pub fn manifest(path: &str) -> bool {
    xcodegen(path)
        || python_manifest(path)
        || matches!(
            path.rsplit('/').next(),
            Some("tsconfig.json" | "Cargo.toml" | "package.json")
        )
}

/// Files that only tell where the imports of others lead.
pub fn metadata(path: &str) -> bool {
    manifest(path)
        || crate::typescript::settings(path)
        || path.rsplit('/').next() == Some("pnpm-workspace.yaml")
}

/// The manifests that can make a file a part of a package, by their names.
pub fn packaging(file: &str) -> &'static [&'static str] {
    if file.ends_with(".py") {
        &["pyproject.toml", "setup.py"]
    } else {
        &["package.json"]
    }
}

/// Can somebody outside of the project install what this manifest describes?
/// The answer is no only if the manifest says so.
pub fn installable(manifest: &str, text: &str) -> bool {
    match manifest.rsplit('/').next() {
        Some("package.json") => {
            type Manifest = serde_json::Map<String, serde_json::Value>;
            let private = |manifest: Manifest| {
                // A build can publish a private package with another manifest.
                // What only a published one needs is usually in both.
                let published = ["files", "keywords", "publishConfig"];
                manifest.get("private").is_some_and(|value| value == true)
                    && !published.iter().any(|key| manifest.contains_key(*key))
            };
            !serde_json::from_str(text).is_ok_and(private)
        }
        Some("pyproject.toml") => {
            let settings = |manifest: toml::Table| {
                let poetry = manifest.get("tool").and_then(|tool| tool.get("poetry"));
                poetry.is_none()
                    && !manifest.contains_key("project")
                    && !manifest.contains_key("build-system")
            };
            !text.parse().is_ok_and(settings)
        }
        _ => true,
    }
}

fn prefix(file: &str) -> &str {
    file.rfind('/').map_or("", |n| &file[..=n])
}

/// Only a path below the folder of the manifest.
fn main(manifest: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Manifest {
        main: String,
    }
    let Manifest { main } = serde_json::from_str(manifest).ok()?;
    let path = main.strip_prefix("./").unwrap_or(&main);
    let inside = !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path.split('/').all(|part| part != "..");
    inside.then(|| path.to_owned())
}

#[derive(Deserialize, Default)]
struct Cargo {
    package: Option<Package>,
    #[serde(default)]
    bin: Vec<Binary>,
}
alchemi_core::heap!(Cargo { package, bin });
#[derive(Deserialize)]
struct Package {
    name: String,
    autobins: Option<bool>,
}
alchemi_core::heap!(Package { name, autobins });
#[derive(Deserialize)]
struct Binary {
    name: String,
    path: Option<String>,
}
alchemi_core::heap!(Binary { name, path });

#[derive(Default)]
pub struct Build {
    pub(crate) swift: crate::xcodegen::Targets,
    python: crate::python::Projects,
    workspace: crate::workspace::Workspace,
    /// The entry file that the manifest of a folder names.
    mains: BTreeMap<String, String>,
    projects: crate::typescript::Projects,
    cargo: BTreeMap<String, Cargo>,
    bin_roots: BTreeSet<String>,
    /// The path in the project that each symbolic link ends at, if there is one.
    pub links: BTreeMap<String, Option<String>>,
}
alchemi_core::heap!(Build {
    swift,
    python,
    workspace,
    mains,
    projects,
    cargo,
    bin_roots,
    links
});

/// Follow each link through others. Links are by path and hold what they name.
pub fn follow(links: &BTreeMap<String, String>) -> BTreeMap<String, Option<String>> {
    let end = |link: &String| {
        let mut path = link.clone();
        // No system follows more than 40 of them.
        for _ in 0..=40 {
            let Some(target) = links.get(&path) else {
                return Some(path);
            };
            let inside =
                target.len() <= 4096 && !target.starts_with('/') && !target.contains(['\\', ':']);
            path = imports::relative(&path, target).filter(|_| inside)?;
        }
        None
    };
    links.keys().map(|link| (link.clone(), end(link))).collect()
}

impl Build {
    /// Use only manifest data from an already pinned npm workspace.
    pub fn from_workspace(files: &Sources) -> Self {
        Self {
            workspace: crate::workspace::Workspace::read(files),
            ..Default::default()
        }
    }

    /// Contract review can read Python package declarations without enabling
    /// any additional npm workspace or compiler configuration.
    pub fn for_contract(sources: &Sources, workspace: Option<&Sources>) -> Self {
        let mut build = workspace.map(Self::from_workspace).unwrap_or_default();
        build.read_python_roots(sources);
        build.read_mains(sources);
        build
    }

    fn read_mains(&mut self, sources: &Sources) {
        for (path, text) in sources {
            let folder = path.strip_suffix("package.json");
            if let Some(folder) = folder.filter(|folder| folder.is_empty() || folder.ends_with('/'))
                && let Some(main) = main(text)
            {
                let folder = folder.trim_end_matches('/').to_owned();
                self.mains.insert(folder, main);
            }
        }
    }

    fn read_python_roots(&mut self, sources: &Sources) {
        for (path, text) in sources.iter().filter(|(p, _)| python_manifest(p)) {
            self.python.add(prefix(path), text);
        }
    }

    pub fn from_sources(sources: &Sources) -> Result<Self, &'static str> {
        let mut build = Self::from_workspace(sources);
        build.read_python_roots(sources);
        build.read_mains(sources);
        build.projects = crate::typescript::Projects::read(sources);
        let mut swift_budget = 100_000usize;
        for (path, text) in sources {
            let dir = prefix(path);
            if xcodegen(path) {
                build.swift.add(dir, text, sources, &mut swift_budget)?;
                continue;
            }
            if &path[dir.len()..] == "Cargo.toml" {
                let cargo: Cargo = toml::from_str(text).unwrap_or_default();
                if cargo.bin.len() > 256
                    || cargo
                        .bin
                        .iter()
                        .any(|b| b.path.as_ref().is_some_and(|p| p.len() > 1024))
                {
                    return Err("excessive Cargo binary declarations");
                }
                if cargo.package.is_some() {
                    for bin in &cargo.bin {
                        if let Some(target) = bin.path.as_deref()
                            && target.ends_with(".rs")
                            && !target.starts_with('/')
                            && !target.contains(['\\', ':'])
                            && let Some(file) = imports::relative(path, target)
                            && sources.contains_key(&file)
                        {
                            build.bin_roots.insert(file);
                        }
                    }
                }
                build.cargo.insert(dir.to_owned(), cargo);
            }
        }
        Ok(build)
    }

    /// The source that an import leads to. Behind a link that is where it ends.
    pub fn resolve(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
        self.end(self.named(file, name, known)?, known)
    }

    fn end(&self, path: String, known: &BTreeSet<String>) -> Option<String> {
        match self.links.get(&path) {
            Some(end) => end.clone().filter(|end| known.contains(end)),
            None => Some(path),
        }
    }

    /// The known path that an import names, which can be a link.
    pub fn named(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
        if file.ends_with(".py") {
            return self.python.resolve(file, name, known);
        }
        if file.ends_with(".rs") {
            return self.rust(file, name, known);
        }
        if !name.starts_with('.') {
            return self.local(file, name, known)?.target;
        }
        self.module(file, name, known)
    }

    /// The module that a path leads to from a file. Node reads a file before
    /// the manifest of a folder, and that before an index.
    fn module(&self, file: &str, path: &str, known: &BTreeSet<String>) -> Option<String> {
        imports::module(file, path, known)
            .or_else(|| {
                let manifest = imports::join(&imports::relative(file, path)?, "package.json");
                let main = self.main(file, path)?;
                imports::resolve(&manifest, main, known)
                    .or_else(|| self.output(&manifest, main, known))
            })
            .or_else(|| imports::index(file, path, known))
            .or_else(|| self.output(file, path, known))
    }

    /// The entry file that the manifest of an imported folder names.
    pub fn main(&self, file: &str, name: &str) -> Option<&str> {
        let folder = imports::relative(file, name).filter(|_| name.starts_with('.'))?;
        self.mains.get(&folder).map(String::as_str)
    }

    /// The source of what a build writes to a path, or below it as an index.
    fn output(&self, file: &str, path: &str, known: &BTreeSet<String>) -> Option<String> {
        let folder = imports::folder(path);
        let path = imports::relative(file, path)?;
        let source = |path: &str| self.projects.source(path, known);
        let file = || source(&path).or_else(|| source(&format!("{path}.js")));
        let found = if folder { None } else { file() };
        found.or_else(|| source(&imports::join(&path, "index.js")))
    }

    fn rust(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
        let (kind, path) = name.split_once(':')?;
        let result = match kind {
            "mod" => {
                let dir = prefix(file);
                let integration = dir
                    .strip_suffix("tests/")
                    .and_then(|root| self.cargo.get(root))
                    .is_some_and(|c| c.package.is_some());
                let module = if matches!(&file[dir.len()..], "main.rs" | "lib.rs" | "mod.rs")
                    || self.bin_roots.contains(file)
                    || integration
                {
                    format!("{dir}{path}")
                } else {
                    format!("{}/{path}", file.strip_suffix(".rs")?)
                };
                let flat = format!("{module}.rs");
                let nested = format!("{module}/mod.rs");
                return match (known.contains(&flat), known.contains(&nested)) {
                    (true, false) => Some(flat),
                    (false, true) => Some(nested),
                    _ => None,
                };
            }
            "include" => imports::relative(file, path)?,
            "bin" | "manifest" => {
                let mut dir = prefix(file);
                for _ in 0..64 {
                    if let Some(cargo) = self.cargo.get(dir) {
                        let package = cargo.package.as_ref()?;
                        let manifest = format!("{dir}Cargo.toml");
                        let target = if kind == "manifest" {
                            path
                        } else {
                            let mut bins = cargo.bin.iter().filter(|b| b.name == path);
                            let bin = bins.next();
                            if bins.next().is_some() {
                                return None;
                            }
                            if let Some(explicit) = bin.and_then(|b| b.path.as_deref()) {
                                explicit
                            } else if package.name == path
                                && (bin.is_some()
                                    || (package.autobins != Some(false)
                                        && !self.bin_roots.contains(&format!("{dir}src/main.rs"))))
                            {
                                "src/main.rs"
                            } else {
                                return None;
                            }
                        };
                        if (kind == "bin" && !target.ends_with(".rs"))
                            || target.starts_with('/')
                            || target.contains(['\\', ':'])
                        {
                            return None;
                        }
                        let resolved = imports::relative(&manifest, target)?;
                        return known.contains(&resolved).then_some(resolved);
                    }
                    dir = prefix(dir.strip_suffix('/')?);
                }
                return None;
            }
            _ => return None,
        };
        known.contains(&result).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_can_be_installed_unless_its_manifest_denies_it() {
        for (file, text, open) in [
            ("package.json", r#"{"private":true}"#, false),
            (
                "a/package.json",
                r#"{"private":true,"name":"a","version":"1.0.0","main":"a.js","exports":{},"bin":"a.js","types":"a.d.ts"}"#,
                false,
            ),
            ("package.json", r#"{"private":false}"#, true),
            ("package.json", r#"{"private":"true"}"#, true),
            ("package.json", r#"{"name":"a"}"#, true),
            ("package.json", r#"{"private":true,"files":["dist"]}"#, true),
            ("package.json", r#"{"private":true,"keywords":["a"]}"#, true),
            (
                "package.json",
                r#"{"private":true,"publishConfig":{}}"#,
                true,
            ),
            ("package.json", r#"[{"private":true}]"#, true),
            ("package.json", "", true),
            ("pyproject.toml", "", false),
            (
                "a/pyproject.toml",
                "[tool.ruff]\nselect = ['E']\n[tool.pytest.ini_options]\n",
                false,
            ),
            ("pyproject.toml", "[project]\nname = 'a'\n", true),
            ("pyproject.toml", "[build-system]\n", true),
            ("pyproject.toml", "[tool.poetry]\n", true),
            ("pyproject.toml", "[tool", true),
            // Nobody runs a script to see what it would install.
            ("setup.py", "", true),
        ] {
            assert_eq!(installable(file, text), open, "{file}: {text}");
        }
        assert_eq!(packaging("a/b.py"), ["pyproject.toml", "setup.py"]);
        for file in ["a.ts", "a.jsx", "a.d.ts", "py"] {
            assert_eq!(packaging(file), ["package.json"], "{file}");
        }
    }

    #[test]
    fn resolve_only_unique_local_outputs_and_prefer_checked_in_modules() {
        let mut sources = Sources::from([(
            "lib/tsconfig.json".into(),
            r#"{"compilerOptions":{"rootDir":"src","outDir":"out","jsx":"react-jsx"}}"#.into(),
        )]);
        for file in [
            "lib/src/a.ts",
            "lib/src/b.ts",
            "lib/src/b.tsx",
            "lib/src/c.ts",
            "lib/src/index.ts",
            "lib/src/more/index.ts",
            "lib/out/c.js",
            "outside/src/a.ts",
        ] {
            sources.insert(file.into(), String::new());
        }
        let build = Build::from_sources(&sources).unwrap();
        let paths = sources.keys().cloned().collect();
        let target = |name| build.resolve("lib/test/app.mjs", name, &paths);
        assert_eq!(target("../out/a.js").as_deref(), Some("lib/src/a.ts"));
        assert_eq!(target("../out/a").as_deref(), Some("lib/src/a.ts"));
        assert_eq!(target("../out").as_deref(), Some("lib/src/index.ts"));
        let index = Some("lib/src/more/index.ts");
        assert_eq!(target("../out/more/").as_deref(), index);
        assert_eq!(target("../out/a/"), None);
        assert_eq!(target("../out/b.js"), None);
        assert_eq!(target("../out/c.js").as_deref(), Some("lib/out/c.js"));
        assert_eq!(target("../../outside/out/a.js"), None);
        assert_eq!(target("../../../lib/out/a.js"), None);
    }

    #[test]
    fn a_folder_is_read_through_its_manifest_and_a_file_comes_first() {
        let config = r#"{"compilerOptions":{"rootDir":"src","outDir":"dist"}}"#;
        let manifests = [
            ("package.json", r#"{"main":"./lib/entry.js"}"#),
            ("built/package.json", r#"{"main":"dist/app.js"}"#),
            ("built/tsconfig.json", config),
            ("both/package.json", r#"{"main":"other"}"#),
            ("empty/package.json", r#"{"main":""}"#),
            ("broken/package.json", "{"),
            ("outside/package.json", r#"{"main":"../lib/entry.js"}"#),
            ("nested/package.json", r#"{"main":"src/"}"#),
            ("lost/package.json", r#"{"main":"dist/app.js"}"#),
            ("not-package.json", r#"{"main":"lib/entry.js"}"#),
        ];
        let mut sources: Sources = manifests
            .map(|(path, text)| (path.to_owned(), text.to_owned()))
            .into();
        for file in [
            "lib/entry.ts",
            "index.ts",
            "built/src/app.ts",
            "both.ts",
            "both/index.ts",
            "both/other.ts",
            "empty/index.ts",
            "broken/index.ts",
            "outside/index.ts",
            "nested/src/index.ts",
            "lost/index.ts",
        ] {
            sources.insert(file.into(), String::new());
        }
        let build = Build::from_sources(&sources).unwrap();
        let paths = sources.keys().cloned().collect();
        for (file, name, expected) in [
            ("test/a.ts", "..", Some("lib/entry.ts")),
            ("a.ts", ".", Some("lib/entry.ts")),
            ("a.ts", "./index", Some("index.ts")),
            ("a.ts", "./built", Some("built/src/app.ts")),
            ("a.ts", "./both", Some("both.ts")),
            ("a.ts", "./both/", Some("both/other.ts")),
            ("a.ts", "./empty", Some("empty/index.ts")),
            ("a.ts", "./broken", Some("broken/index.ts")),
            ("a.ts", "./outside", Some("outside/index.ts")),
            ("a.ts", "./nested", Some("nested/src/index.ts")),
            ("a.ts", "./lost", Some("lost/index.ts")),
            ("a.ts", "../lost", None),
            ("a.ts", "./not-", None),
        ] {
            let target = build.resolve(file, name, &paths);
            assert_eq!(target.as_deref(), expected, "{name}");
        }
        for build in [&build, &Build::for_contract(&sources, None)] {
            assert_eq!(build.main("a.ts", "./lost"), Some("dist/app.js"));
            for name in ["./outside", "./empty", "./broken", "./not-", "lost"] {
                assert_eq!(build.main("a.ts", name), None, "{name}");
            }
        }
        // A source that this snapshot doesn't have is no target.
        let others = BTreeSet::from(["index.ts".to_owned()]);
        assert_eq!(build.resolve("a.ts", "./built", &others), None);
    }

    #[test]
    fn a_link_ends_at_a_path_in_the_project_or_nowhere() {
        let long = "a/".repeat(2049);
        let mut links: Sources = [
            ("web/a.ts", "./b.ts"),
            ("web/b.ts", "../lib//c.ts"),
            ("above.ts", "../x.ts"),
            ("root.ts", "/x.ts"),
            ("disk.ts", "C:x.ts"),
            ("back.ts", r"lib\x.ts"),
            ("long.ts", &long),
            ("one.ts", "two.ts"),
            ("two.ts", "one.ts"),
        ]
        .map(|(link, target)| (link.to_owned(), target.to_owned()))
        .into();
        for n in 0..41 {
            links.insert(format!("n{n}.ts"), format!("n{}.ts", n + 1));
        }
        let ends = follow(&links);
        assert_eq!(ends.len(), links.len());
        assert_eq!(ends["web/a.ts"].as_deref(), Some("lib/c.ts"));
        assert_eq!(ends["n1.ts"].as_deref(), Some("n41.ts"));
        for lost in [
            "above.ts", "root.ts", "disk.ts", "back.ts", "long.ts", "one.ts", "n0.ts",
        ] {
            assert_eq!(ends[lost], None, "{lost}");
        }

        let build = Build {
            links: ends,
            ..Default::default()
        };
        let known = |paths: &[&str]| paths.iter().map(|p| (*p).to_owned()).collect();
        let all = known(&["web/a.ts", "one.ts", "lib/c.ts"]);
        let lead = |name, known| build.resolve("web/x.ts", name, known);
        assert_eq!(lead("./a", &all).as_deref(), Some("lib/c.ts"));
        assert_eq!(lead("../one", &all), None);
        // The link alone says nothing about a file that nobody read.
        let link = known(&["web/a.ts"]);
        assert_eq!(lead("./a", &link), None);
        let named = build.named("web/x.ts", "./a", &link);
        assert_eq!(named.as_deref(), Some("web/a.ts"));
    }

    #[test]
    fn cargo_targets_stay_local_and_respect_manifest_boundaries() {
        let mut sources=Sources::from([
            ("Cargo.toml".into(),"[package]\nname='app'".into()),
            ("lib/Cargo.toml".into(),"[package]\nname='app'\nautobins=false\n[[bin]]\nname='tool'\npath='src/main.rs'\n[[bin]]\nname='fake'\npath='src/app.py'".into()),
        ]);
        for file in [
            "src/main.rs",
            "lib/src/main.rs",
            "lib/src/app.py",
            "lib/src/worker.rs",
            "lib/src/worker/mod.rs",
            "fixture.py",
        ] {
            sources.insert(file.into(), String::new());
        }
        let build = Build::from_sources(&sources).unwrap();
        let paths = sources.keys().cloned().collect();
        let resolve = |file, name| build.resolve(file, name, &paths);
        assert_eq!(
            resolve("tests/a.rs", "bin:app").as_deref(),
            Some("src/main.rs")
        );
        let test = "lib/tests/a.rs";
        assert_eq!(resolve(test, "bin:app"), None);
        assert_eq!(resolve(test, "bin:fake"), None);
        assert_eq!(
            resolve(test, "bin:tool").as_deref(),
            Some("lib/src/main.rs")
        );
        assert_eq!(
            resolve(test, "manifest:../fixture.py").as_deref(),
            Some("fixture.py")
        );
        assert_eq!(resolve(test, "manifest:../../fixture.py"), None);
        assert_eq!(resolve("lib/src/main.rs", "mod:worker"), None);
        let mut paths = paths;
        paths.insert("lib/tests/common/mod.rs".into());
        assert_eq!(
            build.resolve(test, "mod:common", &paths).as_deref(),
            Some("lib/tests/common/mod.rs")
        );
    }
}
