//! What a manifest says about the targets, features and dependencies of a
//! package. Nothing here asks Cargo or reads another package from a registry.
use super::Work;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Manifest {
    pub package: Option<Package>,
    pub lib: Option<Target>,
    pub bin: Vec<Target>,
    pub example: Vec<Target>,
    pub test: Vec<Target>,
    pub bench: Vec<Target>,
    pub features: BTreeMap<String, Vec<String>>,
    pub workspace: Option<Workspace>,
    pub lints: Lints,
    #[serde(flatten)]
    pub tables: Tables,
    target: BTreeMap<String, Tables>,
    patch: BTreeMap<String, BTreeMap<String, Dependency>>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Tables {
    pub dependencies: BTreeMap<String, Dependency>,
    #[serde(alias = "dev_dependencies")]
    pub dev_dependencies: BTreeMap<String, Dependency>,
    #[serde(alias = "build_dependencies")]
    pub build_dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) struct Package {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub build: Option<Build>,
    resolver: Option<String>,
    /// A year, or a table if the workspace says it.
    edition: Option<toml::Value>,
    #[serde(default = "yes")]
    pub autolib: bool,
    #[serde(default = "yes")]
    pub autobins: bool,
    #[serde(default = "yes")]
    pub autoexamples: bool,
    #[serde(default = "yes")]
    pub autotests: bool,
    #[serde(default = "yes")]
    pub autobenches: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Build {
    Used(bool),
    Path(String),
    Paths(Vec<String>),
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Target {
    pub name: Option<String>,
    pub path: Option<String>,
    pub required_features: Vec<String>,
    #[serde(alias = "proc_macro")]
    proc_macro: bool,
    #[serde(alias = "crate_type")]
    crate_type: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Dependency {
    Version(#[allow(dead_code)] String),
    Table(Table),
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct Table {
    pub optional: bool,
    /// The workspace says the rest.
    pub workspace: bool,
    /// Its real name, if the code calls it something else.
    pub package: Option<String>,
    pub path: Option<String>,
    pub features: Vec<String>,
    #[serde(alias = "default_features")]
    pub default_features: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Workspace {
    pub lints: Lints,
    pub dependencies: BTreeMap<String, Dependency>,
    resolver: Option<String>,
    exclude: Vec<String>,
    package: Shared,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Shared {
    edition: Option<toml::Value>,
}

/// What a package needs another one for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    /// The code of its library and programs.
    Code,
    /// The script that runs before a build of it.
    Script,
    /// Its tests, examples and benchmarks.
    Tests,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Lints {
    pub workspace: bool,
    rust: BTreeMap<String, toml::Value>,
}

impl Dependency {
    pub fn table(&self) -> Option<&Table> {
        match self {
            Self::Version(_) => None,
            Self::Table(table) => Some(table),
        }
    }

    fn optional(&self) -> bool {
        self.table().is_some_and(|table| table.optional)
    }
}

impl Target {
    /// Whether it runs while others compile.
    pub fn compiles(&self) -> bool {
        self.proc_macro || self.crate_type.iter().any(|kind| kind == "proc-macro")
    }
}

impl Lints {
    fn expected(&self) -> Option<BTreeSet<String>> {
        let list = self.rust.get("unexpected_cfgs");
        let list = list.and_then(|lint| lint.get("check-cfg")?.as_array());
        let mut names = BTreeSet::new();
        for cfg in list.into_iter().flatten().filter_map(toml::Value::as_str) {
            let Some((_, values)) = cfg.split_once("feature") else {
                continue;
            };
            if values.contains("any()") {
                return None;
            }
            names.extend(values.split('"').skip(1).step_by(2).map(str::to_owned));
        }
        Some(names)
    }
}

/// What turning a feature on also turns on.
pub(super) struct Features {
    also: BTreeMap<String, Vec<String>>,
    /// The features that list each entry.
    by: BTreeMap<String, Vec<String>>,
    /// What a feature turns on in a dependency, by the name of that one.
    asks: BTreeMap<String, Vec<(String, String)>>,
    /// The dependencies that only some builds have, by their names in code.
    pub optional: BTreeMap<String, String>,
}

/// Longer than any real name of a feature or a dependency.
const NAME: usize = 256;

impl Manifest {
    pub fn read(text: &str) -> Option<Self> {
        let manifest: Self = toml::from_str(text).ok()?;
        let listed = manifest.features.iter();
        let listed = listed.flat_map(|(name, list)| list.iter().chain([name]));
        let needed = manifest.dependencies().map(|(name, ..)| name);
        let short = listed.chain(needed).all(|name| name.len() <= NAME);
        short.then_some(manifest)
    }

    /// The features that a build may have without a declaration. `None` if
    /// any name can be one.
    pub fn expected(&self, folder: &str, all: &BTreeMap<&str, Self>) -> Option<BTreeSet<String>> {
        if !self.lints.workspace {
            return self.lints.expected();
        }
        let root = workspace(folder, all).and_then(|(_, root)| root.workspace.as_ref());
        root.map_or(Some(BTreeSet::new()), |root| root.lints.expected())
    }

    /// Whether tests and what runs during a build have features of their own.
    /// That depends on the resolver of the workspace.
    pub fn apart(&self, folder: &str, all: &BTreeMap<&str, Self>) -> bool {
        let root = workspace(folder, all).map_or(self, |(_, root)| root);
        let space = root.workspace.as_ref();
        let package = root.package.as_ref();
        let own = package.and_then(|one| one.resolver.as_ref());
        if let Some(version) = space.and_then(|one| one.resolver.as_ref()).or(own) {
            return version != "1";
        }
        let year = package.and_then(|one| one.edition.as_ref());
        let shared = space.and_then(|one| one.package.edition.as_ref());
        let year = year.and_then(|year| year.as_str().or_else(|| shared?.as_str()));
        year.is_some_and(|year| year >= "2021")
    }

    /// The paths of the packages that this one puts in the place of others.
    pub fn patched(&self) -> impl Iterator<Item = &String> {
        let all = self.patch.values().flat_map(BTreeMap::values);
        all.filter_map(|one| one.table()?.path.as_ref())
    }

    /// Every dependency for any system.
    pub fn dependencies(&self) -> impl Iterator<Item = (&String, &Dependency, Part)> {
        let tables = std::iter::once(&self.tables).chain(self.target.values());
        tables.flat_map(|table| {
            let parts = [
                (&table.dependencies, Part::Code),
                (&table.build_dependencies, Part::Script),
                (&table.dev_dependencies, Part::Tests),
            ];
            let all = parts.into_iter();
            all.flat_map(|(list, part)| list.iter().map(move |(name, one)| (name, one, part)))
        })
    }

    /// Everything about the features of a package.
    pub fn features(&self) -> Features {
        let all = self.dependencies();
        let optional = all.filter(|(_, dependency, _)| dependency.optional());
        let optional: BTreeSet<&str> = optional.map(|(name, ..)| name.as_str()).collect();
        let listed = || self.features.values().flatten().map(String::as_str);
        let explicit: BTreeSet<&str> = listed()
            .filter_map(|entry| entry.strip_prefix("dep:"))
            .collect();
        let mut also: BTreeMap<String, Vec<String>> = BTreeMap::new();
        // An optional dependency is a feature too, unless a "dep:" names it.
        for name in optional.iter().filter(|name| !explicit.contains(*name)) {
            also.insert((*name).to_owned(), vec![format!("dep:{name}")]);
        }
        let mut asks: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (name, list) in &self.features {
            let entries = also.entry(name.clone()).or_default();
            for entry in list {
                if let Some((key, feature)) = entry.split_once('/') {
                    let key = key.trim_end_matches('?').to_owned();
                    let asked = asks.entry(name.clone()).or_default();
                    asked.push((key, feature.to_owned()));
                }
                match entry.split_once('/') {
                    // "a?/b" turns nothing on by itself, and nothing is called "a?".
                    Some((name, _)) => entries.extend([name.to_owned(), format!("dep:{name}")]),
                    None => entries.push(entry.clone()),
                }
            }
        }
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, list) in &also {
            for entry in list {
                by.entry(entry.clone()).or_default().push(name.clone());
            }
        }
        // Some systems can have one of these without any feature.
        let some = |name: &String| {
            let mut tables = self.target.values();
            tables.any(|table| table.dependencies.contains_key(name))
        };
        let main = self.tables.dependencies.iter();
        let main = main.filter(|(name, one)| one.optional() && !some(name));
        let optional = main.map(|(name, _)| (name.replace('-', "_"), name.clone()));
        let optional = optional.collect();
        Features {
            also,
            by,
            asks,
            optional,
        }
    }
}

/// The manifest of the workspace that a package is in, with its folder.
pub(super) fn workspace<'a>(
    folder: &'a str,
    all: &'a BTreeMap<&str, Manifest>,
) -> Option<(&'a str, &'a Manifest)> {
    let mut above = std::iter::successors(Some(folder), |at| {
        Some(super::folder(at.strip_suffix('/')?))
    });
    let (at, root) = above.find_map(|at| {
        let root = all.get(at)?;
        root.workspace.as_ref().map(|_| (at, root))
    })?;
    let own = folder[at.len()..].trim_end_matches('/');
    let mut left_out = root.workspace.iter().flat_map(|space| &space.exclude);
    let out = left_out.any(|path| {
        let rest = own.strip_prefix(path.trim_start_matches("./").trim_end_matches('/'));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    (!out).then_some((at, root))
}

impl Features {
    pub fn declared(&self, name: &str) -> bool {
        self.also.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.also.keys().map(String::as_str)
    }

    /// The optional dependencies that a feature brings in by itself.
    pub fn needs(&self, name: &str) -> impl Iterator<Item = &str> {
        let list = self.also.get(name).into_iter().flatten();
        list.filter_map(|entry| entry.strip_prefix("dep:"))
    }

    /// What a feature turns on in a dependency, by the name of that one.
    pub fn asks(&self, name: &str) -> impl Iterator<Item = (&str, &str)> {
        let list = self.asks.get(name).into_iter().flatten();
        list.map(|(key, feature)| (key.as_str(), feature.as_str()))
    }

    /// Every feature that is on when this one is, with itself. `None` if that
    /// takes too long.
    pub fn with<'a>(&'a self, name: &'a str, work: &Work) -> Option<BTreeSet<&'a str>> {
        let mut found = BTreeSet::new();
        found.extend(self.declared(name).then_some(name));
        follow(&self.also, found, work, |entry| self.declared(entry))
    }

    /// The features that turn an entry on, directly or through others.
    pub fn turning_on<'a>(&'a self, entry: &'a str, work: &Work) -> Option<BTreeSet<&'a str>> {
        let mut found = follow(&self.by, BTreeSet::from([entry]), work, |_| true)?;
        // Only a feature can turn itself on.
        if entry.starts_with("dep:") || !self.declared(entry) {
            found.remove(entry);
        }
        Some(found)
    }
}

/// Everything that the lists lead to from some names, with these.
fn follow<'a>(
    lists: &'a BTreeMap<String, Vec<String>>,
    mut found: BTreeSet<&'a str>,
    work: &Work,
    counts: impl Fn(&str) -> bool,
) -> Option<BTreeSet<&'a str>> {
    let mut open: Vec<&str> = found.iter().copied().collect();
    while let Some(name) = open.pop() {
        let list = lists.get(name).map_or(&[][..], Vec::as_slice);
        work.on(STEP * (1 + list.len())).then_some(())?;
        for one in list {
            if counts(one) && found.insert(one) {
                open.push(one);
            }
        }
    }
    Some(found)
}

/// Looking for a name costs as much as some simple steps.
const STEP: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    fn features(text: &str) -> Features {
        Manifest::read(text).unwrap().features()
    }

    fn work() -> Work {
        Work(Work::ALL.into())
    }

    fn turning_on(text: &str, name: &str) -> Vec<String> {
        let features = features(text);
        assert_eq!(features.optional.get(name).unwrap(), name);
        let entry = format!("dep:{name}");
        let on = features.turning_on(&entry, &work()).unwrap();
        on.into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn an_optional_dependency_is_a_feature_unless_another_one_names_it() {
        let implicit = r#"
            [dependencies]
            serde = { version = "1", optional = true }
            log = "0.4"
            [features]
            default = ["std"]
            std = ["serde/std"]
            weak = ["serde?/rc"]
            all = ["default", "serde"]
        "#;
        assert!(features(implicit).declared("serde"));
        assert!(!features(implicit).declared("log"));
        assert_eq!(
            turning_on(implicit, "serde"),
            ["all", "default", "serde", "std"]
        );
        let explicit = r#"
            [dependencies]
            serde = { version = "1", optional = true }
            [features]
            json = ["dep:serde"]
        "#;
        assert!(!features(explicit).declared("serde"));
        assert_eq!(turning_on(explicit, "serde"), ["json"]);
        let more = format!("{explicit}\nstd = [\"serde/std\"]\nweak = [\"serde?/std\"]");
        assert_eq!(turning_on(&more, "serde"), ["json", "std"]);
    }

    #[test]
    fn a_dependency_that_some_builds_have_anyway_is_not_judged() {
        for text in [
            // Only on some systems.
            "[target.'cfg(unix)'.dependencies]\nnix = { version = \"1\", optional = true }",
            // Always there on some of them.
            "[dependencies]\nnix = { version = \"1\", optional = true }\n[target.x.dependencies]\nnix = \"1\"",
            // For a build script.
            "[build-dependencies]\nnix = { version = \"1\", optional = true }",
        ] {
            assert!(features(text).declared("nix"), "{text}");
            assert!(features(text).optional.is_empty(), "{text}");
        }
        // What a script always has does not help the code.
        let both = "[dependencies]\nnix = { version = \"1\", optional = true }\n[build-dependencies]\nnix = \"1\"";
        assert_eq!(turning_on(both, "nix"), ["nix"]);
    }

    #[test]
    fn older_names_of_the_keys_still_count() {
        let text = "[lib]\nproc_macro = true\n[dependencies]\na = { path = \"a\", default_features = false }\n[dev_dependencies]\nb = \"1\"\n[build_dependencies]\nc = \"1\"";
        let old = Manifest::read(text).unwrap();
        assert!(old.lib.as_ref().unwrap().compiles());
        let a = old.tables.dependencies["a"].table().unwrap();
        assert_eq!(a.default_features, Some(false));
        let names = old.dependencies().map(|(name, _, part)| match part {
            Part::Code => format!("{name} for code"),
            Part::Script => format!("{name} for the script"),
            Part::Tests => format!("{name} for tests"),
        });
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["a for code", "c for the script", "b for tests"]
        );
        let kind = "[lib]\ncrate_type = [\"proc-macro\"]";
        assert!(Manifest::read(kind).unwrap().lib.unwrap().compiles());
    }

    #[test]
    fn a_workspace_has_the_packages_below_it_that_it_does_not_leave_out() {
        for exclude in ["a", "./a", "a/", "./a/"] {
            let root = format!("[workspace]\nexclude = [\"{exclude}\"]");
            let all = BTreeMap::from([("", Manifest::read(&root).unwrap())]);
            for (folder, inside) in [
                ("a/", false),
                ("a/b/", false),
                ("ab/", true),
                ("b/a/", true),
            ] {
                let found = workspace(folder, &all).is_some();
                assert_eq!(found, inside, "{folder} without {exclude}");
            }
        }
    }

    #[test]
    fn a_name_that_nobody_would_write_is_refused() {
        for (length, count) in [(NAME, 1), (NAME + 1, 0)] {
            let name = "a".repeat(length);
            for text in [
                format!("[features]\n{name} = []"),
                format!("[features]\nb = [\"{name}\"]"),
                format!("[dependencies]\n{name} = \"1\""),
            ] {
                assert_eq!(Manifest::read(&text).iter().count(), count, "{text}");
            }
        }
    }

    #[test]
    fn a_feature_turns_on_what_it_lists() {
        let text = "[features]\na = [\"b\"]\nb = [\"c\", \"dep:x\", \"y/z\"]\nc = [\"a\"]\nd = []";
        let features = features(text);
        let with = |name| features.with(name, &work()).unwrap();
        assert_eq!(with("a"), BTreeSet::from(["a", "b", "c"]));
        assert_eq!(with("d"), BTreeSet::from(["d"]));
        assert!(with("e").is_empty());
        let on = |name| features.turning_on(name, &work()).unwrap();
        assert_eq!(on("dep:x"), BTreeSet::from(["a", "b", "c"]));
        assert_eq!(on("d"), BTreeSet::from(["d"]));
        assert!(on("dep:z").is_empty());
        // There is an end to the work that a manifest can ask for.
        assert_eq!(features.with("a", &Work(20.into())), None);
    }

    #[test]
    fn a_lint_can_expect_features_that_are_not_declared() {
        let lints = |text: &str| Manifest::read(text).unwrap().expected("", &BTreeMap::new());
        let named = "[lints.rust]\nunexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(loom)', 'cfg(feature, values(\"a\", \"b-c\"))'] }";
        let names = lints(named).unwrap();
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["a", "b-c"]);
        let any = "[lints.rust]\nunexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(feature, values(any()))'] }";
        assert_eq!(lints(any), None);
        assert_eq!(
            lints("[lints.rust]\nunexpected_cfgs = \"allow\""),
            Some(BTreeSet::new())
        );
        assert_eq!(lints(""), Some(BTreeSet::new()));
    }
}
