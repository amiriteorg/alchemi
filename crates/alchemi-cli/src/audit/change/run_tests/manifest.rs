use crate::sources;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    io::Read,
    ops::Bound::{Included, Unbounded},
};

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Manifest {
    version: u8,
    pub python_paths: Vec<String>,
    pub fixtures: BTreeMap<String, String>,
    #[serde(default)]
    pub package_files: BTreeMap<String, String>,
    #[serde(default)]
    pub shell_sources: BTreeMap<String, String>,
    #[serde(default)]
    pub image_tools: BTreeMap<String, String>,
}

pub(super) fn allowed(path: &str) -> bool {
    sources::valid_relative_path(path)
        && !path.split('/').any(|p| {
            p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "coverage")
        })
}

pub(super) fn packaged_hook(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    matches!(parts.next(), Some("pre-commit" | "pre-push")) && parts.next() == Some("hooks")
}

pub(super) fn shell_source(path: &str) -> bool {
    allowed(path) && (path.ends_with(".sh") || packaged_hook(path))
}

pub(super) fn shell_header(text: &str) -> bool {
    text.starts_with("#!/bin/sh\n")
        || text.starts_with("#!/bin/bash\n")
        || text.starts_with("#!/usr/bin/env bash\n")
}

pub(super) fn data_path(path: &str, manifest: bool) -> bool {
    let ext = path.rsplit_once('.').map(|(_, ext)| ext);
    allowed(path)
        && !alchemi_graph::build::manifest(path)
        && (matches!(ext, Some("txt" | "json" | "csv" | "order"))
            || (manifest
                && (matches!(
                    ext,
                    Some("jsonl" | "svg" | "yaml" | "yml" | "md" | "toml" | "conf")
                ) || version_file(path)
                    || path.rsplit('/').next() == Some("VERSION"))))
}

pub(super) fn version_file(path: &str) -> bool {
    path.rsplit('/').next() == Some("versions.env")
}

// This is a data format. Never source the file or populate the process environment.
pub(super) fn version_data(text: &str) -> bool {
    if text.len() > 8192 || !text.bytes().all(|b| matches!(b, b'\n' | b' '..=b'~')) {
        return false;
    }
    let mut keys = std::collections::BTreeSet::new();
    for line in text.split('\n') {
        let line = line.trim_matches(' ');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry = line
            .split_once(" #")
            .map_or(line, |(entry, _)| entry.trim_end());
        let Some((key, value)) = entry.split_once('=') else {
            return false;
        };
        let Some(name) = key.strip_suffix("_VERSION") else {
            return false;
        };
        if !name.starts_with(|c: char| c.is_ascii_uppercase())
            || !name
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            || !keys.insert(key)
            || !tool_version(value)
        {
            return false;
        }
    }
    !keys.is_empty()
}

fn tool_version(value: &str) -> bool {
    let numeric =
        |part: &str| (1..=6).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    let value = value.strip_prefix('v').unwrap_or(value);
    let version = match value.split_once("rc") {
        Some((version, candidate)) if numeric(candidate) => version,
        Some(_) => return false,
        None => value,
    };
    version.split('.').count() == 3 && version.split('.').all(numeric)
}

fn tool_path(path: &str) -> bool {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = if let Some(stem) = name.strip_suffix(".sh") {
        stem
    } else if parent.rsplit('/').next() == Some("bin") {
        name
    } else {
        return false;
    };
    allowed(path)
        && path.len() <= 512
        && !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Manifest {
    pub fn pin_count(&self) -> usize {
        self.fixtures.len()
            + self.package_files.len()
            + self.shell_sources.len()
            + self.image_tools.len()
    }

    pub fn read(reader: impl Read) -> Result<Self> {
        const LIMIT: u64 = 256 * 1024;
        let mut bytes = Vec::new();
        reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "input manifest exceeds 256 KiB"
        );
        let mut m: Self = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| alchemi_adapters::openapi::unique_json(text).ok())
            .filter(|value| value.is_object())
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| anyhow::anyhow!("invalid input manifest"))?;
        ensure!(
            m.version == 1
                && (1..=512).contains(&m.python_paths.len())
                && m.shell_sources.len() <= 32
                && m.package_files.len() <= 32
                && m.package_files.iter().all(|(path, hash)| {
                    super::package::path(path)
                        && hash.len() == 64
                        && hash
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                        && !m.fixtures.contains_key(path)
                        && !m.image_tools.contains_key(path)
                        && !m.shell_sources.contains_key(path)
                })
                && m.image_tools.len() <= 8
                && m.image_tools.iter().all(|(path, hash)| tool_path(path)
                    && hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    && !m.shell_sources.contains_key(path)
                    && !m.fixtures.contains_key(path))
                && m.pin_count() <= 512
                && m.python_paths.iter().all(|p| allowed(p)),
            "invalid input manifest version, paths or limits"
        );
        m.python_paths.sort();
        Ok(m)
    }

    // Only select from the same Python snapshot as ordinary discovery.
    // Range prefixes end in a slash so "src" never selects "src2".
    pub fn select<'a>(
        &self,
        files: &BTreeMap<&'a str, &'a str>,
    ) -> Result<BTreeMap<&'a str, &'a str>> {
        let mut subset = BTreeMap::new();
        for path in &self.python_paths {
            let count = subset.len();
            if let Some((&file, &source)) = files.get_key_value(path.as_str()) {
                subset.insert(file, source);
            } else {
                let prefix = format!("{path}/");
                for (&file, &source) in
                    files.range::<str, _>((Included(prefix.as_str()), Unbounded))
                {
                    if !file.starts_with(&prefix) {
                        break;
                    }
                    subset.insert(file, source);
                }
            }
            // Sorted parents precede their children. Any overlap is redundant.
            ensure!(
                subset.len() > count,
                "input manifest path missing, repeated or overlapping"
            );
        }
        Ok(subset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_files_require_literal_numeric_pins() {
        let valid = "  # packages\n APP_V2_VERSION=0.1.234567   # pinned\n";
        assert!(version_data(valid));
        assert!(version_data("APP_VERSION=v1.20.0\nSDK_VERSION=1.2.3rc4"));

        assert!(version_data(&format!("{valid:8192}")));
        assert!(!version_data(&format!("{valid:8193}")));
        assert!(data_path("pkg/versions.env", true));
        assert!(!data_path("versions.env", false));
        for path in [
            ".env",
            ".private/versions.env",
            "myversions.env",
            "other.env",
            "Versions.env",
        ] {
            assert!(!data_path(path, true));
        }
        for bad in [
            "",
            "# only",
            "A=1.2.3",
            "export A_VERSION=1.2.3",
            "A_VERSION=1.2.3\nA_VERSION=1.2.3",
            "_VERSION=1.2.3",
            "a_VERSION=1.2.3",
            "A_VERSION=1.2.3#text",
            "A_VERSION=1.2.3; exit",
            "A_VERSION=$(id)",
            "A_VERSION=1.2.3\nOTHER=value",
            "A_VERSION=1.2.3\r\n",
            "A_VERSION=1.2.",
            "A_VERSION=1.2.1234567",
            "A_VERSION=1.2.3.4",
            "A_VERSION=vv1.2.3",
            "A_VERSION=1.2.3rc",
            "A_VERSION=1.2.3rc1rc2",
            "A_VERSION=1.2.3rc1; exit",
            "A_VERSION=1.2.3\n# \0",
        ] {
            assert!(!version_data(bad), "{bad:?}");
        }
    }

    #[test]
    fn packaged_inputs_require_exact_names_and_roles() {
        for name in ["hooks/pre-commit", "kit/hooks/pre-push"] {
            assert!(packaged_hook(name));
            assert!(shell_source(name));
            assert!(!data_path(name, true));
            assert!(!tool_path(name));
        }
        for name in [
            "pre-commit",
            "myhooks/pre-push",
            "hooks/post-commit",
            "hooks/pre-push.bak",
            ".git/hooks/pre-commit",
            "dist/install.sh",
        ] {
            assert!(!shell_source(name));
        }
        assert!(shell_source("install.sh"));
        for header in ["#!/bin/sh\n", "#!/bin/bash\n", "#!/usr/bin/env bash\n"] {
            assert!(shell_header(&format!("{header}exit 0\n")));
        }
        for bad in [
            "#!/bin/sh",
            "#!/bin/sh\r\n",
            " #!/bin/bash\n",
            "#!/usr/bin/python\n",
        ] {
            assert!(!shell_header(bad));
        }
        for name in ["VERSION", "kit/VERSION"] {
            assert!(data_path(name, true));
            assert!(!data_path(name, false));
            assert!(!shell_source(name));
        }
        for name in [
            "kit/SUBVERSION",
            ".git/VERSION",
            "kit/version",
            "kit/VERSION.bak",
        ] {
            assert!(!data_path(name, true));
        }
    }

    #[test]
    fn path_boundaries_separate_tools_from_data() {
        let path = format!("{}bin/run", "é/".repeat(168));
        assert_eq!(path.len(), 511);
        assert!(tool_path(&format!("{path}x")));
        assert!(!tool_path(&format!("{path}xx")));
        assert!(data_path("test.txt", false));
        assert!(data_path("fixtures/events.jsonl", true));
        assert!(!data_path("fixtures/events.jsonl", false));
        assert!(!data_path("fixtures/events.jsonl.py", true));
        assert!(!data_path(".cache/events.jsonl", true));
        assert!(!data_path("sample.svg", false));
        assert!(data_path("sample.svg", true));
        // Only the main settings of a project can never be data.
        assert!(data_path("fixtures/tsconfig.base.json", false));
        assert!(data_path("fixtures/pnpm-workspace.yaml", true));
        for file in [
            "bin/tool",
            "program.sh",
            "Cargo.toml",
            "tsconfig.json",
            ".hidden/data.json",
        ] {
            assert!(!data_path(file, true));
        }
    }

    #[test]
    fn each_pin_has_one_role_and_a_canonical_digest() {
        use serde_json::json;
        let pin = "a".repeat(64);
        let mut m = json!({"version":1,"pythonPaths":["tests"],"fixtures":{}});
        let valid = |m: &serde_json::Value| Manifest::read(m.to_string().as_bytes()).is_ok();
        for digest in ["0".repeat(63), "g".repeat(64), "0".repeat(65)] {
            m["imageTools"] = json!({"run.sh":digest});
            assert!(!valid(&m));
        }
        m["imageTools"] = json!({"run.sh":pin});
        m["fixtures"] = json!({"run.sh":pin});
        assert!(!valid(&m));
        m["fixtures"] = json!({});
        m["shellSources"] = json!({"run.sh":pin});
        assert!(!valid(&m));
        m["shellSources"] = json!({});
        for i in 0..32 {
            m["shellSources"][format!("{i}.sh")] = json!(pin);
        }
        assert!(valid(&m));
        m["shellSources"]["one_more.sh"] = json!(pin);
        assert!(!valid(&m));
    }

    #[test]
    fn manifest_budget_and_overlapping_python_sources() {
        let data = r#"{"version":1,"pythonPaths":["src","src/main.py"],"fixtures":{}}"#;
        let exact = format!("{data}{}", " ".repeat(262144 - data.len()));
        let m = Manifest::read(exact.as_bytes()).unwrap();
        let oversized = format!("{exact}  ");
        let mut reader = oversized.as_bytes();
        assert!(Manifest::read(&mut reader).is_err());
        // Consume only one excess byte to detect an oversized stream.
        assert_eq!(reader, b" ");
        let files = BTreeMap::from([("src/main.py", "pass")]);
        assert!(m.select(&files).is_err());
    }

    #[test]
    fn image_tools_have_distinct_paths_and_share_the_pin_budget() {
        use serde_json::json;
        let pin = "a".repeat(64);
        let mut m = json!({"version":1,"pythonPaths":["tests"],"fixtures":{}});
        let valid = |m: &serde_json::Value| Manifest::read(m.to_string().as_bytes()).is_ok();
        for path in ["kit/bin/run", "run.sh", "ops/test_1.sh"] {
            m["imageTools"] = json!({path:pin});
            assert!(valid(&m));
        }
        for path in [
            "run",
            "bin/app.py",
            ".git/bin/tool",
            "bin/.run",
            "../run.sh",
            "dist/bin/run",
        ] {
            m["imageTools"] = json!({path:pin});
            assert!(!valid(&m));
        }
        m["imageTools"] = json!({"bin/run":pin.to_uppercase()});
        assert!(!valid(&m));
        m["imageTools"] = json!({});
        for n in 0..8 {
            m["imageTools"][format!("bin/tool{n}")] = json!(pin);
        }
        assert!(valid(&m));
        m["imageTools"]["ops.sh"] = json!(pin);
        assert!(!valid(&m));
        m["imageTools"] = json!({"bin/run":pin});
        for n in 0..511 {
            m["fixtures"][format!("{n}.txt")] = json!(pin);
        }
        assert!(valid(&m));
        m["shellSources"] = json!({"ops.sh":pin});
        assert!(!valid(&m));
    }

    #[test]
    fn bounded_and_strict() {
        for input in [
            r#"{"version":2,"pythonPaths":["src"],"fixtures":{}}"#,
            r#"{"version":1,"pythonPaths":[],"fixtures":{}}"#,
            r#"{"version":1,"pythonPaths":["../src"],"fixtures":{}}"#,
            r#"{"version":1,"pythonPaths":[".hidden"],"fixtures":{}}"#,
            r#"{"version":1,"pythonPaths":["src"],"fixtures":{"a":"x","a":"x"}}"#,
            r#"[1,["src"],{}]"#,
        ] {
            assert!(Manifest::read(input.as_bytes()).is_err());
        }
        let mut m = serde_json::json!({"version":1,"pythonPaths":["src"],"fixtures":{}});
        let too_long = format!("{}{}", " ".repeat(256 * 1024), m);
        assert!(Manifest::read(too_long.as_bytes()).is_err());
        m["shellSources"] = serde_json::json!({"check.sh":"digest"});
        for index in 0..511 {
            m["fixtures"][format!("{index}.md")] = serde_json::json!("digest");
        }
        assert!(Manifest::read(m.to_string().as_bytes()).is_ok());
        m["fixtures"]["extra.toml"] = serde_json::json!("digest");
        assert!(Manifest::read(m.to_string().as_bytes()).is_err());
        m["fixtures"] = serde_json::json!({});
        m["pythonPaths"] = serde_json::json!(vec!["src"; 513]);
        assert!(Manifest::read(m.to_string().as_bytes()).is_err());
    }
}
