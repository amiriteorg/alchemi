//! An invariant is a reviewer's assertion that a particular change preserves a seed answer.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invariant {
    /// One-based index into the explicit cases of this requirement.
    pub case: usize,
    pub rule: Rule,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    Permutations(usize),
    Reverse(usize),
    DuplicateEach(usize),
    Swap([usize; 2]),
}

impl std::fmt::Display for Rule {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Permutations(n) => write!(out, "Reorder argument {n}"),
            Self::Reverse(n) => write!(out, "Reverse argument {n}"),
            Self::DuplicateEach(n) => write!(out, "Repeat one entry in argument {n}"),
            Self::Swap([a, b]) => write!(out, "Swap arguments {a} and {b}"),
        }
    }
}

/// Only positions are reported. Equal entries share the same first occurrence.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    #[serde(flatten)]
    pub invariant: Invariant,
    pub first_case: usize,
    pub pattern: Vec<usize>,
    pub orders: Vec<Vec<usize>>,
}

impl Coverage {
    pub fn order(&self, case: usize) -> Option<&[usize]> {
        self.orders
            .get(case.checked_sub(self.first_case)?)
            .map(Vec::as_slice)
    }
}
