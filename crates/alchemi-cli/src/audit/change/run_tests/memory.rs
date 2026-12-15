//! Memory evidence for one selected file. Keep the two original test verdicts.
use super::{Status, probe::Evaluation};
use serde::Serialize;
use serde_json::{Value, json};

pub(super) fn limit(value: &str) -> Result<u32, &'static str> {
    match value {
        "1024" => Ok(1024),
        "2048" => Ok(2048),
        _ => Err("choose 1024 or 2048 MiB"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Event {
    Unavailable,
    Quiet,
    Partial,
    OomKill,
}

// The supervising process emits a fixed header even if the inner suite dies.
pub(super) fn decode<'a>(bytes: &'a [u8], limit: u32, event: &mut Event) -> Option<&'a [u8]> {
    let end = bytes.iter().position(|b| *b == b'\n')?;
    let (cap, value) = std::str::from_utf8(&bytes[..end]).ok()?.split_once(' ')?;
    let payload = &bytes[end + 1..];
    if cap != limit.to_string() || payload.len() > 65536 {
        return None;
    }
    *event = match value {
        "quiet" => Event::Quiet,
        "partial" => Event::Partial,
        "oomKill" => Event::OomKill,
        _ => return None,
    };
    Some(payload)
}

pub(super) fn consistent(events: [Event; 2], status: Status) -> bool {
    events == [Event::Quiet; 2] || (events == [Event::OomKill; 2] && status == Status::Failed)
}

fn assessment(
    before: [Event; 2],
    after: [Event; 2],
    original: Status,
    candidate: Status,
    status: Status,
) -> &'static str {
    if status == Status::Failed
        && original == Status::Failed
        && candidate == Status::Passed
        && before == [Event::OomKill; 2]
        && after == [Event::Quiet; 2]
    {
        "passedWithMoreMemory"
    } else if status == Status::Passed {
        "passedAtBothLimits"
    } else {
        "inconclusive"
    }
}

pub(super) fn report(a: &Evaluation, b: &Evaluation, status: Status, limit: u32) -> Value {
    let finding = assessment(a.events, b.events, a.report.status, b.report.status, status);
    json!({
        "deadlineSeconds":120,
        "before":{"limitMiB":512,"events":a.events},
        "after":{"limitMiB":limit,"events":b.events},
        "assessment":finding,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;
    use Status::*;

    #[test]
    fn only_a_matching_supervisor_frame_can_supply_an_observation() {
        for invalid in [
            "1024 quiet\n{}",
            "512 oom\n{}",
            "512 oomKill",
            "512 quiet extra\n{}",
            "512 unavailable\n{}",
        ] {
            let mut event = Unavailable;
            assert!(decode(invalid.as_bytes(), 512, &mut event).is_none());
            assert!(event == Unavailable);
        }
        let mut event = Unavailable;
        let oversized = format!("512 quiet\n{}", " ".repeat(65537));
        assert!(decode(oversized.as_bytes(), 512, &mut event).is_none());
        assert_eq!(decode(b"512 oomKill\n", 512, &mut event), Some(&b""[..]));
        assert!(event == OomKill);
        assert_eq!(
            decode(b"1024 quiet\n{}", 1024, &mut event),
            Some(&b"{}"[..])
        );
        assert!(event == Quiet);
    }

    #[test]
    fn recovery_needs_both_local_kills_and_a_complete_passing_control() {
        let kills = [OomKill; 2];
        let quiet = [Quiet; 2];
        assert!(consistent(kills, Failed));
        assert!(!consistent(kills, Passed));
        assert_eq!(
            assessment(kills, quiet, Failed, Passed, Failed),
            "passedWithMoreMemory"
        );
        for events in [[OomKill, Quiet], [Partial; 2], [Unavailable; 2]] {
            assert!(!consistent(events, Failed));
            assert_eq!(
                assessment(events, quiet, Failed, Passed, Failed),
                "inconclusive"
            );
            assert_eq!(
                assessment(kills, events, Failed, Passed, Failed),
                "inconclusive"
            );
        }
        assert_eq!(
            assessment(kills, quiet, Failed, Passed, Unverified),
            "inconclusive"
        );
        assert_eq!(
            assessment(kills, quiet, Failed, Failed, Failed),
            "inconclusive"
        );
        assert_eq!(
            assessment(quiet, quiet, Failed, Passed, Failed),
            "inconclusive"
        );
    }
}
