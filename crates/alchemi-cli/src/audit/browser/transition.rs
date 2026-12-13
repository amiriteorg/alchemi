//! A final value alone does not establish a transition. Never send either answer to Chromium.
use super::{Assets, Control, Reply, collect, normalized};
use crate::sandbox::Runner;
use alchemi_core::{
    audit::Status,
    journey::{Journey, Transition},
};

fn compare(text: &Option<String>, expected: &str) -> Status {
    if text.as_deref().map(normalized) == Some(normalized(expected)) {
        Status::Passed
    } else {
        Status::Failed
    }
}

// Replay just the setup. The control request cannot perform the trigger or
// continue through waits that depend on the trigger.
fn replay(j: &Journey, proof: &Transition) -> Journey {
    let mut setup = j.clone();
    setup.performance = None;
    setup.steps.truncate(proof.step - 1);
    for step in &mut setup.steps {
        if let alchemi_core::journey::Step::Fill(fill) = step {
            fill.verify_on_reload = false;
            fill.verify_on_restart = false;
        }
    }
    setup.expect.retain(|e| e.from.is_some());
    for e in &mut setup.expect {
        e.from = None;
    }
    setup
}

pub(super) fn observe(
    proof: &mut Transition,
    j: &Journey,
    primary: &Reply,
    assets: &Assets,
    runner: &Runner,
) {
    let Some(before) = &primary.before else {
        return;
    };
    for (check, initial) in proof.checks.iter_mut().zip(before) {
        let index = check.assertion - 1;
        let expected = &j.expect[index];
        check.before = compare(
            initial,
            expected.from.as_deref().expect("transition requires from"),
        );
        if primary.step_problem.is_none() {
            check.after = compare(&primary.texts[index], &expected.text);
        }
    }
    // A stopped journey already failed. Do not assign a result to an unrun control.
    let Some(elapsed) = primary.elapsed_ms.filter(|ms| *ms <= 2500) else {
        return;
    };
    let hold = elapsed.max(100);
    proof.control_ms = Some(hold);
    let Some(control) = collect(
        &replay(j, proof),
        assets,
        runner,
        Some(Control {
            primary: j,
            hold_ms: hold,
        }),
    ) else {
        return;
    };
    if control.step_problem.is_some() || control.page_errors > 0 || control.blocked_requests > 0 {
        return;
    }
    for (check, text) in proof.checks.iter_mut().zip(&control.texts) {
        let from = j.expect[check.assertion - 1]
            .from
            .as_deref()
            .expect("transition requires from");
        check.without_action = compare(text, from);
    }
}

#[cfg(test)]
mod tests {
    use super::super::request;
    use super::*;
    use serde_json::json;

    #[test]
    fn both_requests_hide_the_answers_and_only_the_main_run_gets_the_trigger() {
        let mut j: Journey = serde_json::from_value(json!({
            "page":"index.html","viewport":"mobile",
            "steps":[
                {"action":"fill","id":"title","value":"demo","verifyOnReload":true},
                {"action":"press","key":"Enter"},
                {"action":"waitFor","id":"ready"}
            ],
            "expect":[
                {"id":"summary","text":"PRIVATE_static"},
                {"id":"result","from":"PRIVATE_start","text":"PRIVATE_end"}
            ]
        }))
        .unwrap();
        let data = request(&j, &Assets::new(), None);
        assert_eq!(data["steps"][0]["verifyOnReload"], true);
        assert_eq!(data["probe"], json!({"index":1,"targets":[1]}));
        assert_eq!(data["steps"][1]["key"], "Enter");
        let setup = replay(&j, &j.transition().unwrap());
        let control = request(
            &setup,
            &Assets::new(),
            Some(Control {
                primary: &j,
                hold_ms: 100,
            }),
        );
        assert!(control.get("persistentProfile").is_none());
        assert!(control.get("probe").is_none());
        assert_eq!(control["targets"], json!([{"id":"result"}]));
        assert_eq!(
            control["steps"],
            json!([{"action":"fill","id":"title","value":"demo"}])
        );
        if let alchemi_core::journey::Step::Fill(fill) = &mut j.steps[0] {
            fill.verify_on_reload = false;
            fill.verify_on_restart = true;
        }
        let restart = request(&j, &Assets::new(), None);
        assert_eq!(restart["steps"][0]["verifyOnRestart"], true);
        assert_eq!(restart["persistentProfile"], true);
        let mut replay_data = request(
            &replay(&j, &j.transition().unwrap()),
            &Assets::new(),
            Some(Control {
                primary: &j,
                hold_ms: 100,
            }),
        );
        assert_eq!(
            replay_data
                .as_object_mut()
                .unwrap()
                .remove("persistentProfile"),
            Some(json!(true))
        );
        assert_eq!(replay_data, control);
        assert!(!data.to_string().contains("PRIVATE_"));
        assert!(!control.to_string().contains("PRIVATE_"));
    }
}
