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
    outputs: BTreeMap<String, Option<String>>,
    cargo: BTreeMap<String, Cargo>,
    bin_roots: BTreeSet<String>,
}
alchemi_core::heap!(Build {
    swift,
    python,
    workspace,
    outputs,
    cargo,
    bin_roots
});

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
        build
    }

    fn read_python_roots(&mut self, sources: &Sources) {
        for (path, text) in sources.iter().filter(|(p, _)| python_manifest(p)) {
            self.python.add(prefix(path), text);
        }
    }

    pub fn from_sources(sources: &Sources) -> Result<Self, &'static str> {
        let mut build = Self::from_workspace(sources);
        build.read_python_roots(sources);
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

    pub fn resolve(&self, file: &str, name: &str, known: &BTreeSet<String>) -> Option<String> {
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
        imports::resolve(file, name, known).or_else(|| {
            let output = imports::relative(file, name)?;
            self.outputs
                .get(&output)?
                .as_ref()
                .filter(|p| known.contains(*p))
                .cloned()
        })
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
