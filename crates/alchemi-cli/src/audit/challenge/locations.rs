//! Select operators from the original, normalized review ranges only.
use super::{Files, Mutation, Runtime, eligible};
use crate::analyzers::Reviews;
use alchemi_adapters::{WebSyntax, python::PythonSyntax, reports::Reports};
use alchemi_core::{
    audit::ReviewInputs,
    challenge::{Review, ReviewTarget},
};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn load(
    sources: &Reviews,
    root: &Path,
) -> Result<(Option<ReviewInputs>, Option<Review>)> {
    let mut reports = Reports::default();
    let Some(inputs) = sources.load(root, &mut reports)? else {
        return Ok((None, None));
    };
    ensure!(
        inputs.comments + inputs.sarif_findings <= 200,
        "review challenges support at most 200 locations"
    );
    let paths: Vec<_> = reports
        .imported_targets()
        .map(|(f, _, _)| f.to_owned())
        .collect();
    let targets = paths
        .into_iter()
        .flat_map(|file| reports.take(&file))
        .map(|row| {
            let end_line = row.location.end_line;
            let row = super::super::diagnostic(row);
            ReviewTarget {
                priority: row.priority,
                file: row.file,
                line: row.line,
                end_line,
                rule: row.rule,
                evidence: row.evidence,
                available: None,
                trials: vec![],
            }
        })
        .collect();
    let review = Review {
        sarif_integrity: inputs.sarif_integrity,
        id: inputs.id.clone(),
        targets,
    };
    Ok((Some(inputs), Some(review)))
}

#[derive(Default)]
struct Segment {
    count: usize,
    sites: Vec<Mutation>,
}

// Partition each file at review boundaries. All sites in a segment match
// exactly the same targets, so only its first limit candidates are needed.
pub(super) fn sample(
    files: &Files,
    runtime: Runtime,
    review: &mut Review,
    limit: usize,
) -> Result<(usize, Vec<(String, Mutation)>)> {
    let mut syntax = WebSyntax::default();
    let mut py = PythonSyntax::default();
    let mut by_file = BTreeMap::new();
    for target in &mut review.targets {
        target.available = Some(0);
        by_file
            .entry(target.file.clone())
            .or_insert_with(Vec::new)
            .push(target);
    }
    let mut available = 0;
    let mut pool = vec![];
    let mut groups = vec![];
    let mut intervals = vec![];
    for (name, targets) in by_file {
        let Some(source) = files
            .get(&name)
            .filter(|_| eligible(&name, runtime, &syntax))
        else {
            continue;
        };
        let mut segments = BTreeMap::<usize, Segment>::new();
        for t in &targets {
            segments.entry(t.line).or_default();
            segments.entry(t.end_line + 1).or_default();
        }
        let mut visit = |site: Mutation| {
            if let Some((_, segment)) = segments.range_mut(..=site.line).next_back() {
                segment.count += 1;
                if segment.sites.len() < limit {
                    segment.sites.push(site);
                }
            }
        };
        match runtime {
            Runtime::Node => syntax.visit_mutations(&name, source, &mut visit)?,
            Runtime::Python => py.visit_mutations(source, &mut visit)?,
        }
        let mut candidates = BTreeMap::new();
        for (start, segment) in segments {
            if !targets
                .iter()
                .any(|t| (t.line..=t.end_line).contains(&start))
            {
                continue;
            }
            available += segment.count;
            let first = pool.len();
            pool.extend(segment.sites.into_iter().map(|site| (name.clone(), site)));
            candidates.insert(start, (segment.count, first..pool.len()));
        }
        for t in targets {
            let matching = || {
                candidates
                    .range(t.line..=t.end_line)
                    .map(|(_, entry)| entry)
            };
            t.available = Some(matching().map(|(count, _)| count).sum());
            let mut first_sites = matching()
                .filter(|(_, r)| !r.is_empty())
                .map(|(_, r)| r.start);
            if let Some(first) = first_sites.next() {
                intervals.push((first_sites.next_back().unwrap_or(first), first));
            }
            groups.push(
                matching()
                    .flat_map(|(_, range)| range.clone())
                    .take(limit)
                    .collect::<Vec<_>>(),
            );
        }
    }
    // Each nonempty segment has identical range membership. Cover the
    // earliest ending interval at its last segment to share as many trials
    // as possible. This spends the minimum slots needed to touch every range.
    intervals.sort_unstable();
    let mut order = vec![];
    for (end, start) in intervals {
        if order.len() == limit {
            break;
        }
        if order.last().is_none_or(|&last| last < start) {
            order.push(end);
        }
    }
    // Distribute remaining slots across ranges in stable source order.
    let mut picked: BTreeSet<_> = order.iter().copied().collect();
    while order.len() < limit.min(available) {
        let before = order.len();
        for group in &groups {
            if order.len() == limit {
                break;
            }
            if let Some(&next) = group.iter().find(|i| !picked.contains(*i)) {
                picked.insert(next);
                order.push(next);
            }
        }
        ensure!(
            order.len() > before,
            "review sampling lost an eligible site"
        );
    }
    let mut pool: Vec<_> = pool.into_iter().map(Some).collect();
    let sites = order.into_iter().map(|i| pool[i].take().unwrap()).collect();
    Ok((available, sites))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alchemi_core::audit::Priority;
    fn target(line: usize, end_line: usize) -> ReviewTarget {
        ReviewTarget {
            file: "price.mjs".into(),
            line,
            end_line,
            priority: Priority::Review,
            rule: "sarif.demo.boundary".into(),
            evidence: String::new(),
            available: None,
            trials: vec![],
        }
    }

    #[test]
    fn overlapping_ranges_share_a_site_even_after_many_earlier_operators() {
        let files = Files::from([(
            "price.mjs".into(),
            "const a=1+2+3+4+5;\nconst b=a*2;\nconst c=b>4;\nconst d=a/5;".into(),
        )]);
        let mut review = Review {
            sarif_integrity: None,
            id: "test".into(),
            targets: vec![target(1, 3), target(3, 3), target(3, 4), target(4, 4)],
        };
        let (count, sites) = sample(&files, Runtime::Node, &mut review, 2).unwrap();
        assert_eq!(count, 7);
        assert_eq!(
            sites.iter().map(|(_, m)| m.line).collect::<Vec<_>>(),
            [3, 4]
        );
        assert_eq!(
            review
                .targets
                .iter()
                .map(|t| t.available.unwrap())
                .collect::<Vec<_>>(),
            [6, 1, 2, 1]
        );
        let (_, all) = sample(&files, Runtime::Node, &mut review, 16).unwrap();
        let unique: BTreeSet<_> = all.iter().map(|(_, m)| m.span.start).collect();
        assert_eq!(unique.len(), 7);
    }

    #[test]
    fn never_falls_back_to_unreviewed_code_or_test_files() {
        let files = Files::from([
            ("price.mjs".into(), "// no change\nconst b=2+2;".into()),
            ("a.test.mjs".into(), "const c=2+2;".into()),
        ]);
        let mut test = target(1, 1);
        test.file = "a.test.mjs".into();
        let mut review = Review {
            sarif_integrity: None,
            id: "test".into(),
            targets: vec![test, target(1, 1), target(1, 1)],
        };
        assert_eq!(sample(&files, Runtime::Node, &mut review, 2).unwrap().0, 0);
        assert!(review.targets.iter().all(|t| t.available == Some(0)));
        review.targets.clear();
        assert_eq!(sample(&files, Runtime::Node, &mut review, 2).unwrap().0, 0);
    }
}
