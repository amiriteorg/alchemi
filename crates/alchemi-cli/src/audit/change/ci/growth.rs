//! Optional, stricter diff gate. The original findings and runtime verdict stay intact.
use super::super::base;
use super::{PATH, Report, utf8_percent_encode};
use alchemi_adapters::{AnalyzerAdapter, WebSyntax};
use alchemi_core::audit::Module;
use alchemi_graph::imports::test_path;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use std::{collections::BTreeMap, fmt::Write};

#[derive(clap::Args, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Limits {
    /// Sum of positive source byte increases by path. Deletions earn no credit.
    #[arg(long, requires = "base", conflicts_with_all = ["nightly", "quarantine"],
        value_parser = clap::value_parser!(u32).range(0..=67108864))]
    max_source_growth_bytes: Option<u32>,
    /// Positive growth in web and Python bytes without a static test import path.
    #[arg(long, requires = "base", conflicts_with_all = ["nightly", "quarantine"],
        value_parser = clap::value_parser!(u32).range(0..=67108864))]
    max_unreached_growth_bytes: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    file: String,
    source_bytes: usize,
    #[serde(flatten)]
    reach: Reach,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Reach {
    reached_by_test: Option<bool>,
    unreached_bytes: usize,
    lost_test_path: bool,
}

// Read sizes from regular committed blobs. Extra Swift and Rust paths
// never enter an execution snapshot, findings or the raw review identity.
fn sizes(root: &Path, commit: &str) -> Result<BTreeMap<String, usize>> {
    let tree = base::listing(root, &["ls-tree", "-rlz", commit])?;
    let web = WebSyntax::default();
    let mut result = BTreeMap::new();
    let mut total = 0;
    for entry in tree.split_terminator('\0') {
        let (header, path) = entry.split_once('\t').context("invalid source listing")?;
        if !base::eligible(path)
            || test_path(path)
            || path.ends_with("Tests.swift")
            || !(web.supports(path)
                || path.ends_with(".py")
                || path.ends_with(".rs")
                || path.ends_with(".swift"))
        {
            continue;
        }
        // A link or a submodule adds no source of its own.
        if header.starts_with("120000 ") || header.starts_with("160000 ") {
            continue;
        }
        let mut fields = header.split_ascii_whitespace();
        ensure!(
            matches!(fields.next(), Some("100644" | "100755"))
                && fields.next() == Some("blob")
                && crate::sources::valid_relative_path(path),
            "expected a regular growth input"
        );
        let bytes = fields
            .nth(1)
            .context("missing blob size")?
            .parse::<usize>()?;
        ensure!(
            bytes <= 2 * 1024 * 1024 && result.len() < 20000,
            "growth input exceeds review limits"
        );
        total += bytes + path.len();
        ensure!(total <= 64 * 1024 * 1024, "growth snapshot exceeds 64 MiB");
        result.insert(path.to_owned(), bytes);
    }
    Ok(result)
}

#[derive(Default)]
pub(in crate::audit::change) struct Growth {
    limits: Limits,
    reach: BTreeMap<String, Reach>,
    has_reach: bool,
}

pub(super) struct Decision {
    pub bytes: Vec<u8>,
    pub exit: u8,
    pub focuses: Option<Vec<String>>,
}

impl Growth {
    pub(super) fn new(limits: Limits) -> Option<Self> {
        (limits.max_source_growth_bytes.is_some() || limits.max_unreached_growth_bytes.is_some())
            .then(|| Self {
                limits,
                reach: BTreeMap::new(),
                has_reach: false,
            })
    }

    pub(in crate::audit::change) fn measure_reach(&mut self, before: &[Module], after: &[Module]) {
        self.has_reach = before
            .iter()
            .chain(after)
            .any(|m| m.reached_by_test.is_some());
        let prior: BTreeMap<_, _> = before.iter().map(|m| (&m.file, m)).collect();
        // Editing one test or re-export can disconnect unchanged sources.
        for m in after.iter().filter(|m| m.reached_by_test.is_some()) {
            let old = prior.get(&m.file);
            let mut entry = Reach {
                reached_by_test: m.reached_by_test,
                ..Default::default()
            };
            if m.reached_by_test == Some(false) {
                entry.lost_test_path = old.is_some_and(|p| p.reached_by_test == Some(true));
                let previous = old
                    .filter(|p| p.reached_by_test == Some(false))
                    .map_or(0, |p| p.bytes);
                entry.unreached_bytes = m.bytes.saturating_sub(previous);
            }
            self.reach.insert(m.file.clone(), entry);
        }
    }

    fn changes(&mut self, root: &Path, review: &Report) -> Result<(bool, Vec<Change>)> {
        let before = sizes(root, &review.base_commit)?;
        let after = sizes(root, review.head_commit.as_deref().context("missing head")?)?;
        let has_source = !before.is_empty() || !after.is_empty();
        let mut changes = vec![];
        for (file, bytes) in after {
            let source_bytes = bytes.saturating_sub(before.get(&file).copied().unwrap_or_default());
            let reach = self.reach.remove(&file).unwrap_or_default();
            if source_bytes > 0 || reach.unreached_bytes > 0 {
                changes.push(Change {
                    file,
                    source_bytes,
                    reach,
                });
            }
        }
        ensure!(self.reach.is_empty(), "growth inputs differ from review");
        Ok((has_source, changes))
    }

    // Agent replay measures the same changes without imposing any CI policy.
    pub(in crate::audit::change) fn observations(
        mut self,
        root: &Path,
        review: &Report,
        inputs: &crate::audit::Files,
    ) -> Result<serde_json::Value> {
        let (_, mut changes) = self.changes(root, review)?;
        changes.sort_by_key(|m| std::cmp::Reverse((m.reach.unreached_bytes, m.source_bytes)));
        let paths: Vec<_> = changes
            .iter()
            .filter(|m| m.reach.unreached_bytes > 0 && m.file.ends_with(".py"))
            .map(|m| m.file.clone())
            .collect();
        // A path may occur at many sites. Bound expansion before materializing
        // JSON values, and keep the comparison when optional hints overflow.
        let references = super::hints::collect(inputs, &paths)
            .ok()
            .and_then(|sites| {
                let mut out = std::io::Cursor::new(vec![0u8; 1024 * 1024].into_boxed_slice());
                serde_json::to_writer(&mut out, &sites).ok()?;
                serde_json::from_slice::<serde_json::Value>(
                    &out.get_ref()[..out.position() as usize],
                )
                .ok()
            });
        Ok(json!({"changes":changes,"references":references,"hasReach":self.has_reach}))
    }

    pub(super) fn decision(
        mut self,
        root: &Path,
        review: &Report,
        raw: u8,
        summary: &mut String,
    ) -> Result<Decision> {
        let (has_source, mut changes) = self.changes(root, review)?;
        let source: usize = changes.iter().map(|m| m.source_bytes).sum();
        let unreached: usize = changes.iter().map(|m| m.reach.unreached_bytes).sum();
        let source_limit = self.limits.max_source_growth_bytes;
        let reach_limit = self.limits.max_unreached_growth_bytes;
        let reason = if !review.unparsed.is_empty() {
            Some("Syntax analysis was incomplete.")
        } else if source_limit.is_some() && !has_source {
            Some("Neither snapshot contains an eligible source module.")
        } else if reach_limit.is_some() && !self.has_reach {
            Some("Neither snapshot contains a module with test import analysis.")
        } else {
            None
        };
        let over_reach = reach_limit.is_some_and(|n| unreached > n as usize);
        let (status, exit) = if reason.is_some() {
            ("incomplete", 2)
        } else if over_reach || source_limit.is_some_and(|n| source > n as usize) {
            ("exceeded", raw.max(1))
        } else {
            ("within", raw)
        };
        writeln!(
            summary,
            "\n### Source growth · {status}\n\nRaw review exit {raw} · gate exit {exit}"
        )?;
        if let Some(reason) = reason {
            writeln!(summary, "\n{reason}")?;
            changes.clear();
        } else {
            for (name, value, limit) in [
                ("Source", source, source_limit),
                (
                    "Web and Python outside test import paths",
                    unreached,
                    reach_limit,
                ),
            ] {
                if let Some(max) = limit {
                    writeln!(summary, "\n{name} · {value} bytes added · limit {max}")?;
                }
            }
            changes.sort_by_key(|m| {
                std::cmp::Reverse(if over_reach || source_limit.is_none() {
                    m.reach.unreached_bytes
                } else {
                    m.source_bytes
                })
            });
            for m in changes.iter().take(5) {
                let path = utf8_percent_encode(&m.file, PATH);
                if m.reach.reached_by_test.is_none() {
                    writeln!(
                        summary,
                        "\n- `{path}` · +{} source bytes · test import analysis unavailable",
                        m.source_bytes
                    )?;
                    continue;
                }
                let note = if m.reach.lost_test_path {
                    " · lost test import path"
                } else {
                    ""
                };
                writeln!(
                    summary,
                    "\n- `{path}` · +{} source bytes · +{} outside test import paths{note}",
                    m.source_bytes, m.reach.unreached_bytes
                )?;
            }
            writeln!(
                summary,
                "\nReview growth.json for all paths. Imports estimate reachability. Only executed checks establish behavior."
            )?;
        }
        let bytes = serde_json::to_vec_pretty(&json!({
            "version":1,"baseCommit":review.base_commit,"headCommit":review.head_commit,
            "targetCommit":review.target_commit,"limits":self.limits,"status":status,"reason":reason,
            "rawExit":raw,"gateExit":exit,"changes":changes,
            "sourceBytes":reason.is_none().then_some(source),
            "unreachedBytes":reason.is_none().then_some(unreached)
        }))?;
        println!("Alchemi · source growth {status} · raw exit {raw} · gate exit {exit}");
        let focuses = reason.is_none().then(|| {
            changes
                .into_iter()
                .filter(|m| m.reach.unreached_bytes > 0 && m.file.ends_with(".py"))
                .map(|m| m.file)
                .collect()
        });
        Ok(Decision {
            bytes,
            exit,
            focuses,
        })
    }
}
