//! Code that is a problem unless it only tests something.
use super::{
    Crates,
    targets::{TESTS, said},
};
use alchemi_core::{
    audit::{Issue, Priority},
    heap::Heap,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Panic,
    Dropped,
    Unsafe,
    Contract,
}

pub struct Doubt {
    pub rule: Rule,
    pub line: usize,
    pub scope: usize,
    /// It is fine in a program and in a build script.
    pub library: bool,
    pub evidence: String,
}

impl Heap for Doubt {
    fn heap(&self) -> usize {
        self.evidence.heap()
    }
}

impl Rule {
    /// Its name, a title and what to do.
    fn texts(self) -> [&'static str; 3] {
        match self {
            Self::Panic => [
                "quality.panic-on-error",
                "A failure from outside of the program panics",
                "Return the error to the caller. Test it with a file, program or text that fails.",
            ],
            Self::Dropped => [
                "quality.dropped-error",
                "Nobody learns of a failed write",
                "Return or report the error, or write down why it does not matter.",
            ],
            Self::Unsafe => [
                "quality.unexplained-unsafe",
                "Unsafe code comes without a reason",
                "Check what the unsafe operation requires and say in a SAFETY comment why that holds.",
            ],
            Self::Contract => [
                "quality.unsafe-contract",
                "An unsafe function does not say what callers have to do",
                "Add a Safety section with everything that a caller has to make sure of.",
            ],
        }
    }
}

impl Doubt {
    fn issue(&self, file: &str) -> Issue {
        let [rule, title, action] = self.rule.texts();
        Issue {
            dependency: None,
            end_line: None,
            priority: Priority::Review,
            rule: rule.into(),
            file: file.into(),
            line: self.line,
            title: title.into(),
            evidence: self.evidence.clone(),
            action: action.into(),
        }
    }
}

impl Crates<'_> {
    /// Report the doubts that matter where builds use their code.
    pub(super) fn doubts(&self, issues: &mut Vec<Issue>) {
        for (file, source) in self.sources {
            if source.doubts.is_empty() || said(file, TESTS) {
                continue;
            }
            let mut known = BTreeMap::new();
            for doubt in &source.doubts {
                let Doubt { scope, library, .. } = *doubt;
                let matters =
                    || (!library || self.library(file, scope)) && !self.tests(file, scope);
                if *known.entry((scope, library)).or_insert_with(matters) {
                    issues.push(doubt.issue(file));
                }
            }
        }
    }
}
