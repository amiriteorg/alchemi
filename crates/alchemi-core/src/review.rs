//! Evidence for a local Git comparison. Static review never attests behavior.
use crate::{
    audit::{Impact, Issue, Priority, Status},
    repair::Run,
};
use serde::Serialize;

/// One native collection. The optional digest identifies the set of failing
/// tests without disclosing names, assertion text or values.
#[derive(Serialize, serde::Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Trial {
    pub suite_id: String,
    pub collected: u32,
    pub failed: u32,
    pub skipped: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_id: Option<String>,
}

#[derive(Serialize)]
pub struct TestReplay {
    pub files: Vec<String>,
    pub control: Option<Trial>,
    pub first: Option<Trial>,
    pub second: Option<Trial>,
    pub status: Status,
}

impl TestReplay {
    pub fn summary(&self) -> &'static str {
        match self.status {
            Status::Passed => "Original tests passed twice against the proposed code.",
            Status::Failed => {
                "The same original tests failed twice against the proposed code. Review the changed expectations."
            }
            Status::Unverified => {
                "Original test replay was inconclusive. Check collection, skips and repeatability before merging."
            }
        }
    }

    pub fn classify(&self, original: &str) -> Status {
        let (Some(control), Some(first), Some(second)) = (&self.control, &self.first, &self.second)
        else {
            return Status::Unverified;
        };
        if self.files.is_empty()
            || control.suite_id != original
            || control.collected == 0
            || control.failed != 0
            || control.failure_id.is_some()
            || control.skipped != 0
            || first.suite_id != original
            || first.collected != control.collected
            || first.skipped != 0
            || first.failed > first.collected
            || first != second
        {
            return Status::Unverified;
        }
        match (first.failed, &first.failure_id) {
            (0, None) => Status::Passed,
            (1.., Some(id)) if (id == original) == (first.failed == first.collected) => {
                Status::Failed
            }
            _ => Status::Unverified,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub image: String,
    pub baseline: Run,
    pub current: Run,
    pub regressions: Vec<String>,
    pub fixed: Vec<String>,
    pub removed_checks: Vec<String>,
    pub suite_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_replay: Option<TestReplay>,
}

impl Comparison {
    pub fn new(image: String, baseline: Run, current: Run) -> Self {
        let mut regressions = vec![];
        let mut fixed = vec![];
        let mut removed_checks = vec![];
        let mut inspect = |key: String, old: Status, new: Option<&Status>| match (old, new) {
            (_, None) => removed_checks.push(key),
            (Status::Passed, Some(Status::Failed)) => regressions.push(key),
            (Status::Failed, Some(Status::Passed)) => fixed.push(key),
            _ => {}
        };
        for (key, old) in &baseline.outcomes {
            inspect(key.clone(), *old, current.outcomes.get(key));
        }
        for (key, old) in &baseline.checks {
            inspect(format!("project {key}"), *old, current.checks.get(key));
        }
        let suite_changed = baseline.suite_id != current.suite_id;
        Self {
            image,
            baseline,
            current,
            regressions,
            fixed,
            removed_checks,
            suite_changed,
            test_replay: None,
        }
    }

    pub fn with_replay(mut self, replay: Option<TestReplay>) -> Self {
        if replay.as_ref().is_some_and(|r| r.status == Status::Failed) {
            self.regressions.push("original tests".into());
        }
        self.test_replay = replay;
        self
    }

    pub fn behavior(&self) -> Status {
        if self.baseline.incomplete()
            || self.current.incomplete()
            || !self.removed_checks.is_empty()
            || self
                .test_replay
                .as_ref()
                .is_some_and(|r| r.status == Status::Unverified)
        {
            return Status::Unverified;
        }
        Status::combine(
            self.current
                .outcomes
                .values()
                .chain(self.current.checks.values())
                .copied()
                .chain(self.test_replay.iter().map(|r| r.status)),
        )
    }
}

/// An operator exclusion and the supported files it left unread.
#[derive(Serialize)]
pub struct Excluded {
    pub path: String,
    pub files: usize,
    /// How many of them differ between two compared commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<usize>,
}

impl Excluded {
    /// Both numbers for a person.
    pub fn summary(&self) -> String {
        let changed = self.changed.map(|n| format!(", changed: {n}"));
        format!(
            "supported files: {}{}",
            self.files,
            changed.unwrap_or_default()
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub base_commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commit: Option<String>,
    pub baseline_id: String,
    pub snapshot_id: String,
    pub verdict: &'static str,
    pub behavior: Status,
    pub impact: Impact,
    pub findings: Vec<Issue>,
    pub unparsed: Vec<String>,
    /// Paths a trusted operator left out of a static review.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<Excluded>,
    pub existing: usize,
    pub resolved: usize,
    /// Digest of the operator plan used only for nightly npm checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_sha256: Option<String>,
    /// Direct npm script tools absent in two independent nightly controls.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub missing_tools: std::collections::BTreeMap<&'static str, &'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
}

impl Report {
    pub fn decide(&mut self) -> u8 {
        let blocked = self
            .findings
            .iter()
            .any(|i| i.priority == Priority::Blocker);
        let mut attention = !self.findings.is_empty();
        if let Some(pair) = &self.comparison {
            self.behavior = pair.behavior();
            if self.behavior == Status::Unverified {
                self.verdict = "incomplete";
                return 2;
            }
            attention |= pair.suite_changed;
        }
        if !self.unparsed.is_empty() {
            self.verdict = "incomplete";
            return 2;
        }
        self.verdict = if blocked || self.behavior == Status::Failed {
            "blocked"
        } else if attention {
            "review"
        } else {
            "no-new-findings"
        };
        u8::from(self.verdict != "no-new-findings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_requires_the_same_failures_and_a_clean_control() {
        let suite = "1".repeat(64);
        let clean = Trial {
            suite_id: suite.clone(),
            collected: 3,
            failed: 0,
            skipped: 0,
            failure_id: None,
        };
        let failure = Trial {
            failed: 1,
            failure_id: Some("2".repeat(64)),
            ..clean.clone()
        };
        let mut r = TestReplay {
            files: vec!["test.py".into()],
            control: Some(clean.clone()),
            first: Some(failure.clone()),
            second: Some(failure.clone()),
            status: Status::Unverified,
        };
        assert_eq!(r.classify(&suite), Status::Failed);
        r.second = None;
        assert_eq!(r.classify(&suite), Status::Unverified);
        r.second = Some(Trial {
            failure_id: Some("3".repeat(64)),
            ..failure.clone()
        });
        assert_eq!(r.classify(&suite), Status::Unverified);
        for bad in [
            Trial {
                skipped: 1,
                ..clean.clone()
            },
            Trial {
                collected: 2,
                ..clean.clone()
            },
            Trial {
                suite_id: "4".repeat(64),
                ..clean.clone()
            },
            Trial {
                failure_id: None,
                ..failure.clone()
            },
        ] {
            r.first = Some(bad.clone());
            r.second = Some(bad);
            assert_eq!(r.classify(&suite), Status::Unverified);
        }
        r.first = Some(clean.clone());
        r.second = Some(clean);
        assert_eq!(r.classify(&suite), Status::Passed);
        r.control = Some(failure);
        assert_eq!(r.classify(&suite), Status::Unverified);
    }
}

/// Only these failure categories can cross the selected test boundary.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureKind {
    Assertion,
    MissingFile,
    Import,
    Permission,
    Timeout,
    Process,
    Multiple,
    Other,
}

#[derive(Serialize)]
pub struct MissingInput {
    pub path: String,
    pub kind: &'static str,
    pub count: u32,
}

#[derive(Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureLine {
    pub line: u32,
    pub kind: FailureKind,
    pub count: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<FailureLine>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_inputs: Option<Vec<MissingInput>>,
    pub state: &'static str,
    pub failures: std::collections::BTreeMap<FailureKind, u32>,
    pub next: Vec<&'static str>,
}

/// Evidence for an operator-selected test file, independent of the full suite.
#[derive(Serialize)]
pub struct FileRun {
    pub test: String,
    pub status: crate::audit::Status,
    pub first: Option<Trial>,
    pub second: Option<Trial>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<FileDiagnostics>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedTrials {
    pub selection_id: String,
    pub tests: Vec<FileRun>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedReplay {
    pub base_commit: String,
    pub base_snapshot_id: String,
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<SelectedTrials>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<SelectedTrials>,
    /// Approved assertions on both revisions, in selected file order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case_changes: Option<Vec<Option<FixtureChange>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureChange {
    pub now_passing: u32,
    pub now_failing: u32,
    pub still_failing: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureProbe {
    pub fixtures: std::collections::BTreeMap<String, String>,
    pub selection_id: String,
    pub tests: Vec<FileRun>,
    pub changes: Vec<Option<FixtureChange>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedRuns {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture_probe: Option<FixtureProbe>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_replay: Option<SelectedReplay>,
    pub version: u8,
    pub snapshot_id: String,
    pub selection_id: String,
    pub fixtures: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub package_files: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shell_sources: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub image_tools: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_paths: Option<Vec<String>>,
    pub backend: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    pub framework: crate::audit::PythonTests,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub generated_helpers: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pytest_asyncio: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diagnose: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diagnose_inputs: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failure_lines: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_root: Option<String>,
    pub min_tests: u32,
    pub image: String,
    pub tests: Vec<FileRun>,
    pub status: crate::audit::Status,
}
