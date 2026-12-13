//! Observations about a rendered site. No product requirements are inferred.
use crate::{
    audit::Status,
    journey::{Impact, Viewport, Violation},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Reading {
    pub load_ms: u32,
    pub lcp_ms: Option<u32>,
    pub layout_shift: Option<f64>,
    pub overflow_px: u32,
    pub page_errors: u32,
    pub blocked_requests: u32,
    pub blank: bool,
    pub violations: Vec<Violation>,
    pub excluded_links: usize,
    pub total: usize,
    pub controls: Vec<Target>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub kind: Kind,
    #[serde(rename = "tabStop")]
    pub tab_stop: Option<u8>,
    /// One-based child indices starting at document.documentElement.
    pub path: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Button,
    Link,
    Toggle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    Responded,
    Navigated,
    MissingPage,
    MissingFragment,
    PageError,
    Overflow,
    Unreachable,
    Blank,
    Blocked,
    Unchanged,
    Unstable,
    Unavailable,
}

impl Effect {
    pub fn status(self) -> Status {
        match self {
            Self::Responded | Self::Navigated => Status::Passed,
            Self::Blocked
            | Self::Unchanged
            | Self::Unstable
            | Self::Unavailable
            | Self::MissingFragment => Status::Unverified,
            _ => Status::Failed,
        }
    }

    pub fn advice(self) -> &'static str {
        match self {
            Self::Responded => {
                "Rendered text or control state changed. Add a journey to check the expected result."
            }
            Self::Navigated => {
                "The page URL changed. Check the destination against the intended flow."
            }
            Self::MissingPage => {
                "Local navigation requested a missing file. Check the link or supply the complete static build."
            }
            Self::MissingFragment => {
                "No matching fragment target was found. Check the anchor or client-side router."
            }
            Self::PageError => {
                "An action triggered an uncaught error or dialog. Inspect its event handler."
            }
            Self::Overflow => {
                "Content became wider than the viewport. Check expanded panels and wrapping."
            }
            Self::Unreachable => {
                "The control could not be activated. Check for an overlay or moving target."
            }
            Self::Blank => "The action left a blank page. Check rendering and routing.",
            Self::Blocked => {
                "A request, download or popup could not be verified offline. Inspect the destination."
            }
            Self::Unchanged => {
                "Two attempts showed no text, control or URL change. Check the handler, prerequisites and delayed or visual effects."
            }
            Self::Unstable => {
                "The page, control or outcome varied. Reproduce in a focused journey."
            }
            Self::Unavailable => {
                "The browser did not provide a valid action result. Check the runner and deadline."
            }
        }
    }
}

#[derive(Serialize)]
pub struct Action {
    pub runs: Vec<Effect>,
    pub effect: Effect,
    pub advice: &'static str,
}

impl Action {
    pub fn new(first: Effect, repeat: Option<Effect>) -> Self {
        let effect = match repeat {
            Some(other) if first != other => Effect::Unstable,
            None if first == Effect::Unchanged || first.status() == Status::Failed => {
                Effect::Unavailable
            }
            _ => first,
        };
        let runs = std::iter::once(first).chain(repeat).collect();
        Self {
            runs,
            effect,
            advice: effect.advice(),
        }
    }
}

#[derive(Serialize)]
pub struct View {
    pub page: String,
    pub viewport: Viewport,
    pub status: Status,
    pub reading: Option<Reading>,
    pub actions: Vec<Action>,
}

impl View {
    pub fn classify(&self) -> Status {
        let Some(r) = &self.reading else {
            return Status::Unverified;
        };
        if r.blank
            || r.page_errors > 0
            || r.overflow_px > 0
            || r.violations
                .iter()
                .any(|v| matches!(v.impact, Impact::Serious | Impact::Critical))
            || self
                .actions
                .iter()
                .any(|a| a.effect.status() == Status::Failed)
        {
            return Status::Failed;
        }
        if r.blocked_requests > 0
            || (matches!(self.viewport, Viewport::Desktop)
                && r.controls.iter().any(|c| c.tab_stop.is_none()))
            || self.actions.len() != r.total
            || self.actions.len() != r.controls.len()
            || self
                .actions
                .iter()
                .any(|a| a.effect.status() == Status::Unverified)
        {
            return Status::Unverified;
        }
        Status::Passed
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub passed: usize,
    pub failed: usize,
    pub unverified: usize,
    pub actions: usize,
    pub skipped: usize,
    pub excluded_links: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u8,
    pub snapshot_id: String,
    pub image: String,
    pub limit: u8,
    pub pages_available: usize,
    pub views: Vec<View>,
    pub summary: Summary,
    pub verdict: &'static str,
}

impl Report {
    pub fn finish(&mut self) {
        let mut s = Summary::default();
        for view in &mut self.views {
            view.status = view.classify();
            match view.status {
                Status::Failed => s.failed += 1,
                Status::Passed => s.passed += 1,
                Status::Unverified => s.unverified += 1,
            }
            s.actions += view.actions.len();
            if let Some(r) = &view.reading {
                s.skipped += r.total.saturating_sub(view.actions.len());
                s.excluded_links += r.excluded_links;
            }
        }
        self.verdict = if s.failed > 0 {
            "failed"
        } else if s.unverified > 0 || s.passed == 0 {
            "incomplete"
        } else {
            "clear"
        };
        self.summary = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absence_of_feedback_requires_a_repeat_and_never_proves_a_defect() {
        use Effect::*;
        assert_eq!(Action::new(Unchanged, None).effect, Unavailable);
        assert_eq!(Action::new(Unchanged, Some(Responded)).effect, Unstable);
        assert_eq!(
            Action::new(Unchanged, Some(Unchanged)).effect.status(),
            Status::Unverified
        );
    }

    #[test]
    fn action_failures_need_two_matching_observations() {
        use Effect::*;
        assert_eq!(Action::new(Overflow, None).effect, Unavailable);
        assert_eq!(Action::new(Overflow, Some(Responded)).effect, Unstable);
        assert_eq!(Action::new(Overflow, Some(Overflow)).effect, Overflow);
    }

    #[test]
    fn responsive_controls_alone_do_not_clear_a_view() {
        let reading = Reading {
            load_ms: 1,
            lcp_ms: None,
            layout_shift: None,
            overflow_px: 0,
            page_errors: 0,
            blocked_requests: 0,
            blank: false,
            violations: vec![],
            excluded_links: 0,
            total: 1,
            controls: vec![Target {
                kind: Kind::Button,
                tab_stop: None,
                path: vec![2, 1],
            }],
        };
        let mut view = View {
            page: "index.html".into(),
            viewport: Viewport::Desktop,
            reading: Some(reading),
            actions: vec![Action::new(Effect::Responded, None)],
            status: Status::Unverified,
        };
        assert_eq!(view.classify(), Status::Unverified);
        view.viewport = Viewport::Mobile;
        assert_eq!(view.classify(), Status::Passed);
        view.reading.as_mut().unwrap().total = 2;
        assert_eq!(view.classify(), Status::Unverified);
        let reading = view.reading.as_mut().unwrap();
        reading.total = 1;
        reading.blocked_requests = 1;
        assert_eq!(view.classify(), Status::Unverified);
        view.reading.as_mut().unwrap().violations.push(Violation {
            rule: "color-contrast".into(),
            impact: Impact::Serious,
            nodes: 1,
        });
        assert_eq!(view.classify(), Status::Failed);
    }
}
