mod performance;
mod transition;
use crate::{sandbox::Runner, sources};
use alchemi_core::{
    audit::{Issue, Priority, Status},
    journey::{Impact, Journey, JourneyResult, Problem, Target, Violation},
};
use anyhow::Result;
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, path::Path};

// A blocker can take precedence over a missing sample in a normal journey.
// A repair proof requires the requested observations even on the failing side.
pub(super) fn missing_samples(r: &JourneyResult) -> bool {
    r.reload_checks.iter().any(|c| {
        c.after_reload == Status::Unverified || c.after_restart == Some(Status::Unverified)
    }) || r.transition.as_ref().is_some_and(|t| {
        t.checks
            .iter()
            .any(|c| [c.before, c.after, c.without_action].contains(&Status::Unverified))
    }) || r.max_lcp_ms.is_some() && r.lcp_ms.is_none()
        || r.max_layout_shift.is_some() && r.layout_shift.is_none()
        || r.performance
            .as_ref()
            .is_some_and(|p| performance::check(p, r.worst_interaction_ms, &mut |_, _, _, _, _| {}))
}

fn binary(file: &str) -> bool {
    matches!(
        file.rsplit_once('.').map(|s| s.1),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" | "avif" | "woff" | "woff2")
    )
}

// Extra files only collected when the contract declares a journey.
pub(super) fn asset(file: &str) -> bool {
    binary(file) || file.ends_with(".html") || file.ends_with(".css") || file.ends_with(".svg")
}

pub(super) fn available(file: &str) -> bool {
    !file.split('/').any(|part| part.starts_with('.'))
        && (asset(file) || file.ends_with(".js") || file.ends_with(".mjs"))
}

pub(super) fn read(path: &Path, file: &str) -> Result<String> {
    decode(sources::read_bytes(path)?, file)
}

pub(super) fn decode(bytes: Vec<u8>, file: &str) -> Result<String> {
    if !binary(file) {
        return String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("expected UTF-8"));
    }
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(encoded, "{b:02x}")?;
    }
    Ok(encoded)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReloadSample {
    step: usize,
    distinct_start: bool,
    before_reload: bool,
    after_reload: Option<bool>,
    after_restart: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Reply {
    #[serde(default)]
    reload_checks: Vec<ReloadSample>,
    before: Option<Vec<Option<String>>>,
    elapsed_ms: Option<u32>,
    completed_steps: usize,
    step_problem: Option<Problem>,
    assertion_problems: Vec<Option<Problem>>,
    texts: Vec<Option<String>>,
    load_ms: u32,
    lcp_ms: Option<u32>,
    layout_shift: Option<f64>,
    worst_interaction_ms: Option<u32>,
    profile: Option<performance::Counters>,
    overflow_px: u32,
    page_errors: u32,
    blocked_requests: u32,
    loaded: std::collections::BTreeSet<String>,
    violations: Vec<Violation>,
}

type Assets<'a> = BTreeMap<&'a str, &'a str>;

struct Control<'a> {
    primary: &'a Journey,
    hold_ms: u32,
}

fn request(j: &Journey, files: &Assets, control: Option<Control<'_>>) -> serde_json::Value {
    let mut data = serde_json::json!({
        "files":files,"page":j.page,"viewport":j.viewport,"steps":j.steps,
        "targets":j.expect.iter().map(|e|&e.target).collect::<Vec<_>>(),
    });
    if j.performance.is_some() {
        data["profile"] = true.into();
    }
    if let Some(t) = j.transition() {
        data["probe"] = serde_json::json!({"index":t.step-1,"targets":t.checks.iter().map(|c|c.assertion-1).collect::<Vec<_>>()});
    }
    // Give the replay the same browser mode, always with an independent, empty profile.
    let primary = if let Some(control) = control {
        data["holdMs"] = control.hold_ms.into();
        control.primary
    } else {
        j
    };
    if primary
        .steps
        .iter()
        .any(|s| s.persistence().is_some_and(|f| f.verify_on_restart))
    {
        data["persistentProfile"] = true.into();
    }
    data
}

fn collect(
    j: &Journey,
    files: &Assets,
    runner: &Runner,
    control: Option<Control<'_>>,
) -> Option<Reply> {
    let data = request(j, files, control);
    let bytes = runner.journey(&data.to_string()).ok()?;
    let reply: Reply = serde_json::from_slice(&bytes).ok()?;
    let probe = j
        .transition()
        .filter(|t| reply.completed_steps >= t.step - 1);
    let checks = if reply.step_problem.is_none() {
        j.reload_checks()
    } else {
        vec![]
    };
    let restarted = reply
        .reload_checks
        .iter()
        .any(|sample| sample.after_restart.is_some());
    (reply.completed_steps <= j.steps.len()
        && reply.reload_checks.len() == checks.len()
        && reply.reload_checks.iter().zip(checks).all(|(sample, c)| {
            sample.step == c.step
                && sample.after_restart.is_some() == (restarted && c.after_restart.is_some())
                && (!restarted || sample.after_reload.is_some())
                && sample.after_reload.is_some() == reply.reload_checks[0].after_reload.is_some()
        })
        && reply.before.as_ref().map(Vec::len) == probe.as_ref().map(|t| t.checks.len())
        && reply.elapsed_ms.is_some() == (probe.is_some() && reply.step_problem.is_none())
        && reply.elapsed_ms.is_none_or(|ms| ms <= 10000)
        && reply.loaded.contains(&j.page)
        && reply
            .loaded
            .iter()
            .all(|asset| files.contains_key(asset.as_str()))
        && reply.texts.len() == j.expect.len()
        && reply.assertion_problems.len() == j.expect.len()
        && (reply.step_problem.is_some() == (reply.completed_steps < j.steps.len()))
        && reply
            .texts
            .iter()
            .zip(&reply.assertion_problems)
            .all(|(text, problem)| {
                if reply.step_problem.is_some() {
                    text.is_none() && problem.is_none()
                } else {
                    text.is_some() != problem.is_some()
                }
            })
        && reply.profile.is_some() == j.performance.is_some()
        && reply
            .profile
            .as_ref()
            .is_none_or(performance::Counters::valid)
        && reply.load_ms <= 10000
        && reply.lcp_ms.is_none_or(|ms| ms <= 10000)
        && reply.worst_interaction_ms.is_none_or(|ms| ms <= 10000)
        && reply.layout_shift.is_none_or(|v| v >= 0.0 && v.is_finite())
        && reply.violations.len() <= 256
        && reply.violations.iter().all(|v| {
            v.nodes > 0
                && (1..=80).contains(&v.rule.len())
                && v.rule
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }))
    .then_some(reply)
}

fn describe(problem: Option<Problem>) -> &'static str {
    match problem {
        Some(Problem::Missing) => "No matching element was found.",
        Some(Problem::Ambiguous) => "Multiple elements matched. Use a unique target.",
        _ => "Check that the element is visible and available.",
    }
}

fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn observe(
    j: &Journey,
    assets: &Assets,
    runner: Option<&Runner>,
    id: &str,
    number: usize,
    issues: &mut Vec<Issue>,
) -> JourneyResult {
    let mut result = JourneyResult {
        page: j.page.clone(),
        viewport: j.viewport,
        status: Status::Unverified,
        evidence: String::new(),
        completed_steps: 0,
        assertions: j.expect.len(),
        mismatches: vec![],
        selectors: j.selectors(),
        transition: j.transition(),
        reload_checks: j.reload_checks(),
        load_ms: None,
        lcp_ms: None,
        max_lcp_ms: j.max_lcp_ms,
        layout_shift: None,
        max_layout_shift: j.max_layout_shift,
        worst_interaction_ms: None,
        performance: j
            .performance
            .map(|limits| alchemi_core::journey::Performance {
                limits,
                sample: None,
            }),
        max_load_ms: j.max_load_ms,
        overflow_px: None,
        page_errors: None,
        blocked_requests: None,
        loaded_assets: None,
        changed_assets: None,
        accessibility: None,
    };
    if !assets.contains_key(j.page.as_str()) {
        result.evidence =
            "Page missing from the snapshot. Check the entry point and ignore rules.".into();
        return result;
    }
    let Some(runner) = runner else {
        result.evidence =
            "Supply a local browser image and Docker socket to run this journey.".into();
        return result;
    };
    let Some(reply) = collect(j, assets, runner, None) else {
        result.evidence =
            "Browser unavailable. Check the image, engine, response size and deadline.".into();
        return result;
    };
    if let Some(proof) = &mut result.transition {
        transition::observe(proof, j, &reply, assets, runner);
    }
    if let (Some(perf), Some(counters)) = (&mut result.performance, reply.profile) {
        perf.sample = Some(counters.sample(&reply.loaded, assets));
    }
    result.loaded_assets = Some(reply.loaded.into_iter().collect());
    result.completed_steps = reply.completed_steps;
    result.load_ms = Some(reply.load_ms);
    result.lcp_ms = reply.lcp_ms;
    result.layout_shift = reply.layout_shift;
    result.worst_interaction_ms = reply.worst_interaction_ms;
    result.overflow_px = Some(reply.overflow_px);
    result.page_errors = Some(reply.page_errors);
    result.blocked_requests = Some(reply.blocked_requests);
    let mut failures = vec![];
    let mut add = |priority: Priority, rule: &str, title: &str, detail: String, action: &str| {
        if priority == Priority::Blocker {
            failures.push(detail.clone());
        }
        issues.push(Issue {
            dependency: None,
            end_line: None,
            priority,
            rule: rule.into(),
            file: j.page.clone(),
            line: 1,
            title: title.into(),
            evidence: format!("{id} journey {number} ({:?}). {detail}", j.viewport),
            action: action.into(),
        });
    };
    if let Some(selectors) = &mut result.selectors {
        if let Some(step) = selectors.steps.get_mut(reply.completed_steps) {
            step.problem = reply.step_problem;
        }
        for (target, problem) in selectors
            .assertions
            .iter_mut()
            .zip(reply.assertion_problems.iter().copied())
        {
            target.problem = problem;
        }
    }
    if reply.completed_steps < j.steps.len() {
        add(
            Priority::Blocker,
            "browser.interaction",
            "A user action could not complete",
            if result.selectors.is_some() {
                format!(
                    "Step {} failed. {}",
                    reply.completed_steps + 1,
                    describe(reply.step_problem)
                )
            } else {
                format!("Step {} failed.", reply.completed_steps + 1)
            },
            if result.selectors.is_some() {
                "Check for a unique accessible target, visibility and enabled state."
            } else {
                "Check the target ID, visibility, focus and enabled state."
            },
        );
    } else {
        for (i, (expected, actual)) in j.expect.iter().zip(reply.texts).enumerate() {
            if actual.as_deref().map(normalized) != Some(normalized(&expected.text)) {
                result.mismatches.push(expected.target.reference(i + 1));
                let detail = match &expected.target {
                    Target::Id { id } if actual.is_some() => {
                        format!("Visible text differs at #{id}.")
                    }
                    Target::Id { id } => format!("Expected one visible, unobstructed #{id}."),
                    t if actual.is_some() => format!(
                        "Visible text differs at assertion {} ({}).",
                        i + 1,
                        t.kind()
                    ),
                    t => format!(
                        "Assertion {} ({}). {}",
                        i + 1,
                        t.kind(),
                        describe(reply.assertion_problems[i])
                    ),
                };
                add(
                    Priority::Blocker,
                    "browser.result",
                    "The displayed result missed the requirement",
                    detail,
                    "Reproduce the journey and check the rendered value and event handler.",
                );
            }
        }
    }
    let status = |ok| if ok { Status::Passed } else { Status::Failed };
    for (check, sample) in result.reload_checks.iter_mut().zip(reply.reload_checks) {
        check.distinct_start = status(sample.distinct_start);
        check.before_reload = status(sample.before_reload);
        check.after_reload = sample.after_reload.map_or(Status::Unverified, status);
        let step = check.step;
        if let Some(ok) = sample.after_restart {
            check.after_restart = Some(status(ok));
            if !ok {
                add(
                    Priority::Blocker,
                    "browser.restart",
                    "The edit was missing after restarting the browser",
                    format!("Step {step} could not recover the entered value on a new visit."),
                    "Check for session-only storage and confirm the editor restores saved data on startup.",
                );
            }
        }
        if !sample.distinct_start {
            add(
                Priority::Blocker,
                "browser.reload-start",
                "The field needs a distinct starting value",
                format!("Step {step} did not start with a visible, different value."),
                "Use a different sample value and a unique visible text input or textarea.",
            );
        }
        if !sample.before_reload {
            add(
                Priority::Blocker,
                "browser.reload-before",
                "The edit was missing before reload",
                format!("Step {step} did not retain the entered value on the original page."),
                "Keep the field visible on the entry page and check for resets or formatting changes.",
            );
        } else if sample.after_reload == Some(false) {
            add(
                Priority::Blocker,
                "browser.reload-after",
                "The edit disappeared on reload",
                format!(
                    "Step {step} matched before reload but the field was missing or different afterward."
                ),
                "Check the save handler and restore the saved value when the editor loads.",
            );
        }
    }
    let mut missing_control = false;
    if let Some(proof) = &result.transition {
        for check in &proof.checks {
            if check.before == Status::Failed {
                add(
                    Priority::Blocker,
                    "browser.before",
                    "The initial state missed the requirement",
                    format!(
                        "Assertion {} failed before step {}.",
                        check.assertion, proof.step
                    ),
                    "Check the initial display and whether an earlier step already changed it.",
                );
            }
            if check.without_action == Status::Failed {
                add(
                    Priority::Blocker,
                    "browser.control",
                    "The starting state did not hold without the action",
                    format!(
                        "Assertion {} failed with step {} omitted.",
                        check.assertion, proof.step
                    ),
                    "Inspect automatic updates, timers and default content. Repeat with the control unchanged.",
                );
            }
            missing_control |= check.without_action == Status::Unverified;
        }
    }
    if reply.overflow_px > 0 {
        add(
            Priority::Blocker,
            "browser.overflow",
            "Content extends beyond the viewport",
            format!("Horizontal overflow of {} CSS pixels.", reply.overflow_px),
            "Check the viewport meta tag, fixed widths and wrapping at this screen size.",
        );
    }
    if reply.page_errors > 0 {
        add(
            Priority::Blocker,
            "browser.page-error",
            "An uncaught error or dialog interrupted the page",
            format!("{} page errors or dialogs.", reply.page_errors),
            "Reproduce locally and handle the failing browser operation.",
        );
    }
    if let Some(max) = j.max_load_ms
        && reply.load_ms > max
    {
        add(
            Priority::Blocker,
            "budget.page-load",
            "Page load exceeded its budget",
            format!("Load took {} ms against {max} ms.", reply.load_ms),
            "Inspect startup work and remove blocking resources. Repeat under the same CPU limit.",
        );
    }
    if let (Some(ms), Some(limit)) = (reply.lcp_ms, j.max_lcp_ms)
        && ms > limit
    {
        add(
            Priority::Blocker,
            "budget.lcp",
            "Largest contentful paint exceeded its budget",
            format!("LCP took {ms} ms against {limit} ms."),
            "Prioritize the main content and defer nonessential startup work.",
        );
    }
    if let (Some(shift), Some(limit)) = (reply.layout_shift, j.max_layout_shift)
        && shift > limit
    {
        add(
            Priority::Blocker,
            "budget.layout-shift",
            "Layout shift exceeded its budget",
            format!("Observed CLS {shift:.4} against {limit}."),
            "Reserve space for images, text and asynchronously inserted content.",
        );
    }
    let missing_performance = result
        .performance
        .as_ref()
        .is_some_and(|perf| performance::check(perf, reply.worst_interaction_ms, &mut add));
    for violation in &reply.violations {
        let priority = match violation.impact {
            Impact::Serious | Impact::Critical => Priority::Blocker,
            _ => Priority::Review,
        };
        let action = match violation.rule.as_str() {
            "label" => "Associate each form field with a visible label.",
            "button-name" | "link-name" => "Give each control a descriptive accessible name.",
            "image-alt" => {
                "Describe informative images and mark decorative images with empty alt text."
            }
            "color-contrast" => "Increase the contrast between the text and its background.",
            _ => {
                "Inspect this axe rule in the final page state and verify with assistive technology."
            }
        };
        add(
            priority,
            &format!("axe.{}", violation.rule),
            "Accessibility violation in the rendered page",
            format!(
                "{} ({:?}) affected {} element(s).",
                violation.rule, violation.impact, violation.nodes
            ),
            action,
        );
    }
    if reply.blocked_requests > 0 {
        add(
            Priority::Review,
            "browser.blocked-request",
            "Offline snapshot could not satisfy every request",
            format!("{} requests blocked.", reply.blocked_requests),
            "Bundle required resources locally and check the asset paths.",
        );
    }
    result.accessibility = Some(reply.violations);
    if !failures.is_empty() {
        result.status = Status::Failed;
        result.evidence = failures.join(" ");
    } else if result
        .reload_checks
        .iter()
        .any(|c| c.after_reload == Status::Unverified)
    {
        result.evidence =
            "No complete reload sample. Check navigation and browser timeouts.".into();
    } else if result
        .reload_checks
        .iter()
        .any(|c| c.after_restart == Some(Status::Unverified))
    {
        result.evidence =
            "No complete browser restart sample. Check the image, profile and deadline.".into();
    } else if missing_control {
        result.evidence =
            "No usable replay without the action. Check the browser, requests and control duration."
                .into();
    } else if missing_performance
        || j.max_lcp_ms.is_some() && reply.lcp_ms.is_none()
        || j.max_layout_shift.is_some() && reply.layout_shift.is_none()
    {
        result.evidence = "No browser sample for a requested performance budget.".into();
    } else if reply.blocked_requests > 0 {
        result.evidence = "Blocked requests left this journey incomplete.".into();
    } else {
        result.status = Status::Passed;
        result.evidence = if result.transition.is_some() {
            "The visible result changed as expected and the starting state held without the action."
                .into()
        } else {
            "Visible results matched. No blocking browser findings.".into()
        };
        if result
            .reload_checks
            .iter()
            .any(|c| c.after_restart.is_some())
        {
            result.evidence.push_str(" All marked edits survived reload. Restart checks passed in a new browser process.");
        } else if !result.reload_checks.is_empty() {
            result
                .evidence
                .push_str(" Entered values survived one reload.");
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selectors_cross_the_assertion_boundary() {
        let j:Journey=serde_json::from_value(serde_json::json!({
            "page":"index.html","viewport":"desktop","performance":{"maxScriptMs":3427},
            "steps":[{"action":"fill","label":"People","value":"3"}],
            "expect":[{"role":"status","name":"Total","text":"PRIVATE_answer"},{"id":"details","text":"PRIVATE_summary"}]
        })).unwrap();
        let data = request(&j, &Assets::new(), None);
        assert_eq!(
            data["targets"],
            serde_json::json!([{"role":"status","name":"Total"},{"id":"details"}])
        );
        assert_eq!(data["profile"], true);
        assert!(!data.to_string().contains("3427") && !data.to_string().contains("maxScriptMs"));
        assert!(!data.to_string().contains("PRIVATE_"));
        let evidence = serde_json::to_string(&j.selectors()).unwrap();
        assert!(!evidence.contains("People") && !evidence.contains("Total"));
    }
}
