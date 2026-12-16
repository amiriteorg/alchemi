//! Guest timings are diagnostic only. A missing observation never proves a timeout.
use super::{Status, probe::Evaluation};
use alchemi_core::review::SelectedRuns;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

// One entry per private sorted test ID. Keep positions out of the report.
pub(super) type Sample = Vec<(u32, u32)>;

pub(super) fn decode(bytes: &[u8], lines: usize, elapsed: Duration) -> Option<(Vec<u8>, Sample)> {
    let mut reply =
        alchemi_adapters::openapi::unique_json(std::str::from_utf8(bytes).ok()?).ok()?;
    let sample: Sample =
        serde_json::from_value(reply.as_object_mut()?.remove("durations")?).ok()?;
    if !(1..=1024).contains(&sample.len())
        || sample
            .iter()
            .any(|&(line, _)| line == 0 || line as usize > lines)
    {
        return None;
    }
    let total: u128 = sample.iter().map(|&(_, ms)| u128::from(ms)).sum();
    if total > 120_000 || total > elapsed.as_millis() {
        return None;
    }
    Some((serde_json::to_vec(&reply).ok()?, sample))
}

fn baseline(r: &SelectedRuns) -> u32 {
    if r.generated_helpers {
        60
    } else if !r.image_tools.is_empty() {
        30
    } else {
        6
    }
}

pub(super) fn binding(r: &SelectedRuns) -> String {
    format!("unittest-timing/v1/{}/120", baseline(r))
}

fn grouped(first: &Sample, second: &Sample) -> Option<Vec<Value>> {
    if first.len() != second.len() {
        return None;
    }
    let mut totals = BTreeMap::<u32, (u32, u32, u32)>::new();
    for (&(line, a), &(other, b)) in first.iter().zip(second) {
        if line != other {
            return None;
        }
        let entry = totals.entry(line).or_default();
        entry.0 += 1;
        entry.1 += a;
        entry.2 += b;
    }
    Some(
        totals
            .into_iter()
            .map(|(line, (cases, a, b))| json!({"line":line,"cases":cases,"ms":[a,b]}))
            .collect(),
    )
}

pub(super) fn lines(before: &SelectedRuns, after: &Evaluation) -> Option<Vec<Value>> {
    if after.report.status != Status::Passed {
        return None;
    }
    let trial = after.report.tests.first()?.first.as_ref()?;
    let control = before.tests.first()?;
    if [&control.first, &control.second]
        .into_iter()
        .flatten()
        .any(|t| t.suite_id != trial.suite_id || t.collected != trial.collected)
    {
        return None;
    }
    grouped(after.samples[0].as_ref()?, after.samples[1].as_ref()?)
}

pub(super) fn report(before: &SelectedRuns, rows: Option<Vec<Value>>) -> Value {
    json!({"baselineSeconds":baseline(before),"profileSeconds":120,
        "generatedHelpers":before.generated_helpers,"lines":rows})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_clocks_lines_and_ambiguous_frames() {
        let sample = |s: &str| decode(s.as_bytes(), 5, Duration::from_millis(100));
        for raw in [
            r#"{"durations":[]}"#,
            r#"{"durations":[[0,1]]}"#,
            r#"{"durations":[[6,1]]}"#,
            r#"{"durations":[[1,51],[4,50]]}"#,
            r#"{"durations":[[1,-1]]}"#,
            r#"{"durations":[[1,1]],"durations":[[1,2]]}"#,
        ] {
            assert!(sample(raw).is_none());
        }
        let (payload, first) = sample(r#"{"durations":[[1,40],[1,60]],"id":1}"#).unwrap();
        assert_eq!(payload, br#"{"id":1}"#);
        assert!(grouped(&first, &vec![(1, 39), (2, 61)]).is_none());
        assert_eq!(
            grouped(&first, &vec![(1, 20), (1, 30)]).unwrap(),
            vec![json!({"line":1,"cases":2,"ms":[100,50]})]
        );
    }
}
