//! Correlate missing-file observations with names from the reviewed Git tree.
//! Never open a blob or resolve an exception path on the host.
use super::{base, manifest};
use alchemi_core::review::MissingInput;
use alchemi_core::strengthen::digest;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) struct Inventory {
    pub hashes: Vec<String>,
    entries: Vec<(String, &'static str)>,
}

impl Inventory {
    pub fn read(root: &Path, head: &str, staged: &BTreeMap<&str, &str>) -> Result<Self> {
        let listing = base::listing(root, &["ls-tree", "-rz", head])?;
        let mut entries = Vec::new();
        for row in listing.split_terminator('\0') {
            let (header, path) = row.split_once('\t').context("invalid input tree")?;
            if !manifest::allowed(path) || staged.contains_key(path) || path.len() > 512 {
                continue;
            }
            let executable = if header.starts_with("100755 blob ") {
                true
            } else if header.starts_with("100644 blob ") {
                false
            } else {
                continue;
            };
            let kind = if path.ends_with(".py") {
                "python"
            } else if manifest::shell_source(path) {
                "shellSource"
            } else if executable {
                "executable"
            } else if manifest::version_file(path) {
                // Preserve exact replay. A filename alone cannot establish numeric contents.
                "unsupported"
            } else if manifest::data_path(path, true) {
                "fixture"
            } else {
                "unsupported"
            };
            ensure!(
                entries.len() < 8192,
                "missing input inventory exceeds 8192 paths"
            );
            entries.push((path.to_owned(), kind));
        }
        entries.sort_unstable();
        let hashes = entries.iter().map(|(path, _)| digest(path)).collect();
        Ok(Self { hashes, entries })
    }

    pub fn describe(&self, matches: &[(usize, u32)]) -> Vec<MissingInput> {
        matches
            .iter()
            .map(|&(slot, count)| {
                let (path, kind) = &self.entries[slot];
                MissingInput {
                    path: path.clone(),
                    kind,
                    count,
                }
            })
            .collect()
    }
}
