//! Browser inputs are declarative. Only target IDs cross the boundary for assertions.
use crate::audit::Status;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Journey {
    pub page: String,
    pub viewport: Viewport,
    #[serde(default)]
    pub steps: Vec<Step>,
    pub expect: Vec<ExpectedText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_load_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lcp_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_layout_shift: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Viewport {
    Desktop,
    Mobile,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "camelCase")]
pub enum Step {
    Fill { id: String, value: String },
    Click { id: String },
    Press { key: Key },
    WaitFor { id: String },
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Key {
    Enter,
    Tab,
    Space,
    Escape,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedText {
    pub id: String,
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyResult {
    pub page: String,
    pub viewport: Viewport,
    pub status: Status,
    pub evidence: String,
    pub completed_steps: usize,
    pub assertions: usize,
    pub mismatches: Vec<String>,
    pub load_ms: Option<u32>,
    pub max_load_ms: Option<u32>,
    pub lcp_ms: Option<u32>,
    pub max_lcp_ms: Option<u32>,
    pub layout_shift: Option<f64>,
    pub max_layout_shift: Option<f64>,
    pub worst_interaction_ms: Option<u32>,
    pub overflow_px: Option<u32>,
    pub page_errors: Option<u32>,
    pub blocked_requests: Option<u32>,
    pub loaded_assets: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_assets: Option<Vec<String>>,
    pub accessibility: Option<Vec<Violation>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Violation {
    pub rule: String,
    pub impact: Impact,
    pub nodes: u32,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Impact {
    Minor,
    Moderate,
    Serious,
    Critical,
}
