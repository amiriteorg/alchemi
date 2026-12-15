//! Static test candidates. No execution result is inferred from a link.
use crate::audit::Status;
use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Import,
    WorkspaceImport,
    FileLoad,
    RustDependency,
    SwiftCall,
}

#[derive(Clone, Copy, Serialize)]
pub struct Step<'a> {
    pub file: &'a str,
    pub line: usize,
    pub kind: Kind,
    pub target: &'a str,
}

#[derive(Serialize)]
pub struct TestPath<'a> {
    pub test: &'a str,
    pub steps: Vec<Step<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report<'a> {
    pub version: u8,
    pub snapshot_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    pub focus: &'a str,
    pub behavior: Status,
    pub total: usize,
    pub truncated: bool,
    pub tests: Vec<TestPath<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded_python: Option<EmbeddedPython<'a>>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedSite<'a> {
    pub test: &'a str,
    pub call_line: usize,
    pub launch_line: usize,
    pub import_line: usize,
}

#[derive(Serialize)]
pub struct EmbeddedPython<'a> {
    pub total: usize,
    pub truncated: bool,
    pub sites: Vec<EmbeddedSite<'a>>,
}

#[derive(Serialize)]
pub struct Assignment<'a> {
    pub focus: &'a str,
    pub steps: Vec<Step<'a>>,
}

#[derive(Serialize)]
pub struct PlannedTest<'a> {
    pub test: &'a str,
    pub requested: bool,
    pub paths: Vec<Assignment<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan<'a> {
    pub version: u8,
    pub snapshot_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    pub behavior: Status,
    pub tests: Vec<PlannedTest<'a>>,
    pub unlinked: Vec<&'a str>,
}

/// Optional nightly artifact kept separate from review findings and test results.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedInventory<'a> {
    pub version: u8,
    pub head_commit: &'a str,
    pub snapshot_id: &'a str,
    pub behavior: Status,
    pub modules: std::collections::BTreeMap<&'a str, EmbeddedPython<'a>>,
}

#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}

#[derive(Serialize)]
pub struct Change<'a> {
    pub file: &'a str,
    pub kind: ChangeKind,
    pub traceable: bool,
}

/// Both plans cover the same diff, using the links available on each side.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison<'a> {
    pub version: u8,
    pub kind: &'static str,
    pub behavior: Status,
    pub target_commit: &'a str,
    pub base_commit: &'a str,
    pub head_commit: &'a str,
    pub changes: Vec<Change<'a>>,
    pub before: Plan<'a>,
    pub after: Plan<'a>,
}
