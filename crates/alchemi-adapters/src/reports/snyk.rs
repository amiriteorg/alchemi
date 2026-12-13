//! Validate an offline npm export against the corresponding lockfile graph.
use super::{Failures, Match, Reports, decode, valid_id};
use alchemi_core::{
    Category, Severity,
    dependency::{Dependency, Project},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    marker::PhantomData,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Export {
    #[serde(flatten)]
    failures: Failures,
    package_manager: String,
    target_file: String,
    severity_threshold: Option<String>,
    ok: bool,
    dependency_count: usize,
    unique_count: Option<usize>,
    vulnerabilities: Vec<Advisory>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Advisory {
    id: String,
    package_name: String,
    version: String,
    severity: String,
    from: Vec<String>,
    #[serde(default)]
    fixed_in: BTreeSet<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

// Repeated keys could otherwise silently replace a package or dependency edge.
fn unique<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Map<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Map<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a unique package map")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = input.next_entry()? {
                if out.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate package key"));
                }
            }
            Ok(out)
        }
    }
    d.deserialize_map(Map(PhantomData))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lock {
    lockfile_version: u32,
    #[serde(deserialize_with = "unique")]
    packages: BTreeMap<String, Package>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Package {
    name: Option<String>,
    version: Option<String>,
    #[serde(default)]
    link: bool,
    #[serde(default, deserialize_with = "unique")]
    dependencies: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "unique")]
    dev_dependencies: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "unique")]
    optional_dependencies: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "unique")]
    peer_dependencies: BTreeMap<String, String>,
}

fn segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '-'])
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn name(s: &str) -> bool {
    s.len() <= 214
        && match s.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(a, b)| segment(a) && segment(b)),
            None => segment(s),
        }
}

fn version(s: &str) -> bool {
    fn labels(s: &str) -> bool {
        s.split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
    }
    let base = s.split('+').next().unwrap_or_default();
    let core = base.split('-').next().unwrap_or_default();
    s.len() <= 128
        && s.split_once('+').is_none_or(|(_, build)| labels(build))
        && base.split_once('-').is_none_or(|(_, pre)| labels(pre))
        && core.split('.').count() == 3
        && core
            .split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
}

impl Lock {
    fn check(&self, manifest: &Package, reported: usize) -> Result<()> {
        ensure!(
            matches!(self.lockfile_version, 2 | 3),
            "expected a v2 or v3 npm lockfile"
        );
        let root = self.packages.get("").context("missing lockfile root")?;
        ensure!(
            root == manifest && !root.link,
            "manifest differs from lockfile root"
        );
        let mut required = 0;
        for (key, requested) in &root.dependencies {
            if root.optional_dependencies.contains_key(key) {
                continue;
            }
            required += 1;
            ensure!(
                reported >= required
                    && name(key)
                    && self
                        .packages
                        .get(&format!("node_modules/{key}"))
                        .is_some_and(|p| !p.link
                            && p.name.as_ref().is_none_or(|n| n == key)
                            && p.version.as_deref().is_some_and(
                                |v| version(v) && (!version(requested) || requested == v)
                            )),
                "missing or unsupported direct npm dependency"
            );
        }
        Ok(())
    }

    fn trace(&self, issue: &Advisory) -> Result<()> {
        ensure!(
            (2..=32).contains(&issue.from.len()),
            "invalid npm dependency path length"
        );
        let root = &self.packages[""];
        let origin = &issue.from[0];
        let (project, release) = origin.rsplit_once('@').context("missing project version")?;
        ensure!(
            root.name.as_deref().is_none_or(|v| v == project)
                && root.version.as_deref().is_none_or(|v| v == release),
            "report project differs from manifest"
        );
        let mut current = root;
        let mut ancestors = vec![""];
        for step in &issue.from[1..] {
            let (package, v) = step
                .rsplit_once('@')
                .context("missing dependency version")?;
            ensure!(
                name(package) && version(v),
                "unsupported dependency name or version"
            );
            let requested = current
                .optional_dependencies
                .get(package)
                .or_else(|| current.dependencies.get(package))
                .or_else(|| current.peer_dependencies.get(package))
                .or_else(|| {
                    if ancestors.len() == 1 {
                        current.dev_dependencies.get(package)
                    } else {
                        None
                    }
                })
                .context("reported dependency edge absent from lockfile")?;
            ensure!(
                !version(requested) || requested == v,
                "reported version differs from exact npm requirement"
            );
            // Resolve the nearest installed copy, including hoisted dependencies.
            let (depth, path, next) = ancestors
                .iter()
                .enumerate()
                .rev()
                .find_map(|(depth, parent)| {
                    let path = if parent.is_empty() {
                        format!("node_modules/{package}")
                    } else {
                        format!("{parent}/node_modules/{package}")
                    };
                    self.packages
                        .get_key_value(&path)
                        .map(|(key, next)| (depth, key.as_str(), next))
                })
                .context("reported package missing from lockfile")?;
            ensure!(
                !next.link
                    && next.name.as_deref().is_none_or(|n| n == package)
                    && next.version.as_deref() == Some(v),
                "reported package differs from locked version"
            );
            ancestors.truncate(depth + 1);
            ancestors.push(path);
            current = next;
        }
        ensure!(
            issue.from.last() == Some(&format!("{}@{}", issue.package_name, issue.version)),
            "reported package differs from dependency path"
        );
        Ok(())
    }
}

struct Group {
    severity: Severity,
    fixed: BTreeSet<String>,
    paths: BTreeSet<Vec<String>>,
}

impl Reports {
    /// The CLI owns path validation and returns only the named project's inputs.
    pub fn snyk(
        &mut self,
        data: &str,
        mut load: impl FnMut(&str) -> Result<(String, String, String)>,
    ) -> Result<Vec<Project>> {
        let exports: Vec<Export> = if data.trim_start().starts_with('[') {
            decode(data)?
        } else {
            vec![decode(data)?]
        };
        ensure!(
            (1..=16).contains(&exports.len()),
            "expected one to sixteen npm projects"
        );
        let mut seen = BTreeSet::new();
        let mut projects = vec![];
        let mut total = 0;
        for export in exports {
            export.failures.check()?;
            ensure!(
                export.package_manager == "npm"
                    && export
                        .severity_threshold
                        .as_deref()
                        .is_none_or(|s| s == "low"),
                "expected an npm report without a severity filter"
            );
            let count = export.vulnerabilities.len();
            total += count;
            ensure!(
                total <= 10000
                    && export.dependency_count <= 1_000_000
                    && export.ok == (count == 0)
                    && (count == 0 || export.dependency_count > 0),
                "inconsistent or excessive Snyk results"
            );
            let (lockfile, manifest, raw) = load(&export.target_file)?;
            ensure!(seen.insert(lockfile.clone()), "duplicate Snyk target");
            let lock: Lock = decode(&raw).context("invalid npm lockfile")?;
            lock.check(
                &decode(&manifest).context("invalid npm manifest")?,
                export.dependency_count,
            )?;
            let mut ids = BTreeSet::new();
            let mut groups = BTreeMap::new();
            for issue in export.vulnerabilities {
                ensure!(
                    valid_id(&issue.id)
                        && name(&issue.package_name)
                        && version(&issue.version)
                        && issue
                            .kind
                            .as_deref()
                            .is_none_or(|s| s == "vuln" || s == "vulnerability")
                        && issue.fixed_in.len() <= 16
                        && issue.fixed_in.iter().all(|v| version(v)),
                    "unsupported Snyk advisory"
                );
                lock.trace(&issue)?;
                let severity = match issue.severity.as_str() {
                    "critical" => Severity::Critical,
                    "high" => Severity::High,
                    "medium" => Severity::Medium,
                    "low" => Severity::Low,
                    _ => bail!("unsupported Snyk severity"),
                };
                ids.insert(issue.id.clone());
                let key = (issue.id, issue.package_name, issue.version);
                let group = groups.entry(key).or_insert_with(|| Group {
                    severity,
                    fixed: issue.fixed_in.clone(),
                    paths: BTreeSet::new(),
                });
                ensure!(
                    group.severity == severity && group.fixed == issue.fixed_in,
                    "conflicting Snyk advisory metadata"
                );
                group.paths.insert(issue.from);
            }
            ensure!(
                export.unique_count.is_none_or(|n| n == ids.len()),
                "inconsistent Snyk unique count"
            );
            let paths = groups.values().map(|g| g.paths.len()).sum();
            projects.push(Project {
                lockfile: lockfile.clone(),
                reported_dependencies: export.dependency_count,
                advisories: groups.len(),
                paths,
            });
            for ((id, package, version), group) in groups {
                let via: BTreeSet<_> = group.paths.iter().map(|p| p[1].clone()).collect();
                let dependency = Dependency {
                    package,
                    version,
                    severity: group.severity,
                    paths: group.paths.len(),
                    via: via.into_iter().collect(),
                    fixed_in: group.fixed.into_iter().collect(),
                };
                let fixes = if dependency.fixed_in.is_empty() {
                    "No fixed version listed".to_owned()
                } else {
                    format!("Reported fixes in {}", dependency.fixed_in.join(", "))
                };
                self.add(
                    Match {
                        path: lockfile.clone(),
                        start: 1,
                        end: 1,
                        rule: format!("snyk.{id}"),
                        category: Category::Security,
                        severity: group.severity,
                        title: "Review a Snyk dependency advisory",
                        evidence: format!(
                            "{}@{} · {id} · {fixes}.",
                            dependency.package, dependency.version
                        ),
                        impact: "Check compatibility and rerun tests after updating the lockfile.",
                        dependency: Some(dependency),
                    },
                    &|p| Ok(p.to_owned()),
                )?;
            }
        }
        Ok(projects)
    }
}
