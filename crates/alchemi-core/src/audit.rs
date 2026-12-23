//! Version one of the repository audit. Only the input contract contains the oracle.
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    #[default]
    Node,
    Python,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PythonTests {
    Unittest,
    Pytest,
}

impl PythonTests {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unittest => "unittest",
            Self::Pytest => "pytest",
        }
    }
}

#[derive(Serialize)]
pub struct TestSuite {
    /// Local evidence only when CI requested per-failure identity.
    #[serde(skip)]
    pub failure_id: Option<String>,
    pub framework: &'static str,
    #[serde(rename = "minTests", skip_serializing_if = "Option::is_none")]
    pub min_tests: Option<u32>,
    pub id: String,
    pub collected: u32,
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct NodeTests {
    pub min_tests: u32,
}

fn node_tests<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<NodeTests>, D::Error> {
    NodeTests::deserialize(d).map(Some)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec<T> {
    pub version: u8,
    #[serde(default)]
    pub runtime: Runtime,
    #[serde(
        default,
        rename = "pythonTests",
        skip_serializing_if = "Option::is_none"
    )]
    pub python_tests: Option<PythonTests>,
    #[serde(
        default,
        rename = "nodeTests",
        deserialize_with = "node_tests",
        skip_serializing_if = "Option::is_none"
    )]
    pub node_tests: Option<NodeTests>,
    #[serde(
        default,
        rename = "nodeImports",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub node_imports: std::collections::BTreeMap<String, String>,
    pub requirements: Vec<Requirement<T>>,
    #[serde(default)]
    pub budgets: Budgets,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Requirement<T> {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub cases: Vec<Case<T>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_table"
    )]
    pub table: Option<crate::table::Table<T>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariants: Vec<crate::invariant::Invariant>,
    #[serde(skip)]
    pub generated: Vec<crate::invariant::Coverage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub journeys: Vec<crate::journey::Journey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api: Vec<crate::api::Scenario<T>>,
}

/// Exact built-in exception classes. Never deserialize free-form error data.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub enum ErrorClass {
    TypeError,
    RangeError,
    ValueError,
    IndexError,
    KeyError,
    #[serde(rename = "other")]
    Other,
}

impl TryFrom<String> for ErrorClass {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or("unsupported error class")
    }
}

impl ErrorClass {
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::TypeError,
            Self::RangeError,
            Self::ValueError,
            Self::IndexError,
            Self::KeyError,
            Self::Other,
        ]
        .into_iter()
        .find(|e| e.label() == name)
    }

    pub fn supported(self, runtime: Runtime) -> bool {
        match self {
            Self::Other => false,
            Self::TypeError => true,
            Self::RangeError => runtime == Runtime::Node,
            Self::ValueError | Self::IndexError | Self::KeyError => runtime == Runtime::Python,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TypeError => "TypeError",
            Self::RangeError => "RangeError",
            Self::ValueError => "ValueError",
            Self::IndexError => "IndexError",
            Self::KeyError => "KeyError",
            Self::Other => "other",
        }
    }
}

#[derive(Serialize)]
pub struct ErrorCheck {
    pub expected: ErrorClass,
    pub observed: Option<&'static str>,
}

// Explicit JSON null is a return value. Absence of the key is distinct.
fn supplied<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    bound(deserialize = "T: Deserialize<'de>")
)]
pub struct Case<T> {
    pub module: String,
    pub export: String,
    pub args: Vec<T>,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub expect: Option<T>,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub expect_error: Option<ErrorClass>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preserve_args: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_median_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scaling: Option<crate::scaling::Scaling<T>>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Budgets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_module_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_function_lines: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Passed,
    Failed,
    Unverified,
}

impl Status {
    pub fn combine(items: impl Iterator<Item = Self>) -> Self {
        let mut result = None;
        for status in items {
            match status {
                Self::Failed => return Self::Failed,
                Self::Unverified => result = Some(status),
                Self::Passed => {
                    result.get_or_insert(status);
                }
            }
        }
        result.unwrap_or(Self::Unverified)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputCheck {
    pub status: Status,
    pub changed_args: Vec<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_check: Option<ErrorCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_check: Option<InputCheck>,
    pub module: String,
    pub export: String,
    pub status: Status,
    pub evidence: String,
    pub samples: usize,
    pub median_ms: Option<f64>,
    pub max_median_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scaling: Option<crate::scaling::Measurement>,
    /// Record the actual comparison, independent of concurrent timing failures.
    #[serde(skip)]
    pub output_mismatch: bool,
}

impl Observation {
    pub fn mutated(&self) -> bool {
        self.input_check
            .as_ref()
            .is_some_and(|v| v.status == Status::Failed)
            || self
                .scaling
                .as_ref()
                .is_some_and(|v| !v.mutated_sizes.is_empty())
    }
}

#[derive(Serialize)]
pub struct Claim {
    pub id: String,
    pub title: String,
    pub status: Status,
    pub cases: Vec<Observation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<crate::table::Coverage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub invariants: Vec<crate::invariant::Coverage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub journeys: Vec<crate::journey::JourneyResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub api: Vec<crate::api::ScenarioResult>,
}

#[derive(Serialize)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub evidence: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite: Option<TestSuite>,
}

impl Check {
    pub fn is_test(&self) -> bool {
        matches!(self.name, "test" | "node:test")
    }

    // Only credit tests with detecting or missing a change when all test
    // stages agree. Prefer the check that carries collection evidence.
    pub fn agreed_test(checks: &[Self]) -> Option<&Self> {
        let chosen = checks
            .iter()
            .filter(|c| c.is_test())
            .max_by_key(|c| c.suite.is_some())?;
        checks
            .iter()
            .filter(|c| c.is_test())
            .all(|c| c.status == chosen.status)
            .then_some(chosen)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Blocker,
    Review,
}

#[derive(Clone, Serialize)]
pub struct Issue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency: Option<crate::dependency::Dependency>,
    #[serde(rename = "endLine", skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub priority: Priority,
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub title: String,
    pub evidence: String,
    pub action: String,
}
crate::heap!(Issue {
    dependency,
    end_line,
    priority,
    rule,
    file,
    line,
    title,
    evidence,
    action
});

#[derive(Serialize, Default)]
pub struct Impact {
    pub changed: Vec<String>,
    pub dependents: Vec<String>,
    pub tests: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Module {
    pub file: String,
    pub test: bool,
    pub bytes: usize,
    pub functions: usize,
    pub imports: Vec<String>,
    pub reached_by_test: Option<bool>,
}
crate::heap!(Module {
    file,
    test,
    bytes,
    functions,
    imports,
    reached_by_test
});

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub source_files: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_assets: Option<usize>,
    pub test_files: usize,
    pub passed: usize,
    pub failed: usize,
    pub unverified: usize,
    pub blockers: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    Linked,
    Added,
    Changed,
    Ambiguous,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistEntry {
    pub line: usize,
    pub kind: Link,
    pub requirement_id: String,
    pub requested_id: Option<String>,
    /// Source lines for the last N cases of this requirement, in order.
    pub example_lines: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<ChecklistScenario>,
}

/// One authored scenario may run twice. No inputs or expected text belong here.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistScenario {
    pub line: usize,
    pub first_journey: usize,
    pub viewports: Vec<crate::journey::Viewport>,
    pub steps: Vec<ChecklistStep>,
    pub assertions: Vec<ChecklistAssertion>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ChecklistStep {
    #[serde(rename = "verifyOnReload", skip_serializing_if = "std::ops::Not::not")]
    pub verify_on_reload: bool,
    #[serde(rename = "verifyOnRestart", skip_serializing_if = "std::ops::Not::not")]
    pub verify_on_restart: bool,
    pub line: usize,
    pub action: &'static str,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ChecklistAssertion {
    pub line: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub change: bool,
    pub id: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Checklist {
    pub id: String,
    pub entries: Vec<ChecklistEntry>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExampleBlock {
    /// Bullet line. For an unlinked promise, line is also the bullet line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub promise_line: Option<usize>,
    pub line: usize,
    pub requirement_id: String,
    pub example_lines: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported_line: Option<usize>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Examples {
    pub id: String,
    pub entries: Vec<ExampleBlock>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    pub version: u8,
    pub project: String,
    pub snapshot_id: String,
    pub runtime: Runtime,
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_inputs: Option<ReviewInputs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snyk_inputs: Option<crate::dependency::SnykInputs>,
    pub external_analyzers: Vec<&'static str>,
    pub contract: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checklist: Option<Checklist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub examples: Option<Examples>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openapi: Option<crate::api::OpenApi>,
    pub verdict: &'static str,
    pub summary: Summary,
    pub checks: Vec<Check>,
    pub requirements: Vec<Claim>,
    pub issues: Vec<Issue>,
    pub impact: Option<Impact>,
    pub modules: Vec<Module>,
}

impl Audit {
    pub fn test_suite(&self) -> Option<&TestSuite> {
        self.checks.iter().find_map(|check| check.suite.as_ref())
    }

    pub fn suite_id(&self) -> Option<String> {
        self.test_suite().map(|suite| suite.id.clone())
    }
}

/// Counts refer to distinct, byte-matched paths across all imported runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SarifIntegrity {
    pub scope: &'static str,
    pub runs: usize,
    pub files: usize,
    pub web_files: usize,
}

/// A preview of one canonical replacement. No proposed source crosses the report boundary.
#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub comment_id: String,
    pub source: &'static str,
    pub file: String,
    pub line: usize,
    pub end_line: usize,
    pub diff_id: String,
}

/// Additional evidence attached to a specific set of files, independent of the executable contract.
#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewInputs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestions: Option<Vec<Suggestion>>,
    pub id: String,
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sarif_integrity: Option<SarifIntegrity>,
    pub sarif_reports: usize,
    pub sarif_findings: usize,
    pub comments: usize,
    /// Zero-based issue indexes. Each group starts on the same line and spans distinct sources.
    pub overlaps: Vec<Vec<usize>>,
}

impl ReviewInputs {
    pub fn group(&mut self, issues: &[Issue]) {
        use std::collections::{BTreeMap, BTreeSet};
        let mut lines = BTreeMap::new();
        for (i, issue) in issues.iter().enumerate() {
            let rule = issue.rule.as_str();
            let Some((tool, tail)) = rule.split_once('.') else {
                continue;
            };
            let source = match tool {
                "sarif" => tail.split('.').next().unwrap_or(tail),
                "github" => tail,
                "alchemi" | "semgrep" | "gitleaks" | "osv" | "typescript" => tool,
                _ => continue,
            };
            let (sources, indices, imported) = lines
                .entry((&issue.file, issue.line))
                .or_insert_with(|| (BTreeSet::new(), Vec::new(), false));
            sources.insert(source.to_ascii_lowercase());
            indices.push(i);
            *imported |= matches!(tool, "sarif" | "github");
        }
        self.overlaps = lines
            .into_values()
            .filter_map(|(sources, indices, imported)| {
                (imported && sources.len() > 1).then_some(indices)
            })
            .collect();
        self.overlaps.sort();
    }
}

// Explicit null must not silently drop a set of acceptance checks.
fn present_table<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<crate::table::Table<T>>, D::Error> {
    crate::table::Table::deserialize(d).map(Some)
}
