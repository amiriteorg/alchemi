use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stack {
    Rust,
    Javascript,
    Typescript,
    Python,
    SwiftPackage,
    XcodeProject,
    Cocoapods,
}

#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "Document")]
pub struct Config {
    pub disabled_rules: Vec<String>,
    pub stacks: BTreeSet<Stack>,
    pub required_route_guard: Option<String>,
    pub jest_globals: BTreeMap<String, String>,
}

// Keep the legacy spelling distinguishable from an explicitly empty v2 project.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: Option<u32>,
    disabled_rules: Option<Vec<String>>,
    #[serde(default, deserialize_with = "section")]
    project: Option<Project>,
    #[serde(default, deserialize_with = "section")]
    privacy: Option<Privacy>,
    #[serde(default, deserialize_with = "section")]
    sandbox: Option<Sandbox>,
}

// Derived structs also accept positional sequences. Config sections must be tables.
fn section<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    toml::Table::deserialize(d)?
        .try_into()
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Project {
    stacks: Vec<String>,
    jest_globals: BTreeMap<String, String>,
    required_route_guard: Option<String>,
    disabled_rules: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Privacy {
    telemetry: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sandbox {
    network: String,
}

impl TryFrom<Document> for Config {
    type Error = &'static str;

    fn try_from(doc: Document) -> Result<Self, Self::Error> {
        match doc.version {
            None if doc.project.is_none() && doc.privacy.is_none() && doc.sandbox.is_none() => {
                return Ok(Self {
                    disabled_rules: doc.disabled_rules.unwrap_or_default(),
                    ..Self::default()
                });
            }
            None => return Err("project, privacy and sandbox require version = 2"),
            Some(2) if doc.disabled_rules.is_some() => {
                return Err("move disabled_rules into [project] for version 2");
            }
            Some(2) => {}
            Some(_) => return Err("unsupported configuration version"),
        }
        if doc.privacy.is_some_and(|p| p.telemetry) {
            return Err("telemetry must be false");
        }
        if doc.sandbox.is_some_and(|s| s.network != "off") {
            return Err("sandbox network must be off");
        }
        let project = doc.project.unwrap_or_default();
        if let Some(guard) = &project.required_route_guard
            && !Self::valid_route_guard(guard)
        {
            return Err("required_route_guard must be a simple ASCII middleware name");
        }
        const GLOBALS: [&str; 5] = ["describe", "test", "it", "fit", "fdescribe"];
        if project.jest_globals.len() > 32
            || project.jest_globals.iter().any(|(alias, target)| {
                !Self::valid_identifier(alias)
                    || alias == "require"
                    || GLOBALS.contains(&alias.as_str())
                    || !GLOBALS.contains(&target.as_str())
            })
        {
            return Err("invalid project.jest_globals alias, target or count");
        }
        let mut stacks = BTreeSet::new();
        for name in project.stacks {
            let stack = toml::Value::String(name)
                .try_into::<Stack>()
                .map_err(|_| "unknown project stack")?;
            if !stacks.insert(stack) {
                return Err("duplicate project stack");
            }
        }
        Ok(Self {
            disabled_rules: project.disabled_rules,
            required_route_guard: project.required_route_guard,
            jest_globals: project.jest_globals,
            stacks,
        })
    }
}

impl Config {
    pub fn valid_route_guard(guard: &str) -> bool {
        Self::valid_identifier(guard)
    }

    fn valid_identifier(name: &str) -> bool {
        (1..=128).contains(&name.len())
            && name.bytes().enumerate().all(|(i, c)| {
                c.is_ascii_alphabetic() || matches!(c, b'_' | b'$') || (i > 0 && c.is_ascii_digit())
            })
    }

    pub fn same_policy(&self, other: &Self) -> bool {
        self.disabled_rules == other.disabled_rules
            && self.required_route_guard == other.required_route_guard
            && self.jest_globals == other.jest_globals
    }

    pub fn jest_identity(&self) -> Option<String> {
        // Sorted identifiers cannot contain either separator. Keep legacy IDs unchanged.
        (!self.jest_globals.is_empty()).then(|| {
            let entries = self
                .jest_globals
                .iter()
                .map(|(alias, name)| format!("{alias}:{name}"))
                .collect::<Vec<_>>();
            format!("jest_globals={}", entries.join(","))
        })
    }

    pub fn guard_identity(&self) -> Option<String> {
        self.required_route_guard
            .as_ref()
            .map(|name| format!("required_route_guard={name}"))
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn template(stacks: &BTreeSet<Stack>) -> Result<String, toml::ser::Error> {
        let stacks = toml::Value::try_from(stacks)?;
        Ok(format!(
            r#"# Alchemi project configuration
version = 2

[project]
# Detected markers are hints. Scans still inspect every supported file.
stacks = {stacks}
# Built-in rule IDs only, for example ["alchemi.quality.debugger"].
disabled_rules = []

[privacy]
# Repository settings cannot enable telemetry.
telemetry = false

[sandbox]
# Runner and image selection stay with the operator.
network = "off"
"#
        ))
    }
}
