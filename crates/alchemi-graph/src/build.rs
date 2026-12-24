//! Build relationships inferred only from the same immutable input as the imports.
use crate::imports;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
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

pub fn metadata(path: &str) -> bool {
    xcodegen(path)
        || python_manifest(path)
        || matches!(
            path.rsplit('/').next(),
            Some("tsconfig.json" | "Cargo.toml" | "package.json")
        )
}

fn prefix(file: &str) -> &str {
    file.rfind('/').map_or("", |n| &file[..=n])
}

// Deliberately support only local, unambiguous output layouts.
fn folder(value: &str) -> Option<String> {
    if value.len() > 1024 {
        return None;
    }
    let path = value.trim_end_matches('/');
    let path = path.strip_prefix("./").unwrap_or(path);
    if path == "." {
        return Some(String::new());
    }
    if path.split('/').any(|p| matches!(p, "." | ".." | "")) || path.contains(['\\', ':', '*', '?'])
    {
        return None;
    }
    Some(format!("{path}/"))
}

fn globs(patterns: &[String]) -> Option<GlobSet> {
    let mut set = GlobSetBuilder::new();
    if patterns.len() > 64 {
        return None;
    }
    for value in patterns {
        let path = value
            .strip_prefix("./")
            .unwrap_or(value)
            .trim_end_matches('/');
        if path.len() > 256
            || path.contains(['[', ']', '{', '}', '\\', ':'])
            || path
                .split('/')
                .any(|p| matches!(p, "." | ".." | "") || p.contains("**") && p != "**")
        {
            return None;
        }
        let pattern = if path.rsplit('/').next()?.contains(['.', '*', '?']) {
            path.to_owned()
        } else {
            format!("{path}/**/*")
        };
        set.add(
            GlobBuilder::new(&pattern)
                .literal_separator(true)
                .build()
                .ok()?,
        );
    }
    set.build().ok()
}

#[derive(Deserialize)]
struct TsConfig {
    #[serde(rename = "compilerOptions")]
    options: Options,
    files: Option<Vec<String>>,
    include: Option<Vec<String>>,
    #[serde(default)]
    exclude: Vec<String>,
    extends: Option<serde::de::IgnoredAny>,
    references: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    root_dir: String,
    out_dir: String,
    #[serde(default)]
    no_emit: bool,
    #[serde(default)]
    emit_declaration_only: bool,
    #[serde(default)]
    allow_js: bool,
    out_file: Option<String>,
    jsx: Option<String>,
}

struct Layout {
    root: String,
    out: String,
    files: BTreeSet<String>,
    include: GlobSet,
    exclude: GlobSet,
    jsx: Option<String>,
}

// TypeScript accepts JSON comments and trailing commas. Replace them with
// whitespace, never concatenate adjacent tokens or rewrite quoted strings.
fn parse_config(text: &str) -> Option<TsConfig> {
    let mut bytes = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .as_bytes()
        .to_vec();
    let mut i = 0;
    let mut last = None;
    let mut trailing = None;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
                continue;
            }
            b'"' => {
                i += 1;
                while *bytes.get(i)? != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'/' => {
                let start = i;
                match bytes.get(i + 1)? {
                    b'/' => {
                        i += 2;
                        while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                            i += 1;
                        }
                    }
                    b'*' => {
                        i += 2;
                        while bytes.get(i..i + 2)? != b"*/" {
                            i += 1;
                        }
                        i += 2;
                    }
                    _ => return None,
                }
                bytes[start..i].fill(b' ');
                continue;
            }
            b'}' | b']' => {
                if let Some(position) = trailing {
                    bytes[position] = b' ';
                }
            }
            _ => {}
        }
        trailing =
            (c == b',' && !matches!(last, None | Some(b'[' | b'{' | b',' | b':'))).then_some(i);
        last = Some(c);
        i += 1;
    }
    serde_json::from_slice(&bytes).ok()
}

impl Layout {
    fn read(text: &str) -> Option<Self> {
        let cfg = parse_config(text)?;
        let options = cfg.options;
        if cfg.extends.is_some()
            || cfg.references.is_some()
            || options.no_emit
            || options.emit_declaration_only
            || options.allow_js
            || options.out_file.is_some()
        {
            return None;
        }
        let root = folder(&options.root_dir)?;
        let out = folder(&options.out_dir)?;
        if root.starts_with(&out) {
            return None;
        }
        let include = cfg.include.unwrap_or_else(|| {
            if cfg.files.is_none() {
                vec!["**/*".into()]
            } else {
                vec![]
            }
        });
        let files = cfg
            .files
            .unwrap_or_default()
            .into_iter()
            .map(|f| f.strip_prefix("./").unwrap_or(&f).to_owned())
            .collect();
        Some(Self {
            root,
            out,
            files,
            include: globs(&include)?,
            exclude: globs(&cfg.exclude)?,
            jsx: options.jsx,
        })
    }

    fn emitted(&self, file: &str) -> Option<String> {
        let relative = file.strip_prefix(&self.root)?;
        let (stem, extension) = relative.rsplit_once('.')?;
        if stem.ends_with(".d") || file.starts_with(&self.out) {
            return None;
        }
        let js = match extension {
            "ts" => "js",
            "mts" => "mjs",
            "cts" => "cjs",
            "tsx" => match self.jsx.as_deref()? {
                "preserve" => "jsx",
                "react" | "react-jsx" | "react-jsxdev" | "react-native" => "js",
                _ => return None,
            },
            _ => return None,
        };
        if !self.files.contains(file)
            && (!self.include.is_match(file) || self.exclude.is_match(file))
        {
            return None;
        }
        Some(format!("{}{stem}.{js}", self.out))
    }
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
    outputs: BTreeMap<String, Option<String>>,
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
    outputs,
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

    pub fn workspace_target(&self, file: &str, name: &str) -> Option<String> {
        self.workspace.target(file, name)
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
        let mut swift_budget = 100_000usize;
        let mut budget = 1_000_000usize;
        let mut bytes = 64 * 1024 * 1024usize;
        for (path, text) in sources.iter().filter(|(p, _)| metadata(p)) {
            if path.ends_with("package.json") || python_manifest(path) {
                continue;
            }
            let dir = prefix(path);
            if xcodegen(path) {
                build.swift.add(dir, text, sources, &mut swift_budget)?;
                continue;
            }
            if path.ends_with("Cargo.toml") {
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
                continue;
            }
            let Some(layout) = Layout::read(text) else {
                continue;
            };
            let start = format!("{dir}{}", layout.root);
            for (file, _) in sources
                .range(start.clone()..)
                .take_while(|(p, _)| p.starts_with(&start))
            {
                budget = budget
                    .checked_sub(1)
                    .ok_or("too many build mapping candidates")?;
                if let Some(name) = layout.emitted(&file[dir.len()..]) {
                    bytes = bytes
                        .checked_sub(file.len() + dir.len() + name.len())
                        .ok_or("excessive build mappings")?;
                    build
                        .outputs
                        .entry(format!("{dir}{name}"))
                        .and_modify(|v| {
                            if v.as_ref() != Some(file) {
                                *v = None;
                            }
                        })
                        .or_insert_with(|| Some(file.clone()));
                }
            }
        }
        Ok(build)
    }

    /// The source that an import leads to. Behind a link that is where it ends.
    pub fn resolve(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
        let path = self.named(file, name, known)?;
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
            return self
                .workspace_target(file, name)
                .filter(|p| known.contains(p));
        }
        // Node reads a file before the manifest of a folder, and that before an index.
        imports::module(file, name, known)
            .or_else(|| {
                let manifest = imports::join(&imports::relative(file, name)?, "package.json");
                let main = self.main(file, name)?;
                imports::resolve(&manifest, main, known)
                    .or_else(|| self.output(&manifest, main, known))
            })
            .or_else(|| imports::index(file, name, known))
            .or_else(|| self.output(file, name, known))
    }

    /// The entry file that the manifest of an imported folder names.
    pub fn main(&self, file: &str, name: &str) -> Option<&str> {
        let folder = imports::relative(file, name).filter(|_| name.starts_with('.'))?;
        self.mains.get(&folder).map(String::as_str)
    }

    fn output(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
        let source = self.outputs.get(&imports::relative(file, name)?)?.as_ref();
        source.filter(|path| known.contains(*path)).cloned()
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
    fn jsonc_layout_filters_and_preserves_relative_subdirectories() {
        let layout = Layout::read(
            r#"{
            "$schema":"https://example.invalid/*/,}",
            // local files
            "compilerOptions":{"rootDir":"./src/","outDir":"dist","jsx":"preserve",},
            "files":["./src/ignored/forced.ts",],
            "include":["src/**/*"],"exclude":["src/ignored"], /* trailing */
        }"#,
        )
        .unwrap();
        for (src, out) in [
            ("a/b.ts", "a/b.js"),
            ("x.mts", "x.mjs"),
            ("x.cts", "x.cjs"),
            ("item.tsx", "item.jsx"),
            ("ignored/forced.ts", "ignored/forced.js"),
        ] {
            assert_eq!(
                layout.emitted(&format!("src/{src}")),
                Some(format!("dist/{out}"))
            );
        }
        for file in [
            "src/ignored/other.ts",
            "src/a.d.ts",
            "src/a.d.cts",
            "src/a.d.mts",
            "outside.ts",
            "src/a.js",
        ] {
            assert_eq!(layout.emitted(file), None);
        }
    }

    #[test]
    fn skip_unsupported_or_malformed_layouts() {
        for option in [
            r#""noEmit":true"#,
            r#""emitDeclarationOnly":true"#,
            r#""outFile":"bundle.js""#,
            r#""allowJs":true"#,
            r#""noEmit":tr/**/ue"#,
        ] {
            assert!(
                Layout::read(&format!(
                    r#"{{"compilerOptions":{{"rootDir":"src","outDir":"dist",{option}}}}}"#
                ))
                .is_none()
            );
        }
        for field in [
            r#""extends":"base""#,
            r#""references":[]"#,
            r#""include":["../**/*"]"#,
            r#""files":[,]"#,
            "/*",
        ] {
            assert!(
                Layout::read(&format!(
                    r#"{{"compilerOptions":{{"rootDir":"src","outDir":"dist"}},{field}}}"#
                ))
                .is_none()
            );
        }
        for path in ["../other", "/abs", "src/../other", "", "C:/src"] {
            assert!(folder(path).is_none());
        }
        assert!(Layout::read(r#"{"compilerOptions":{"outDir":"dist"}}"#).is_none());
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
            "lib/out/c.js",
            "outside/src/a.ts",
        ] {
            sources.insert(file.into(), String::new());
        }
        let build = Build::from_sources(&sources).unwrap();
        let paths = sources.keys().cloned().collect();
        let target = |name| build.resolve("lib/test/app.mjs", name, &paths);
        assert_eq!(target("../out/a.js").as_deref(), Some("lib/src/a.ts"));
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
