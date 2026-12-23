//! Match the lines two versions of a file share. Deterministic and in memory.
use std::{collections::HashMap, ops::Range};

// Beyond this many comparisons a rewritten range is treated as replaced.
const LIMIT: usize = 250_000;

struct Sides<'a> {
    old: Vec<&'a str>,
    new: Vec<&'a str>,
    kept: Vec<Option<usize>>,
}

/// For each zero-based line of `new`, the line of `old` it was kept from.
/// Indentation is ignored, so wrapping a block does not lose its lines.
pub(super) fn kept(old: &str, new: &str) -> Vec<Option<usize>> {
    let new: Vec<_> = new.lines().map(str::trim).collect();
    let mut sides = Sides {
        old: old.lines().map(str::trim).collect(),
        kept: vec![None; new.len()],
        new,
    };
    let mut work = vec![(0..sides.old.len(), 0..sides.new.len())];
    while let Some((mut a, mut b)) = work.pop() {
        sides.trim(&mut a, &mut b);
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let anchors = sides.anchors(a.clone(), b.clone());
        if anchors.is_empty() {
            sides.common(a, b);
            continue;
        }
        for (x, y) in anchors {
            sides.kept[y] = Some(x);
            work.push((a.start..x, b.start..y));
            (a.start, b.start) = (x + 1, y + 1);
        }
        work.push((a, b));
    }
    sides.kept
}

impl Sides<'_> {
    fn trim(&mut self, a: &mut Range<usize>, b: &mut Range<usize>) {
        while a.start < a.end && b.start < b.end && self.old[a.start] == self.new[b.start] {
            self.kept[b.start] = Some(a.start);
            a.start += 1;
            b.start += 1;
        }
        while a.start < a.end && b.start < b.end && self.old[a.end - 1] == self.new[b.end - 1] {
            a.end -= 1;
            b.end -= 1;
            self.kept[b.end] = Some(a.end);
        }
    }

    // Lines that occur once on each side cannot be confused with another. Keep
    // the longest run of them whose order did not change.
    fn anchors(&self, a: Range<usize>, b: Range<usize>) -> Vec<(usize, usize)> {
        let mut unique = HashMap::<&str, (usize, usize, usize, usize)>::new();
        for i in a {
            let entry = unique.entry(self.old[i]).or_default();
            (entry.0, entry.1) = (entry.0 + 1, i);
        }
        for j in b {
            if let Some(entry) = unique.get_mut(self.new[j]) {
                (entry.2, entry.3) = (entry.2 + 1, j);
            }
        }
        let mut pairs: Vec<_> = unique
            .into_values()
            .filter(|&(x, _, y, _)| x == 1 && y == 1)
            .map(|(_, i, _, j)| (i, j))
            .collect();
        pairs.sort_unstable_by_key(|&(_, j)| j);
        let mut previous = vec![None; pairs.len()];
        let mut tails = Vec::<usize>::new();
        for k in 0..pairs.len() {
            let at = tails.partition_point(|&t| pairs[t].0 < pairs[k].0);
            previous[k] = at.checked_sub(1).map(|p| tails[p]);
            if at == tails.len() {
                tails.push(k);
            } else {
                tails[at] = k;
            }
        }
        let mut run = Vec::new();
        let mut next = tails.last().copied();
        while let Some(k) = next {
            run.push(pairs[k]);
            next = previous[k];
        }
        run.reverse();
        run
    }

    fn common(&mut self, a: Range<usize>, b: Range<usize>) {
        let (rows, columns) = (a.len(), b.len());
        if rows.saturating_mul(columns) > LIMIT {
            return;
        }
        let width = columns + 1;
        let mut lengths = vec![0u32; (rows + 1) * width];
        for i in (0..rows).rev() {
            for j in (0..columns).rev() {
                lengths[i * width + j] = if self.old[a.start + i] == self.new[b.start + j] {
                    lengths[(i + 1) * width + j + 1] + 1
                } else {
                    lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows && j < columns {
            if self.old[a.start + i] == self.new[b.start + j] {
                self.kept[b.start + j] = Some(a.start + i);
                (i, j) = (i + 1, j + 1);
            } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_insertions_deletions_and_indentation() {
        assert_eq!(
            kept("a\nb\nc\n", "x\na\nb\nc\n"),
            [None, Some(0), Some(1), Some(2)]
        );
        assert_eq!(kept("a\nb\nc\n", "a\nc\n"), [Some(0), Some(2)]);
        assert_eq!(
            kept("a\nb\n", "if x\n  a\n  b\nend\n"),
            [None, Some(0), Some(1), None]
        );
        assert_eq!(kept("", "a\n"), [None]);
        assert_eq!(kept("a\n", ""), []);
        assert_eq!(kept("a\nb\n", "b\na\n").iter().flatten().count(), 1);
    }

    #[test]
    fn repeated_lines_use_their_surroundings() {
        let old = "f\n{\none\n}\ng\n{\ntwo\n}\n";
        let new = "g\n{\ntwo\n}\n";
        assert_eq!(kept(old, new), [Some(4), Some(5), Some(6), Some(7)]);
        // No line is unique, so the common subsequence decides.
        assert_eq!(
            kept("}\n}\n}\nx\nx\n", "}\n}\nx\nx\n"),
            [Some(0), Some(1), Some(3), Some(4)]
        );
    }

    #[test]
    fn every_match_is_equal_ordered_and_used_once() {
        // A small deterministic generator. No test dependency needed.
        let mut state = 7u32;
        let mut next = |n: u32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) % n
        };
        for _ in 0..300 {
            let mut text = |n| {
                (0..next(n))
                    .map(|_| format!("{}\n", next(6)))
                    .collect::<String>()
            };
            let (old, new) = (text(24), text(24));
            let (a, b): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
            let map = kept(&old, &new);
            let used: Vec<_> = map.iter().flatten().collect();
            assert!(used.windows(2).all(|w| w[0] < w[1]), "{old:?} {new:?}");
            for (j, i) in map.iter().enumerate() {
                assert!(i.is_none_or(|i| a[i] == b[j]));
            }
        }
    }

    #[test]
    fn an_oversized_rewrite_is_replaced_not_searched() {
        let old = "a\na\n".repeat(400);
        let new = "b\na\nb\n".repeat(400);
        assert!(kept(&old, &new).len() == 1200);
    }
}
