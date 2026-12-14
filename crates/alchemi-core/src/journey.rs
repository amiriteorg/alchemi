//! Browser inputs are declarative. Only target selectors cross the boundary for assertions.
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<PerformanceLimits>,
}

#[derive(Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PerformanceLimits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_script_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_layout_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_layout_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_blocking_resources: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_asset_bytes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_interaction_ms: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Performance {
    pub limits: PerformanceLimits,
    pub sample: Option<PerformanceSample>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceSample {
    pub script_ms: Option<u32>,
    pub layout_ms: Option<u32>,
    pub layout_count: Option<u32>,
    pub blocking_resources: Option<u32>,
    pub asset_bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Viewport {
    Desktop,
    Mobile,
}

/// Only one selector family is allowed. Flattening keeps existing ID contracts byte-stable.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Target {
    Id { id: String },
    Label { label: String },
    Named { role: String, name: String },
    Role { role: String },
}

impl Target {
    pub fn kind(&self) -> &str {
        match self {
            Self::Id { .. } => "id",
            Self::Label { .. } => "label",
            Self::Named { role, .. } | Self::Role { role } => role,
        }
    }

    /// The reserved @ prefix is outside the ID alphabet.
    pub fn reference(&self, number: usize) -> String {
        match self {
            Self::Id { id } => id.clone(),
            _ => format!("@{number}"),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Fill {
    #[serde(flatten)]
    pub target: Target,
    pub value: String,
    #[serde(
        rename = "verifyOnReload",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub verify_on_reload: bool,
    #[serde(
        rename = "verifyOnRestart",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub verify_on_restart: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "camelCase")]
pub enum Step {
    Fill(Fill),
    Click(Target),
    Press { key: Key },
    WaitFor(Target),
}

impl Step {
    pub fn persistence(&self) -> Option<&Fill> {
        match self {
            Self::Fill(f) if f.verify_on_reload || f.verify_on_restart => Some(f),
            _ => None,
        }
    }

    pub fn target(&self) -> Option<&Target> {
        match self {
            Self::Fill(fill) => Some(&fill.target),
            Self::Click(t) | Self::WaitFor(t) => Some(t),
            Self::Press { .. } => None,
        }
    }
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
pub struct ExpectedText {
    #[serde(flatten)]
    pub target: Target,
    pub text: String,
    #[serde(
        default,
        deserialize_with = "starting_text",
        skip_serializing_if = "Option::is_none"
    )]
    pub from: Option<String>,
}

// An explicit null must never silently remove the control run.
fn starting_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    pub step: usize,
    pub action: &'static str,
    pub control_ms: Option<u32>,
    pub checks: Vec<ChangeCheck>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeCheck {
    pub assertion: usize,
    pub reference: String,
    pub before: Status,
    pub after: Status,
    pub without_action: Status,
}

impl Journey {
    pub fn reload_checks(&self) -> Vec<ReloadCheck> {
        self.steps
            .iter()
            .enumerate()
            .filter_map(|(i, step)| {
                let fill = step.persistence()?;
                Some(ReloadCheck {
                    step: i + 1,
                    distinct_start: Status::Unverified,
                    before_reload: Status::Unverified,
                    after_reload: Status::Unverified,
                    after_restart: fill.verify_on_restart.then_some(Status::Unverified),
                })
            })
            .collect()
    }

    pub fn changes(&self) -> bool {
        self.expect.iter().any(|e| e.from.is_some())
    }

    pub fn transition(&self) -> Option<Transition> {
        if !self.changes() {
            return None;
        }
        let (index, action) = self.steps.iter().enumerate().rev().find_map(|(i, step)| {
            let action = match step {
                Step::Click(_) => "click",
                Step::Fill(_) => "fill",
                Step::Press { .. } => "press",
                Step::WaitFor(_) => return None,
            };
            Some((i, action))
        })?;
        let checks = self
            .expect
            .iter()
            .enumerate()
            .filter(|(_, e)| e.from.is_some())
            .map(|(i, e)| ChangeCheck {
                assertion: i + 1,
                reference: e.target.reference(i + 1),
                before: Status::Unverified,
                after: Status::Unverified,
                without_action: Status::Unverified,
            })
            .collect();
        Some(Transition {
            step: index + 1,
            action,
            control_ms: None,
            checks,
        })
    }
}

#[derive(Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Problem {
    Missing,
    Ambiguous,
    Unavailable,
}

#[derive(Serialize)]
pub struct Selector {
    pub by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

#[derive(Serialize)]
pub struct Selectors {
    pub steps: Vec<Selector>,
    pub assertions: Vec<Selector>,
}

impl Journey {
    pub fn selectors(&self) -> Option<Selectors> {
        let selector = |by: &str| Selector {
            by: by.to_owned(),
            problem: None,
        };
        let steps: Vec<_> = self
            .steps
            .iter()
            .map(|s| selector(s.target().map_or("key", Target::kind)))
            .collect();
        let assertions: Vec<_> = self
            .expect
            .iter()
            .map(|a| selector(a.target.kind()))
            .collect();
        (self.changes()
            || self.performance.is_some()
            || self.steps.iter().any(|s| s.persistence().is_some())
            || steps
                .iter()
                .chain(&assertions)
                .any(|s| !matches!(s.by.as_str(), "id" | "key")))
        .then_some(Selectors { steps, assertions })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReloadCheck {
    pub step: usize,
    pub distinct_start: Status,
    pub before_reload: Status,
    pub after_reload: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_restart: Option<Status>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JourneyResult {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reload_checks: Vec<ReloadCheck>,
    pub page: String,
    pub viewport: Viewport,
    pub status: Status,
    pub evidence: String,
    pub completed_steps: usize,
    pub assertions: usize,
    pub mismatches: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selectors: Option<Selectors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    pub load_ms: Option<u32>,
    pub max_load_ms: Option<u32>,
    pub lcp_ms: Option<u32>,
    pub max_lcp_ms: Option<u32>,
    pub layout_shift: Option<f64>,
    pub max_layout_shift: Option<f64>,
    pub worst_interaction_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<Performance>,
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

/// Evidence for one browser visit to an independently generated page.
#[derive(Serialize)]
pub struct RenderedJourney {
    pub result: JourneyResult,
    pub issues: Vec<crate::audit::Issue>,
}

/// Evidence for a pinned, self-contained artifact. No HTML, source or log fields.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderReport {
    pub version: u8,
    pub commit: String,
    pub plan_sha256: String,
    pub python_image: String,
    pub browser_image: String,
    pub inputs: usize,
    pub page_sha256: String,
    pub page_bytes: usize,
    pub status: Status,
    pub attempts: [Vec<RenderedJourney>; 2],
}

/// Result of comparing two committed pages under one operator-owned plan.
#[derive(Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum RenderFixOutcome {
    JourneysVerified,
    CandidateFailed,
    BaselinePassed,
    UnchangedPage,
    ReviewRequired,
    Incomplete,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderFixReport {
    pub version: u8,
    pub outcome: RenderFixOutcome,
    pub changed_files: usize,
    pub baseline: RenderReport,
    pub candidate: RenderReport,
}
