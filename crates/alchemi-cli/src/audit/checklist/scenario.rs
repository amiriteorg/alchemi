//! A literal, line-oriented checklist dialect. Parse strings as data only.
use alchemi_core::{
    audit::{ChecklistAssertion, ChecklistScenario, ChecklistStep},
    journey::{ExpectedText, Journey, Step, Viewport},
};
use anyhow::{Context, Result, bail, ensure};

pub(super) struct Parsed {
    pub trace: ChecklistScenario,
    pub journey: Journey,
}

// Never include serde's diagnostics or the original line in errors.
fn quoted(text: &str) -> Option<(String, &str)> {
    if !text.starts_with('"') {
        return None;
    }
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<String>();
    let value = stream.next()?.ok()?;
    Some((value, &text[stream.byte_offset()..]))
}

fn literal(text: &str) -> Option<String> {
    let (value, rest) = quoted(text)?;
    rest.is_empty().then_some(value)
}

fn step(text: &str) -> Option<Step> {
    if let Some(s) = text.strip_prefix("fill ") {
        let (id, rest) = quoted(s)?;
        Some(Step::Fill {
            id,
            value: literal(rest.strip_prefix(" with ")?)?,
        })
    } else if let Some(s) = text.strip_prefix("click ") {
        Some(Step::Click { id: literal(s)? })
    } else if let Some(s) = text.strip_prefix("wait for ") {
        Some(Step::WaitFor { id: literal(s)? })
    } else {
        let key = literal(text.strip_prefix("press ")?)?;
        Some(Step::Press {
            key: serde_json::from_value(key.into()).ok()?,
        })
    }
}

fn assertion(text: &str) -> Option<ExpectedText> {
    let (id, rest) = quoted(text)?;
    Some(ExpectedText {
        id,
        text: literal(rest.strip_prefix(" shows ")?)?,
    })
}

pub(super) fn parse<'a>(
    lines: &mut impl Iterator<Item = (usize, &'a str)>,
    fence: usize,
) -> Result<Parsed> {
    let (line, start) = lines
        .next()
        .with_context(|| format!("empty journey at line {fence}"))?;
    let (page, screens) = start
        .strip_prefix("Given I open ")
        .and_then(quoted)
        .with_context(|| format!("expected Given I open at line {line}"))?;
    let viewports = match screens {
        " on desktop" => vec![Viewport::Desktop],
        " on mobile" => vec![Viewport::Mobile],
        " on desktop and mobile" => vec![Viewport::Desktop, Viewport::Mobile],
        _ => bail!("expected desktop, mobile or desktop and mobile at line {line}"),
    };
    let mut journey = Journey {
        page,
        viewport: viewports[0],
        steps: vec![],
        expect: vec![],
        max_load_ms: None,
        max_lcp_ms: None,
        max_layout_shift: None,
    };
    let mut trace = ChecklistScenario {
        line,
        first_journey: 0,
        viewports,
        steps: vec![],
        assertions: vec![],
    };
    for (n, text) in lines {
        if text == "```" {
            ensure!(
                !journey.expect.is_empty(),
                "missing Then assertion after line {line}"
            );
            return Ok(Parsed { trace, journey });
        }
        ensure!(text.len() <= 16384, "journey line {n} too long");
        if journey.expect.is_empty() && !text.starts_with("Then ") {
            let prefix = if journey.steps.is_empty() {
                "When I "
            } else {
                "And I "
            };
            let action = text
                .strip_prefix(prefix)
                .and_then(step)
                .with_context(|| format!("invalid browser action at line {n}"))?;
            ensure!(journey.steps.len() < 16, "too many actions at line {n}");
            trace.steps.push(ChecklistStep {
                line: n,
                action: match action {
                    Step::Fill { .. } => "fill",
                    Step::Click { .. } => "click",
                    Step::Press { .. } => "press",
                    Step::WaitFor { .. } => "waitFor",
                },
            });
            journey.steps.push(action);
        } else {
            let prefix = if journey.expect.is_empty() {
                "Then "
            } else {
                "And "
            };
            let expected = text
                .strip_prefix(prefix)
                .and_then(assertion)
                .with_context(|| format!("invalid visible text assertion at line {n}"))?;
            ensure!(journey.expect.len() < 8, "too many assertions at line {n}");
            trace.assertions.push(ChecklistAssertion {
                line: n,
                id: expected.id.clone(),
            });
            journey.expect.push(expected);
        }
    }
    bail!("unclosed journey at line {fence}")
}
