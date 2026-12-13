//! The guest sends only aggregate counters. Thresholds and file sizes stay on the host.
use super::{Assets, Priority, binary};
use alchemi_core::journey::{Performance, PerformanceSample};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Counters {
    script_ms: Option<u32>,
    layout_ms: Option<u32>,
    layout_count: Option<u32>,
    blocking_resources: Option<u32>,
}

impl Counters {
    pub fn valid(&self) -> bool {
        self.script_ms.is_none_or(|ms| ms <= 10000) && self.layout_ms.is_none_or(|ms| ms <= 10000)
    }

    pub fn sample(self, loaded: &BTreeSet<String>, assets: &Assets) -> PerformanceSample {
        // collect() checked membership. The transport hex-encodes binary bodies.
        let asset_bytes = loaded
            .iter()
            .map(|name| {
                let len = assets[name.as_str()].len();
                if binary(name) { len / 2 } else { len }
            })
            .sum::<usize>();
        PerformanceSample {
            script_ms: self.script_ms,
            layout_ms: self.layout_ms,
            layout_count: self.layout_count,
            blocking_resources: self.blocking_resources,
            asset_bytes: u32::try_from(asset_bytes).expect("bounded snapshot"),
        }
    }
}

/// Report observed violations independently. A missing required sample prevents a pass.
pub(super) fn check(
    performance: &Performance,
    interaction: Option<u32>,
    add: &mut impl FnMut(Priority, &str, &str, String, &str),
) -> bool {
    let Some(s) = &performance.sample else {
        return true;
    };
    let l = performance.limits;
    let mut missing = false;
    for (sample, limit, rule, title, unit, action) in [
        (
            s.script_ms,
            l.max_script_ms,
            "budget.script-ms",
            "Script work exceeded its budget",
            "ms",
            "Profile startup and event handlers. Defer nonessential work and split long tasks.",
        ),
        (
            s.layout_ms,
            l.max_layout_ms,
            "budget.layout-ms",
            "Layout time exceeded its budget",
            "ms",
            "Reduce the amount of content recalculated on each layout.",
        ),
        (
            s.layout_count,
            l.max_layout_count,
            "budget.layout-count",
            "Too many layout passes",
            "layouts",
            "Batch geometry reads before DOM writes to avoid forced layout.",
        ),
        (
            s.blocking_resources,
            l.max_blocking_resources,
            "budget.blocking-resources",
            "Too many render-blocking resources",
            "resources",
            "Defer noncritical scripts and separate critical styles from later styles.",
        ),
        (
            Some(s.asset_bytes),
            l.max_asset_bytes,
            "budget.asset-bytes",
            "Loaded asset size exceeded its budget",
            "bytes",
            "Inspect loaded assets. Resize images and split JavaScript that is not needed here.",
        ),
        (
            interaction,
            l.max_interaction_ms,
            "budget.interaction-ms",
            "Recorded interaction exceeded its budget",
            "ms",
            "Profile input handlers and move expensive work after the next paint.",
        ),
    ] {
        let Some(limit) = limit else { continue };
        let Some(value) = sample else {
            missing = true;
            continue;
        };
        if value > limit {
            add(
                Priority::Blocker,
                rule,
                title,
                format!("Observed {value} {unit} against a limit of {limit}."),
                action,
            );
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::journey::PerformanceLimits;

    #[test]
    fn exact_boundary_passes_missing_is_incomplete_and_binary_bytes_are_decoded() {
        let counters = Counters {
            script_ms: Some(9),
            layout_ms: Some(2),
            layout_count: Some(4),
            blocking_resources: Some(0),
        };
        let assets = Assets::from([("a.png", "00ff"), ("b.html", "é"), ("unused.js", "unused")]);
        let loaded = BTreeSet::from(["a.png".into(), "b.html".into()]);
        let sample = counters.sample(&loaded, &assets);
        assert_eq!(sample.asset_bytes, 4);
        let mut performance = Performance {
            sample: Some(sample),
            limits: PerformanceLimits {
                max_script_ms: Some(9),
                max_layout_ms: Some(2),
                max_layout_count: Some(4),
                max_asset_bytes: Some(4),
                max_blocking_resources: Some(0),
                max_interaction_ms: Some(16),
            },
        };
        assert!(!check(
            &performance,
            Some(16),
            &mut |_, _, _, _, _| panic!()
        ));
        assert!(check(&performance, None, &mut |_, _, _, _, _| panic!()));
        let sample = performance.sample.as_mut().unwrap();
        sample.blocking_resources = None;
        sample.layout_ms = Some(3);
        let mut rules = vec![];
        assert!(check(&performance, Some(16), &mut |_, rule, _, _, _| rules
            .push(rule.to_owned())));
        assert_eq!(rules, ["budget.layout-ms"]);
    }
}
