//! A finite decision table and the value-free mapping returned with each claim.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table<T> {
    pub module: String,
    pub export: String,
    pub inputs: Vec<Domain<T>>,
    pub rows: Vec<Row<T>>,
    #[serde(skip)]
    pub coverage: Coverage,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Domain<T> {
    Range([i64; 2]),
    Values(Vec<T>),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row<T> {
    pub when: Vec<Condition<T>>,
    pub then: Answer<T>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Condition<T> {
    Any,
    Eq(T),
    Lt(i64),
    Lte(i64),
    Gt(i64),
    Gte(i64),
    Between([i64; 2]),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Answer<T> {
    Value(T),
    Linear {
        /// One-based argument position.
        arg: usize,
        multiply: i64,
        #[serde(default)]
        add: i64,
    },
}

/// The first generated case, row numbers and positions are all one-based.
/// Cells are in Cartesian order, with the last input changing fastest.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub first_case: usize,
    pub shape: Vec<usize>,
    pub row_count: usize,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Serialize)]
pub struct Cell {
    pub row: usize,
    pub positions: Vec<usize>,
}

impl Coverage {
    pub fn cell(&self, case: usize) -> Option<&Cell> {
        self.cells.get(case.checked_sub(self.first_case)?)
    }
}
