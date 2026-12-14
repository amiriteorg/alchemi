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
    pub shell_sources: BTreeMap<String, String>,
}

pub(super) fn allowed(path: &str) -> bool {
    sources::valid_relative_path(path)
        && !path.split('/').any(|p| {
            p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "coverage")
        })
}

pub(super) fn data_path(path: &str, manifest: bool) -> bool {
    let ext = path.rsplit_once('.').map(|(_, ext)| ext);
    allowed(path)
        && !alchemi_graph::build::metadata(path)
        && (matches!(ext, Some("txt" | "json" | "csv" | "order"))
            || (manifest && matches!(ext, Some("svg" | "yaml" | "yml" | "md" | "toml" | "conf"))))
}

impl Manifest {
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
                && m.fixtures.len() + m.shell_sources.len() <= 512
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
