//! What tsconfig.json and jsconfig.json files say about names and build
//! outputs. They are only data here. A preset from a registry is no part of a
//! snapshot, so nobody knows what it sets.
use crate::imports::{self, TARGETS, entry, every_file, folders, join, place};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

type Files = BTreeMap<String, String>;

pub(super) fn settings(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let starts = |start| name.starts_with(start);
    (starts("tsconfig") || starts("jsconfig")) && name.ends_with(".json")
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Settings {
    extends: Option<Bases>,
    #[serde(rename = "compilerOptions")]
    options: Options,
    files: Option<Vec<String>>,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
    references: Vec<Reference>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Bases {
    One(String),
    Several(Vec<String>),
}

#[derive(Deserialize)]
struct Reference {
    path: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Options {
    base_url: Option<String>,
    paths: Option<BTreeMap<String, Vec<String>>>,
    root_dir: Option<String>,
    out_dir: Option<String>,
    declaration_dir: Option<String>,
    out_file: Option<String>,
    jsx: Option<String>,
    no_emit: Option<bool>,
    emit_declaration_only: Option<bool>,
    declaration: Option<bool>,
    composite: Option<bool>,
    allow_js: Option<bool>,
    check_js: Option<bool>,
}
alchemi_core::heap!(Options {
    base_url,
    paths,
    root_dir,
    out_dir,
    declaration_dir,
    out_file,
    jsx,
    no_emit,
    emit_declaration_only,
    declaration,
    composite,
    allow_js,
    check_js
});

/// One settings file. Its paths start in its own folder.
struct Config {
    folder: String,
    javascript: bool,
    options: Options,
    files: Option<BTreeSet<String>>,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
    /// This file and all that it extends. The first one with a setting decides.
    chain: Vec<usize>,
    references: Vec<usize>,
}
alchemi_core::heap!(Config {
    folder,
    javascript,
    options,
    files,
    include,
    exclude,
    chain,
    references
});

/// What a build writes into one folder.
struct Output {
    config: usize,
    declarations: bool,
    /// Where its sources can start.
    roots: Vec<String>,
}
alchemi_core::heap!(Output {
    config,
    declarations,
    roots
});

/// Where the settings of a project lead a name.
#[derive(Default)]
pub(super) struct Places {
    /// The first of these that is there counts.
    pub paths: Vec<String>,
    /// Can the name lead to a place that nobody looks at?
    pub open: bool,
    /// Do the settings list the name, or did it only follow a folder?
    pub listed: bool,
    /// Does it stand for one file and not only for a path below a folder?
    pub offered: bool,
}

#[derive(Default)]
pub(super) struct Projects {
    configs: Vec<Config>,
    /// The project of each folder that has one.
    folders: BTreeMap<String, usize>,
    /// The files that belong to another project than the one of their folder.
    files: BTreeMap<String, usize>,
    outputs: BTreeMap<String, Vec<Output>>,
}
alchemi_core::heap!(Projects {
    configs,
    folders,
    files,
    outputs
});

/// TypeScript accepts comments and trailing commas in JSON. Put whitespace in
/// their place. Never join two tokens or change a quoted string.
fn jsonc<T: DeserializeOwned>(text: &str) -> Option<T> {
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

/// A file and all that it extends. The last base replaces what earlier ones say.
fn chain(start: usize, bases: &[Vec<usize>]) -> Vec<usize> {
    let mut chain = vec![];
    let mut next = vec![start];
    while let Some(config) = next.pop() {
        if chain.len() < 32 && !chain.contains(&config) {
            chain.push(config);
            next.extend(&bases[config]);
        }
    }
    chain
}

/// How many comparisons one file is worth when a project lists patterns.
const STEPS: usize = 20_000;

/// Match a list with stars from the front. A star takes as little as it can,
/// and only the last one ever has to take more. Every comparison costs a step
/// and without any left nothing matches.
fn wild<P, T>(
    pattern: &[P],
    text: &[T],
    open: bool,
    steps: &mut usize,
    star: impl Fn(&P) -> bool,
    takes: impl Fn(&T) -> bool,
    same: impl Fn(&P, &T, &mut usize) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut back = None;
    while *steps > 0 {
        *steps -= 1;
        if p == pattern.len() && (open || t == text.len()) {
            return true;
        }
        if pattern.get(p).is_some_and(&star) {
            p += 1;
            back = Some((p, t));
        } else if p < pattern.len() && t < text.len() && same(&pattern[p], &text[t], steps) {
            p += 1;
            t += 1;
        } else {
            match back {
                Some((after, from)) if text.get(from).is_some_and(&takes) => {
                    back = Some((after, from + 1));
                    (p, t) = (after, from + 1);
                }
                _ => return false,
            }
        }
    }
    false
}

/// Does a pattern of `include` or `exclude` cover this file?
fn covers(pattern: &str, file: &str, exclude: bool, steps: &mut usize) -> bool {
    let mut parts: Vec<_> = pattern.split('/').filter(|part| !part.is_empty()).collect();
    let folders = |part: &&str| *part == "**";
    if !exclude {
        // A folder stands for all that is in it, but never as `src/**`.
        match parts.last() {
            Some(last) if folders(last) => return false,
            Some(last) if last.contains(['.', '*', '?']) => {}
            _ => parts.extend(["**", "*"]),
        }
    }
    let file: Vec<_> = file.split('/').collect();
    // An exclusion covers these as well.
    let own = |name: &&str| {
        exclude || !matches!(*name, "node_modules" | "bower_components" | "jspm_packages")
    };
    let hidden = |name: &&str| !exclude && name.starts_with('.');
    let same = |part: &&str, name: &&str, steps: &mut usize| {
        // Nothing at the start stands for the dot of a hidden name.
        let part = match part.as_bytes() {
            [b'?', ..] if hidden(name) => return false,
            [b'*', rest @ ..] if hidden(name) => rest,
            part => part,
        };
        let (star, any) = (|p: &u8| *p == b'*', |_: &u8| true);
        let one = |p: &u8, c: &u8, _: &mut usize| *p == b'?' || p == c;
        let literal = !part.iter().any(|p| matches!(p, b'*' | b'?'));
        (literal || own(name)) && wild(part, name.as_bytes(), false, steps, star, any, one)
    };
    let plain = |name: &&str| own(name) && !hidden(name);
    wild(&parts, &file, exclude, steps, folders, plain, same)
}

/// The folder that all files of a pattern are in, as far as its text tells.
fn literal(path: &str) -> String {
    let end = path.find(['*', '?']).unwrap_or(path.len());
    let start = &path[..end];
    let last = start.rsplit('/').next().unwrap_or(start);
    if end == path.len() && !last.is_empty() && !last.contains('.') {
        return format!("{path}/");
    }
    start[..start.len() - last.len()].to_owned()
}

/// The folder that two others are in.
fn common(a: &str, b: &str) -> String {
    let ends = a.match_indices('/').map(|(n, _)| &a[..=n]);
    let shared = ends.take_while(|end| b.starts_with(end)).last();
    shared.unwrap_or_default().to_owned()
}

/// Keep a slash at the end, since it asks for a folder and not for a file.
fn slash(path: String, text: &str) -> String {
    if text.ends_with('/') {
        join(&path, "")
    } else {
        path
    }
}

/// What an output can be written from.
fn inputs(output: &str, declarations: bool, keeps_jsx: bool) -> Vec<String> {
    let kinds: &[(&str, &[&str])] = match (declarations, keeps_jsx) {
        (true, _) => &[
            (".d.ts", &["ts", "tsx", "js", "jsx"]),
            (".d.mts", &["mts", "mjs"]),
            (".d.cts", &["cts", "cjs"]),
        ],
        (false, true) => &[
            (".js", &["ts", "js"]),
            (".jsx", &["tsx", "jsx"]),
            (".mjs", &["mts", "mjs"]),
            (".cjs", &["cts", "cjs"]),
        ],
        (false, false) => &[
            (".js", &["ts", "tsx", "js", "jsx"]),
            (".mjs", &["mts", "mjs"]),
            (".cjs", &["cts", "cjs"]),
        ],
    };
    let mut kinds = kinds.iter();
    let found = kinds.find_map(|(end, from)| Some((output.strip_suffix(end)?, from)));
    let Some((stem, from)) = found.filter(|(stem, _)| !stem.ends_with(".d")) else {
        return vec![];
    };
    from.iter().map(|end| format!("{stem}.{end}")).collect()
}

fn script(file: &str) -> bool {
    let end = file.rsplit_once('.').map(|(_, end)| end);
    matches!(end, Some("js" | "jsx" | "mjs" | "cjs"))
}

impl Projects {
    pub fn read(sources: &Files) -> Self {
        let mut projects = Self::default();
        let mut index = BTreeMap::new();
        let mut links = vec![];
        for (path, text) in sources.iter().filter(|(path, _)| settings(path)) {
            let at = projects.configs.len();
            let folder = folders(path).next().unwrap_or_default();
            let name = &path[folder.len()..];
            // One that can't be read is still the project of its folder.
            let settings: Settings = jsonc(text).unwrap_or_default();
            let listed = |files: Vec<String>| {
                let files = files.iter().filter_map(|file| place(folder, file));
                files.collect()
            };
            index.insert(path.as_str(), at);
            if matches!(name, "tsconfig.json" | "jsconfig.json") {
                // With both in a folder, tsconfig.json comes last and wins.
                projects.folders.insert(folder.into(), at);
            }
            links.push((settings.extends, settings.references));
            projects.configs.push(Config {
                folder: folder.into(),
                javascript: name.starts_with('j'),
                options: settings.options,
                files: settings.files.map(listed),
                include: settings.include,
                exclude: settings.exclude,
                chain: vec![],
                references: vec![],
            });
        }
        let find = |folder: &str, name: &str| {
            let path = place(folder, name)?;
            let exact = index.get(path.as_str());
            let named = || index.get(format!("{path}.json").as_str());
            exact.or_else(named).copied()
        };
        let bases: Vec<_> = links
            .iter()
            .zip(&projects.configs)
            .map(|((extends, _), config)| {
                let names = match extends {
                    None => &[],
                    Some(Bases::One(name)) => std::slice::from_ref(name),
                    Some(Bases::Several(names)) => names.as_slice(),
                };
                let own = |name: &&String| name.starts_with("./") || name.starts_with("../");
                let names = names.iter().take(32).filter(own);
                let bases = names.filter_map(|name| find(&config.folder, name));
                bases.collect::<Vec<_>>()
            })
            .collect();
        for (at, (_, references)) in links.iter().enumerate() {
            let config = &mut projects.configs[at];
            let found = references.iter().take(256).filter_map(|reference| {
                let inner = format!("{}/tsconfig.json", reference.path);
                find(&config.folder, &inner).or_else(|| find(&config.folder, &reference.path))
            });
            config.references = found.collect();
            config.chain = chain(at, &bases);
        }
        for config in 0..projects.configs.len() {
            for (folder, output) in projects.emits(config) {
                let outputs = projects.outputs.entry(folder).or_default();
                if outputs.len() < 8 {
                    outputs.push(output);
                }
            }
        }
        projects.assign(sources, 2_000 * STEPS);
        projects
    }

    /// The first value of a setting, and the file that has it.
    fn find<'a, T>(
        &'a self,
        config: usize,
        pick: impl Fn(&'a Config) -> Option<T>,
    ) -> Option<(&'a Config, T)> {
        let chain = self.configs[config].chain.iter();
        let mut chain = chain.map(|&at| &self.configs[at]);
        chain.find_map(|config| Some((config, pick(config)?)))
    }

    fn is(&self, config: usize, pick: impl Fn(&Options) -> Option<bool>) -> bool {
        let found = self.find(config, |config| pick(&config.options));
        found.is_some_and(|(_, on)| on)
    }

    /// A path from the settings. It can start in the folder of the project
    /// that extends them.
    fn path(&self, config: usize, from: &Config, path: &str) -> Option<String> {
        let Some(rest) = path.strip_prefix("${configDir}") else {
            return place(&from.folder, path);
        };
        place(&self.configs[config].folder, rest.trim_start_matches('/'))
    }

    /// The folder that a setting names. `Some(None)` is outside of the project.
    fn folder(
        &self,
        config: usize,
        pick: impl Fn(&Options) -> Option<&String>,
    ) -> Option<Option<String>> {
        let (from, path) = self.find(config, |config| pick(&config.options))?;
        let path = self.path(config, from, path);
        let end = |path: String| if path.is_empty() { path } else { path + "/" };
        Some(path.map(end))
    }

    /// The folders that a build writes into.
    fn emits(&self, config: usize) -> Vec<(String, Output)> {
        let bundle = self.find(config, |config| config.options.out_file.as_ref());
        if self.is(config, |o| o.no_emit) || bundle.is_some() {
            return vec![];
        }
        let all = self.folder(config, |o| o.out_dir.as_ref());
        let types = self.folder(config, |o| o.declaration_dir.as_ref());
        let typed = self.is(config, |o| o.declaration) || self.is(config, |o| o.composite);
        let types = types.or_else(|| all.clone()).filter(|_| typed);
        let code = all.filter(|_| !self.is(config, |o| o.emit_declaration_only));
        let roots = self.roots(config);
        let folders = [(code, false), (types, true)];
        let outputs = folders.into_iter().filter_map(|(folder, declarations)| {
            let output = Output {
                config,
                declarations,
                roots: roots.clone(),
            };
            Some((folder.flatten()?, output))
        });
        outputs.collect()
    }

    /// The folder that a build maps to its output. Without a `rootDir` that is
    /// the folder of the project or the one that all of its inputs share.
    fn roots(&self, config: usize) -> Vec<String> {
        if let Some(root) = self.folder(config, |o| o.root_dir.as_ref()) {
            return root.into_iter().collect();
        }
        let own = self.configs[config].folder.clone();
        if self.is(config, |o| o.composite) {
            return vec![own];
        }
        let files = self.find(config, |config| config.files.as_ref());
        let files = files.into_iter().flat_map(|(_, files)| files).cloned();
        let include = self.find(config, |config| config.include.as_ref());
        let include = include.into_iter().flat_map(|(from, patterns)| {
            let paths = patterns.iter();
            paths.filter_map(|pattern| self.path(config, from, pattern))
        });
        let folders = files.chain(include).map(|path| literal(&path));
        let shared = folders.reduce(|a, b| common(&a, &b));
        let shared = shared.filter(|shared| *shared != own);
        [Some(own), shared].into_iter().flatten().collect()
    }

    /// Does a project have this file?
    fn has(&self, config: usize, file: &str, steps: &mut usize) -> bool {
        let files = self.find(config, |config| config.files.as_ref());
        if files.is_some_and(|(_, files)| files.contains(file)) {
            return true;
        }
        let scripts = self.configs[config].javascript
            || self.is(config, |o| o.allow_js)
            || self.is(config, |o| o.check_js);
        if script(file) && !scripts {
            return false;
        }
        let any = |from: &Config, patterns: &[String], exclude, steps: &mut usize| {
            let mut patterns = patterns.iter().filter(|pattern| !pattern.is_empty());
            patterns.any(|pattern| {
                let path = self.path(config, from, pattern);
                path.is_some_and(|path| covers(&path, file, exclude, steps))
            })
        };
        let included = match self.find(config, |config| config.include.as_ref()) {
            Some((from, patterns)) => any(from, patterns, false, steps),
            None => {
                let all = format!("{}**/*", self.configs[config].folder);
                files.is_none() && covers(&all, file, false, steps)
            }
        };
        let left_out = match self.find(config, |config| config.exclude.as_ref()) {
            Some((from, patterns)) => included && any(from, patterns, true, steps),
            None => {
                let code = self.folder(config, |o| o.out_dir.as_ref());
                let types = self.folder(config, |o| o.declaration_dir.as_ref());
                let mut outputs = [code, types].into_iter().flatten().flatten();
                outputs.any(|folder| file.starts_with(&folder))
            }
        };
        included && !left_out && *steps > 0
    }

    /// An editor looks for the project of a file among those that the nearest
    /// one refers to. That can take many patterns, so settle it once.
    fn assign(&mut self, sources: &Files, mut budget: usize) {
        let refers = |config: &Config| !config.references.is_empty();
        if !self.configs.iter().any(refers) {
            return;
        }
        for file in sources.keys().filter(|file| imports::web(file)) {
            let near = folders(file).find_map(|folder| self.folders.get(folder));
            let Some(&near) = near.filter(|&&near| refers(&self.configs[near])) else {
                continue;
            };
            let mut projects = vec![near];
            let mut at = 0;
            while let Some(&config) = projects.get(at) {
                let mut steps = STEPS.min(budget);
                budget -= steps;
                let has = self.has(config, file, &mut steps);
                budget += steps;
                if has {
                    if config != near {
                        self.files.insert(file.clone(), config);
                    }
                    break;
                }
                for &next in &self.configs[config].references {
                    if projects.len() < 256 && !projects.contains(&next) {
                        projects.push(next);
                    }
                }
                at += 1;
            }
            if budget == 0 {
                return;
            }
        }
    }

    fn of(&self, file: &str) -> Option<usize> {
        let near = || folders(file).find_map(|folder| self.folders.get(folder));
        self.files.get(file).or_else(near).copied()
    }

    /// Where the settings for a file lead a name that is no path. A name that
    /// `paths` lists never leads to the folder of `baseUrl` as well.
    pub fn places(&self, file: &str, name: &str) -> Places {
        let Some(config) = self.of(file) else {
            return Places::default();
        };
        self.listed(config, name).unwrap_or_else(|| {
            let base = self.folder(config, |o| o.base_url.as_ref()).flatten();
            let path = base.and_then(|base| place(&base, name));
            Places {
                paths: path.into_iter().map(|path| slash(path, name)).collect(),
                ..Default::default()
            }
        })
    }

    fn listed(&self, config: usize, name: &str) -> Option<Places> {
        let (from, paths) = self.find(config, |config| config.options.paths.as_ref())?;
        let (targets, star) = entry(paths, name, 0)?;
        let offered = star.is_none() || !targets.iter().any(|target| every_file(target));
        let base = self.folder(config, |o| o.base_url.as_ref());
        let paths = targets.iter().take(TARGETS).filter_map(|target| {
            let target = match star {
                // TypeScript keeps a star that stands for nothing.
                Some(star) if !star.is_empty() => &target.replacen('*', star, 1),
                _ => target,
            };
            let path = match &base {
                Some(base) if !target.starts_with('$') => place(base.as_ref()?, target),
                _ => self.path(config, from, target),
            };
            path.map(|path| slash(path, target))
        });
        let paths: Vec<_> = paths.collect();
        Some(Places {
            open: paths.len() < targets.len(),
            paths,
            listed: true,
            offered,
        })
    }

    /// The source that a build writes this file from, if only one fits.
    pub fn source(&self, path: &str, known: &BTreeSet<String>) -> Option<String> {
        if self.outputs.is_empty() {
            return None;
        }
        let mut found = None;
        let mut looks = 0;
        for folder in folders(path) {
            for output in self.outputs.get(folder).into_iter().flatten() {
                let jsx = self.find(output.config, |config| config.options.jsx.as_ref());
                let keeps = jsx.is_some_and(|(_, mode)| mode == "preserve");
                for input in inputs(&path[folder.len()..], output.declarations, keeps) {
                    for root in &output.roots {
                        let file = format!("{root}{input}");
                        if !known.contains(&file) || found.as_ref() == Some(&file) {
                            continue;
                        }
                        looks += 1;
                        if looks > 16 {
                            return None;
                        }
                        let has = self.has(output.config, &file, &mut { STEPS });
                        if has && found.replace(file).is_some() {
                            return None;
                        }
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests;
