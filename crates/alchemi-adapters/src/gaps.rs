//! Valid code that the pinned script grammars reject or misread. They take
//! `load<import("./a").Row>(x)` for two comparisons, for example.
//!
//! Each gap is closed in a private copy of the same length, so every position
//! still fits the source. A change counts only if the new tree shows that the
//! changed text was what it was taken for.
mod find;
mod proof;

use super::{INVALID, TIME, parse, visit};
use anyhow::{Context, Result};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::Instant,
};
use tree_sitter::{Parser, Tree};

#[derive(Clone, Copy)]
enum Kind {
    /// `import("./a")` in a type.
    Import,
    /// A word such as `abstract`, which can be the name of anything.
    Name,
    /// Any word where it can only be a name, such as `in: string`.
    Label,
    /// A word that begins a type, as the name of an element in a tuple.
    Element,
    /// A parameter in braces in the type of a function.
    Pattern,
    /// An ampersand in the text or in a quoted attribute of an element.
    Ampersand,
    /// A backslash in the raw text of a tagged template or in a comment.
    Escape,
    /// A backslash and what it escapes in a template that is a type.
    TypeEscape,
    /// A NUL in a text.
    Nul,
    /// The types of a tagged template, such as sql<Row>`...`.
    TagTypes,
    /// `type` in `export type * from "./a"`.
    TypeExport,
    /// `in`, `out` or both before a type parameter.
    Variance,
    /// `readonly` in `keyof readonly string[]`.
    KeyOf,
    /// `global` before a block in the declaration of a module.
    Global,
    /// `accessor` before a field.
    Accessor,
    /// `assert` before the attributes of an import.
    Attributes,
    /// A blank between two members that only a line break separates.
    Separator,
}

impl Kind {
    /// Whatever this was, the code around it reads the same without it.
    fn harmless(self) -> bool {
        matches!(
            self,
            Kind::Import | Kind::Escape | Kind::TypeEscape | Kind::Nul | Kind::TagTypes
        )
    }

    /// Keep line breaks, so that every line has the number that it had.
    fn close(self, text: &mut [u8]) {
        let (first, rest): (&[u8], u8) = match self {
            Kind::Import | Kind::Name | Kind::Label | Kind::Element => (b"", b'_'),
            Kind::Ampersand | Kind::Escape | Kind::TypeEscape | Kind::Nul => (b"", b'_'),
            Kind::TagTypes | Kind::TypeExport | Kind::Variance => (b"", b' '),
            Kind::KeyOf | Kind::Global | Kind::Accessor => (b"", b' '),
            // It can have several lines, and a name has one.
            Kind::Pattern => (b"_", b' '),
            Kind::Attributes => (b"with", b' '),
            Kind::Separator => (b";", b' '),
        };
        for (n, byte) in text.iter_mut().enumerate() {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = first.get(n).copied().unwrap_or(rest);
            }
        }
    }
}

/// What stands from one position up to `end`. The key of a map has the start.
#[derive(Clone, Copy)]
struct Gap {
    end: usize,
    kind: Kind,
}

type Gaps = BTreeMap<usize, Gap>;

/// Leave out a gap inside another one, which takes its text away.
fn outer(gaps: &Gaps) -> impl Iterator<Item = (Range<usize>, Kind)> {
    let mut seen = 0;
    gaps.iter().filter_map(move |(at, gap)| {
        let inside = *at < seen;
        seen = seen.max(gap.end);
        (!inside).then_some((*at..gap.end, gap.kind))
    })
}

/// How much text one file may put through the parser again.
const BUDGET: usize = 16 * 1024 * 1024;

/// How many nodes the proof may pass, as it goes down from the root to each
/// gap.
const STEPS: usize = 1 << 27;

pub(super) struct Script {
    types: bool,
}

impl Script {
    pub fn of(file: &str) -> Option<Self> {
        let types = match file.rsplit_once('.')?.1 {
            "ts" | "tsx" | "mts" | "cts" => true,
            "js" | "jsx" | "mjs" | "cjs" => false,
            _ => return None,
        };
        Some(Self { types })
    }

    /// Return the tree of a source that has no other error.
    pub fn close(&self, parser: &mut Parser, tree: Tree, source: &str) -> Result<Tree> {
        // Whatever the grammar reads alone stays readable.
        let alone = (!tree.root_node().has_error()).then(|| tree.clone());
        let closed = self.closed(parser, tree, source);
        closed.or(alone).context(INVALID)
    }

    fn closed(&self, parser: &mut Parser, mut tree: Tree, source: &str) -> Option<Tree> {
        let start = Instant::now();
        let mut gaps = Gaps::new();
        // Where a change turned out to be wrong.
        let mut refused = BTreeSet::new();
        let (mut scanned, mut searched) = (false, !self.types);
        let mut copy = Cow::Borrowed(source.as_bytes());
        for _ in 0..(BUDGET / source.len().max(1)).clamp(1, 32) {
            let root = tree.root_node();
            let broken = root.has_error();
            let mut found = Gaps::new();
            if broken {
                if !scanned {
                    self.scan(source, &mut found);
                    scanned = true;
                }
                self.errors(root, source, &mut found);
            } else if self.types {
                find::compared(root, source, &mut found);
            }
            if self.types {
                find::tag_types(root, &copy, parser, &mut found);
            }
            found.retain(|at, _| !refused.contains(at) && !gaps.contains_key(at));
            if broken && found.is_empty() && !searched {
                find::patterns(source, parser, &mut found);
                find::type_escapes(source, &mut found);
                found.retain(|at, _| !gaps.contains_key(at));
                searched = true;
            }
            if found.is_empty() {
                let passes = |nodes| gaps.len() * nodes > STEPS;
                // A broken tree can have all of its nodes side by side.
                if passes(root.descendant_count()) && (broken || passes(find::depth(root))) {
                    return None;
                }
                let wrong: Vec<_> = outer(&gaps)
                    // A broken tree can be mistaken about a place, and these
                    // did not break it.
                    .filter(|(_, kind)| !broken || !kind.harmless())
                    .filter(|(at, kind)| !kind.fits(at.clone(), root))
                    .map(|(at, _)| at.start)
                    .collect();
                if wrong.is_empty() {
                    return (!broken).then_some(tree);
                }
                for at in &wrong {
                    gaps.remove(at);
                }
                refused.extend(wrong);
            }
            gaps.append(&mut found);
            let text = copy.to_mut();
            text.copy_from_slice(source.as_bytes());
            for (at, kind) in outer(&gaps) {
                kind.close(&mut text[at]);
            }
            tree = parse(parser, &copy, TIME.saturating_sub(start.elapsed()))?;
        }
        None
    }
}

#[cfg(test)]
mod tests;
