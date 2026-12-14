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
