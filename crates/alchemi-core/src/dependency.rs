//! Offline dependency evidence. A matched path never establishes runtime behavior.
use crate::Severity;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub package: String,
    pub version: String,
    pub severity: Severity,
    pub paths: usize,
    /// Unique top-level packages introducing this version, including direct uses.
    pub via: Vec<String>,
    pub fixed_in: Vec<String>,
}
crate::heap!(Dependency {
    package,
    version,
    severity,
    paths,
    via,
    fixed_in
});

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub lockfile: String,
    pub reported_dependencies: usize,
    pub advisories: usize,
    pub paths: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnykInputs {
    pub id: String,
    pub scope: &'static str,
    pub lockfiles: usize,
    /// First sixteen inventoried lockfiles absent from the export.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unlisted: Vec<String>,
    pub projects: Vec<Project>,
}
