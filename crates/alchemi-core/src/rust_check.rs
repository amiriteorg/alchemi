//! Two independent Cargo check attempts. No result here establishes test behavior.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "stage", rename_all = "camelCase", deny_unknown_fields)]
pub enum Attempt {
    Checked {
        targets: u32,
        signature: String,
    },
    Diagnostics {
        errors: Vec<(usize, usize, String)>,
    },
    RegistryUnavailable {
        line: usize,
    },
    BuildUnavailable {
        #[serde(rename = "oomLimitMiB")]
        oom: Option<u32>,
        #[serde(rename = "lowSpaceLimitMiB")]
        space: Option<u32>,
        #[serde(rename = "compilerPackage")]
        compiler: Option<usize>,
    },
    #[serde(skip_deserializing)]
    Deadline,
    #[serde(skip_deserializing)]
    Unavailable,
}

impl Attempt {
    pub fn stage(&self) -> &'static str {
        match self {
            Self::Checked { .. } => "checked",
            Self::Diagnostics { .. } => "diagnostics",
            Self::RegistryUnavailable { .. } => "registryUnavailable",
            Self::BuildUnavailable { .. } => "buildUnavailable",
            Self::Deadline => "runnerDeadline",
            Self::Unavailable => "runnerUnavailable",
        }
    }

    pub fn valid(&self, files: &BTreeMap<String, String>) -> bool {
        match self {
            Self::Checked { targets, signature } => {
                (1..=64).contains(targets)
                    && signature.len() == 64
                    && signature
                        .bytes()
                        .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
            }
            Self::Diagnostics { errors } => {
                (1..=64).contains(&errors.len())
                    && errors.windows(2).all(|pair| pair[0] < pair[1])
                    && errors.iter().all(|(index, line, code)| {
                        let Some((file, source)) = files.iter().nth(*index) else {
                            return false;
                        };
                        file.ends_with(".rs")
                            && *line > 0
                            && *line <= source.lines().count()
                            && (code.is_empty()
                                || (code.len() == 5
                                    && code.starts_with('E')
                                    && code.as_bytes()[1..].iter().all(u8::is_ascii_digit)))
                    })
            }
            Self::RegistryUnavailable { line } => registry_source(files, *line).is_some(),
            Self::BuildUnavailable { oom, space, .. } => {
                oom.is_none_or(|n| n == 6144) && space.is_none_or(|n| n == 3072)
            }
            _ => true,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub file: String,
    pub line: usize,
    pub code: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegistrySource {
    pub line: usize,
    pub name: String,
    pub version: String,
}

// Resolve just the five bounded lines of a conventional locked registry
// entry. Never accept names, versions, paths or source URLs from the guest.
pub fn registry_source(files: &BTreeMap<String, String>, line: usize) -> Option<RegistrySource> {
    let mut lines = files.get("Cargo.lock")?.lines().skip(line.checked_sub(1)?);
    if lines.next()? != "[[package]]" {
        return None;
    }
    let mut field = |prefix: &str| lines.next()?.strip_prefix(prefix)?.strip_suffix('"');
    let name = field("name = \"")?;
    let version = field("version = \"")?;
    let registry = field("source = \"registry+")?;
    let checksum = field("checksum = \"")?;
    if !valid_identity(name, version)
        || registry.is_empty()
        || checksum.len() != 64
        || !checksum.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some(RegistrySource {
        line,
        name: name.into(),
        version: version.into(),
    })
}

fn valid_identity(name: &str, version: &str) -> bool {
    (1..=64).contains(&name.len())
        && (1..=64).contains(&version.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.'))
        && version.starts_with(|c: char| c.is_ascii_digit())
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CompilerCandidate {
    pub name: String,
    pub version: String,
}

impl CompilerCandidate {
    /// Resolve a published lead against the same locked package identity rules.
    pub fn matches_lock(&self, files: &BTreeMap<String, String>) -> bool {
        locked_candidate(files, |name, _| name == self.name).as_ref() == Some(self)
    }
}

// Guest process labels are advisory. Resolve just an index against the
// pinned lockfile and withhold ambiguous Cargo crate names.
fn compiler_candidate(files: &BTreeMap<String, String>, index: usize) -> Option<CompilerCandidate> {
    locked_candidate(files, |_, i| i == index)
}

fn locked_candidate(
    files: &BTreeMap<String, String>,
    select: impl Fn(&str, usize) -> bool,
) -> Option<CompilerCandidate> {
    #[derive(Deserialize)]
    struct Entry {
        name: String,
        version: String,
        source: Option<String>,
    }
    #[derive(Deserialize)]
    struct Lock {
        package: Vec<Entry>,
    }
    let mut lock: Lock = toml::from_str(files.get("Cargo.lock")?).ok()?;
    let (index, pkg) = lock
        .package
        .iter()
        .enumerate()
        .find(|(i, p)| select(&p.name, *i))?;
    let source = pkg.source.as_deref()?;
    if !(source.starts_with("git+") || source.starts_with("registry+"))
        || !valid_identity(&pkg.name, &pkg.version)
    {
        return None;
    }
    let label = pkg.name.replace('-', "_");
    if lock
        .package
        .iter()
        .enumerate()
        .any(|(i, p)| i != index && p.name.replace('-', "_") == label)
    {
        return None;
    }
    let Entry { name, version, .. } = lock.package.swap_remove(index);
    Some(CompilerCandidate { name, version })
}

pub struct Outcome {
    pub candidate: Option<CompilerCandidate>,
    pub unreadable: Option<RegistrySource>,
    pub oom: Option<u32>,
    pub space: Option<u32>,
    pub status: &'static str,
    pub targets: Option<u32>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn evaluate(attempts: &[Attempt], files: &BTreeMap<String, String>) -> Outcome {
    let mut outcome = Outcome {
        status: "unverified",
        candidate: None,
        unreadable: None,
        oom: None,
        space: None,
        targets: None,
        diagnostics: vec![],
    };
    match attempts {
        [] => outcome.status = "notRun",
        [
            a @ Attempt::BuildUnavailable {
                oom,
                space,
                compiler,
            },
            b @ Attempt::BuildUnavailable {
                oom: other,
                space: free,
                compiler: second,
            },
        ] if a.valid(files) && b.valid(files) => {
            if oom == other {
                outcome.oom = *oom;
                if oom.is_some() && compiler == second {
                    outcome.candidate = compiler.and_then(|i| compiler_candidate(files, i));
                }
            }
            if space == free {
                outcome.space = *space;
            }
        }
        [a, b] if a == b && a.valid(files) => match a {
            Attempt::Checked { targets, .. } => {
                outcome.status = "checked";
                outcome.targets = Some(*targets);
            }
            Attempt::Diagnostics { errors } => {
                outcome.status = "diagnostics";
                outcome.diagnostics = errors
                    .iter()
                    .map(|(index, line, code)| Diagnostic {
                        file: files.keys().nth(*index).unwrap().clone(),
                        line: *line,
                        code: (!code.is_empty()).then(|| code.clone()),
                    })
                    .collect();
            }
            Attempt::RegistryUnavailable { line } => {
                outcome.unreadable = registry_source(files, *line)
            }
            _ => (),
        },
        _ => (),
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_repeated_memory_kill_with_one_matching_dependency_gives_a_lead() {
        let lock = r#"version = 4
[[package]]
name = "shop"
version = "1.0.0"
[[package]]
name = "big-lib"
version = "2.0.0"
source = "git+https://private.invalid"
"#;
        let observe = |index: usize, killed: bool| {
            let oom = if killed { "6144" } else { "null" };
            serde_json::from_str::<Attempt>(&format!(
                r#"{{"stage":"buildUnavailable","oomLimitMiB":{oom},"compilerPackage":{index}}}"#
            ))
            .unwrap()
        };
        let run = |text: &str, a, b| {
            evaluate(
                &[a, b],
                &BTreeMap::from([("Cargo.lock".into(), text.into())]),
            )
        };
        let hit = || observe(1, true);
        let pair = run(lock, hit(), hit());
        assert_eq!(pair.oom, Some(6144));
        assert_eq!(pair.status, "unverified");
        let candidate = pair.candidate.unwrap();
        assert_eq!(candidate.name, "big-lib");
        assert_eq!(candidate.version, "2.0.0");
        for bad in [
            observe(0, true),
            observe(2, true),
            observe(usize::MAX, true),
            observe(1, false),
        ] {
            assert!(run(lock, hit(), bad).candidate.is_none());
        }
        let duplicate = format!("{lock}[[package]]\nname='big_lib'\nversion='3.0'\n");
        for text in [
            duplicate,
            lock.replace("big-lib", "raw/other"),
            lock.replace("2.0.0", "2 secret"),
            "broken".into(),
        ] {
            let pair = run(&text, hit(), hit());
            assert!(pair.candidate.is_none());
            assert_eq!(pair.oom, Some(6144));
        }
    }

    #[test]
    fn memory_and_storage_need_independent_matching_pairs() {
        let files = BTreeMap::new();
        let failure = |oom, space| Attempt::BuildUnavailable {
            oom,
            space,
            compiler: None,
        };
        let both = || failure(Some(6144), Some(3072));
        let pair = evaluate(&[both(), failure(Some(6144), None)], &files);
        assert_eq!(
            (pair.oom, pair.space, pair.status),
            (Some(6144), None, "unverified")
        );
        let pair = evaluate(&[both(), failure(None, Some(3072))], &files);
        assert_eq!((pair.oom, pair.space), (None, Some(3072)));
        assert!(!failure(Some(2048), None).valid(&files));
        assert!(!failure(None, Some(1024)).valid(&files));
    }

    #[test]
    fn registry_evidence_requires_a_locked_source_and_two_matching_locations() {
        let lock = format!(
            r#"version = 4
[[package]]
name = "dep"
version = "1.2.3"
source = "registry+https://example.invalid"
checksum = "{}"
"#,
            "b".repeat(64)
        );
        let files = BTreeMap::from([("Cargo.lock".into(), lock)]);
        let at = |line| Attempt::RegistryUnavailable { line };
        let report = evaluate(&[at(2), at(2)], &files);
        assert_eq!(report.status, "unverified");
        assert_eq!(report.unreadable.unwrap().name, "dep");
        for bad in [0, 1, 3, usize::MAX] {
            assert!(evaluate(&[at(2), at(bad)], &files).unreadable.is_none());
            assert!(!at(bad).valid(&files));
        }
    }

    #[test]
    fn only_repeated_complete_evidence_can_identify_a_target_or_location() {
        let files = BTreeMap::from([
            ("Cargo.toml".into(), "data".into()),
            ("src/lib.rs".into(), "fn f(){}\n".into()),
        ]);
        let good = |s: &str| Attempt::Checked {
            targets: 1,
            signature: s.repeat(64),
        };
        let errors = |i, line, c: &str| Attempt::Diagnostics {
            errors: vec![(i, line, c.to_owned())],
        };
        let pair = |a, b| evaluate(&[a, b], &files);
        assert_eq!(pair(good("a"), good("a")).targets, Some(1));
        assert_eq!(
            pair(errors(1, 1, "E0308"), errors(1, 1, "E0308")).diagnostics[0].file,
            "src/lib.rs"
        );
        for (a, b) in [
            (good("a"), good("b")),
            (good("x"), good("x")),
            (errors(1, 1, "E0308"), errors(1, 1, "E0425")),
            (good("c"), Attempt::Deadline),
            (
                Attempt::BuildUnavailable {
                    oom: None,
                    space: None,
                    compiler: None,
                },
                Attempt::BuildUnavailable {
                    oom: None,
                    space: None,
                    compiler: None,
                },
            ),
        ] {
            let r = pair(a, b);
            assert_eq!(r.status, "unverified");
            assert!(r.diagnostics.is_empty() && r.targets.is_none());
        }
        for bad in [
            errors(2, 1, ""),
            errors(0, 1, ""),
            errors(1, 0, ""),
            errors(1, 2, ""),
            errors(1, 1, "raw"),
            Attempt::Checked {
                targets: 0,
                signature: "a".repeat(64),
            },
            Attempt::Diagnostics { errors: vec![] },
            Attempt::Diagnostics {
                errors: vec![(1, 1, String::new()); 2],
            },
        ] {
            assert!(!bad.valid(&files));
        }
        for raw in [
            r#"{"stage":"deadline"}"#,
            r#"{"stage":"checked","targets":1,"signature":"abc","extra":"data"}"#,
        ] {
            assert!(serde_json::from_str::<Attempt>(raw).is_err());
        }
    }
}
