//! Declarative requests for a single fresh local server. Results omit paths and bodies.
use crate::audit::Status;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Scenario<T> {
    pub module: String,
    pub export: String,
    pub steps: Vec<Step<T>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Put,
    Post,
    Patch,
    Delete,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Put => "PUT",
            Self::Post => "POST",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

// A JSON null request body differs from an omitted body.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Step<T> {
    pub method: Method,
    pub path: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub json: Option<T>,
    pub expect: Expected<T>,
}

#[derive(Serialize, Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    bound(deserialize = "T: Deserialize<'de>")
)]
pub enum Expected<T> {
    Schema {
        status: u16,
        schema: T,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        json: Option<T>,
    },
    Json {
        status: u16,
        json: T,
    },
    Empty {
        status: u16,
        empty: bool,
    },
}

impl<T> Expected<T> {
    pub fn code(&self) -> u16 {
        match self {
            Self::Schema { status, .. }
            | Self::Json { status, .. }
            | Self::Empty { status, .. } => *status,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioResult {
    pub module: String,
    pub export: String,
    pub status: Status,
    pub evidence: &'static str,
    pub steps: Vec<StepResult>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub method: Method,
    pub status: Status,
    pub expected_status: u16,
    pub expects_json: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_check: Option<SchemaCheck>,
    pub actual_status: Option<u16>,
    pub elapsed_ms: Option<u32>,
    pub mismatches: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct SchemaCheck {
    pub exact: bool,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<Violation>,
}

#[derive(Debug, Serialize)]
pub struct Violation {
    pub rule: &'static str,
    pub at: Vec<Position>,
}

/// One-based positions avoid exporting property names or response data.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Position {
    Property(usize),
    Required(usize),
    Item(usize),
}

impl StepResult {
    // A runtime error page alone does not demonstrate a wrong business result.
    pub fn witnessed(&self) -> bool {
        !self.mismatches.is_empty() && self.actual_status.is_some_and(|s| s < 500)
    }
}

pub fn key(id: &str, scenario: usize, step: usize) -> String {
    format!("{id} api {} step {}", scenario + 1, step + 1)
}

/// Source order is defined by sorted path keys, never by raw route names in evidence.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct OpenApi {
    pub id: String,
    pub entries: Vec<Operation>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub requirement_id: String,
    pub path_index: usize,
    pub line: usize,
    pub method: &'static str,
    pub examples: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_checks: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<&'static str>,
}
