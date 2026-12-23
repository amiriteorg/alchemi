//! Resolve only explicitly local package exports. Never consult installed packages.
use crate::imports;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Workspace {
    // Every manifest is a boundary, even when it is malformed or not a member.
    consumers: BTreeMap<String, BTreeSet<String>>,
    packages: BTreeMap<String, Option<Package>>,
}
alchemi_core::heap!(Workspace {
    consumers,
    packages
});

struct Package {
    dir: String,
    exports: BTreeMap<String, String>,
}
alchemi_core::heap!(Package { dir, exports });

const DEPENDENCIES: [&str; 3] = ["dependencies", "devDependencies", "optionalDependencies"];

fn segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn package_name(name: &str) -> bool {
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, package)| segment(scope) && segment(package)),
            None => segment(name),
        }
}

fn member(pattern: &str, dir: &str) -> bool {
    let pattern = pattern
        .strip_prefix("./")
        .unwrap_or(pattern)
        .trim_end_matches('/');
    let mut parts = dir.split('/');
    pattern.split('/').all(|p| {
        parts
            .next()
            .is_some_and(|d| segment(d) && (p == "*" || p == d))
    }) && parts.next().is_none()
}

fn exports(value: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(path) = value.as_str() {
        map.insert(".".into(), path.into());
    } else if let Some(entries) = value.as_object()
        && entries.len() <= 256
        && entries.keys().all(|k| k == "." || k.starts_with("./"))
    {
        for (key, value) in entries {
            if let Some(path) = value.as_str() {
                map.insert(key.clone(), path.into());
            }
        }
    }
    map
}

impl Workspace {
    pub fn read(files: &BTreeMap<String, String>) -> Self {
        let mut workspace = Self::default();
        let Some(root) = files
            .get("package.json")
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        else {
            return workspace;
        };
        let Some(patterns) = root["workspaces"].as_array() else {
            return workspace;
        };
        if patterns.is_empty()
            || patterns.len() > 64
            || !patterns.iter().all(|p| {
                p.as_str().is_some_and(|s| {
                    let path = s.strip_prefix("./").unwrap_or(s).trim_end_matches('/');
                    s.len() <= 256 && path.split('/').all(|part| part == "*" || segment(part))
                })
            })
        {
            return workspace;
        }
        for (path, text) in files {
            let dir = if path == "package.json" {
                ""
            } else if let Some(d) = path.strip_suffix("/package.json") {
                d
            } else {
                continue;
            };
            let deps = workspace.consumers.entry(dir.to_owned()).or_default();
            if !dir.is_empty()
                && !patterns
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|p| member(p, dir))
            {
                continue;
            }
            let Ok(data) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            for section in DEPENDENCIES {
                if let Some(entries) = data[section].as_object() {
                    for (name, version) in entries {
                        if package_name(name)
                            && matches!(
                                version.as_str(),
                                Some("workspace:*" | "workspace:^" | "workspace:~")
                            )
                            && DEPENDENCIES
                                .iter()
                                .all(|k| data[k].get(name).is_none_or(|v| v == version))
                        {
                            deps.insert(name.clone());
                        }
                    }
                }
            }
            if !dir.is_empty()
                && let Some(name) = data["name"].as_str().filter(|s| package_name(s))
            {
                workspace
                    .packages
                    .entry(name.to_owned())
                    .and_modify(|p| *p = None)
                    .or_insert_with(|| {
                        Some(Package {
                            dir: dir.to_owned(),
                            exports: exports(&data["exports"]),
                        })
                    });
            }
        }
        workspace
    }

    pub fn target(&self, file: &str, spec: &str) -> Option<String> {
        if self.packages.is_empty() || spec.len() > 1024 {
            return None;
        }
        let split = spec
            .match_indices('/')
            .nth(usize::from(spec.starts_with('@')));
        let (name, key) = if let Some((at, _)) = split {
            let (name, rest) = spec.split_at(at);
            if !rest[1..].split('/').all(segment) {
                return None;
            }
            (name, format!(".{rest}"))
        } else {
            (spec, ".".to_owned())
        };
        let package = self.packages.get(name)?.as_ref()?;
        let mut path = file;
        for _ in 0..64 {
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            if let Some(deps) = self.consumers.get(dir) {
                if !deps.contains(name) && dir != package.dir {
                    return None;
                }
                let target = package.exports.get(&key)?.strip_prefix("./")?;
                if target.len() > 1024
                    || !target.split('/').all(|p| segment(p) && p != "node_modules")
                    || imports::declaration(target)
                    || !matches!(
                        target.rsplit_once('.')?.1,
                        "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "cjs" | "mjs"
                    )
                {
                    return None;
                }
                return Some(format!("{}/{target}", package.dir));
            }
            if dir.is_empty() {
                break;
            }
            path = dir;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_explicit_local_exports_resolve() {
        let mut files = BTreeMap::from([
            ("package.json".into(), r#"{"workspaces":["./lib/*"],"dependencies":{"@shop/price":"workspace:~"}}"#.into()),
            ("lib/a/package.json".into(), r#"{"name":"@shop/price","exports":{".":"./index.js","./tax":"./tax.ts","./types":"./index.d.ts","./unsafe":"./../x.js","./external":"./node_modules/x.js","./switch":{"default":"./index.js"},"./*":"./*.ts"}}"#.into()),
        ]);
        let ws = Workspace::read(&files);
        let target = |spec| ws.target("src/main.ts", spec);
        assert_eq!(target("@shop/price").as_deref(), Some("lib/a/index.js"));
        assert_eq!(target("@shop/price/tax").as_deref(), Some("lib/a/tax.ts"));
        for spec in [
            "@shop/price/types",
            "@shop/price/unsafe",
            "@shop/price/external",
            "@shop/price/switch",
            "@shop/price/other",
            "@shop/price/../a",
            "@shop/price/",
            "@shop/price//tax",
            "@shop/price/tax?raw",
        ] {
            assert_eq!(target(spec), None, "{spec}");
        }
        files.insert(
            "lib/b/package.json".into(),
            r#"{"name":"@shop/price"}"#.into(),
        );
        assert_eq!(
            Workspace::read(&files).target("test.ts", "@shop/price"),
            None
        );
    }

    #[test]
    fn never_guess_from_a_directory_name_or_registry_version() {
        let mut files = BTreeMap::from([
            (
                "lib/package.json".into(),
                r#"{"name":"lib","exports":"./index.js"}"#.into(),
            ),
            ("lib/nested/package.json".into(), "{".into()),
        ]);
        for manifest in [
            json!({"workspaces":["lib"]}),
            json!({"workspaces":["lib"],"dependencies":{"lib":"*"}}),
            json!({"workspaces":["lib"],"dependencies":{"lib":"workspace:*"},"optionalDependencies":{"lib":"1.0.0"}}),
            json!({"workspaces":["*","!lib"],"dependencies":{"lib":"workspace:*"}}),
            json!({"workspaces":["other/*"],"dependencies":{"lib":"workspace:*"}}),
        ] {
            files.insert("package.json".into(), manifest.to_string());
            let ws = Workspace::read(&files);
            assert_eq!(ws.target("main.ts", "lib"), None);
            assert_eq!(ws.target("lib/nested/test.ts", "lib"), None);
        }
    }
}
