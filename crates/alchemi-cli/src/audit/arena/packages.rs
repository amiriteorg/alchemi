//! Plant one defect at a time in a small Rust workspace and review all of it.
//! This runs neither Cargo nor any of the code.
use super::super::{Files, change::Imports, syntax};
use crate::arena::{Hit, unpack};
use alchemi_core::{Config, audit::Budgets};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

const WORKSPACE: &str = include_str!("../../../../../fixtures/arena/cargo/workspace.txt");
const SEEDS: &str = include_str!("../../../../../fixtures/arena/cargo/seeds.json");

/// Every text of the corpus with its name.
pub(crate) const TEXTS: [[&str; 2]; 2] = [["workspace", WORKSPACE], ["seeds", SEEDS]];

/// The rules that this corpus is about.
const RULES: [&str; 7] = [
    "cargo.missing-feature",
    "cargo.undeclared-feature",
    "cargo.ungated-dependency",
    "quality.dropped-error",
    "quality.panic-on-error",
    "quality.unexplained-unsafe",
    "quality.unsafe-contract",
];

#[derive(Deserialize)]
struct Seed {
    id: String,
    changes: Vec<Change>,
    expected: Vec<Hit>,
}

/// A text that is there once, and what takes its place.
#[derive(Deserialize)]
struct Change {
    file: String,
    from: String,
    to: String,
}

/// The workspace as it is, or with one of the defects.
pub(crate) struct Case {
    name: String,
    pub files: Files,
    pub expected: Vec<Hit>,
}

pub(crate) fn load() -> Result<Vec<Case>> {
    cases(unpack(WORKSPACE)?, serde_json::from_str(SEEDS)?)
}

fn cases(clean: Files, seeds: Vec<Seed>) -> Result<Vec<Case>> {
    let mut cases = vec![Case {
        name: "clean".into(),
        files: clean.clone(),
        expected: vec![],
    }];
    for seed in seeds {
        let mut files = clean.clone();
        for Change { file, from, to } in &seed.changes {
            let name = &seed.id;
            let text = files
                .get_mut(file)
                .with_context(|| format!("{name} changes {file}, which is not there"))?;
            let count = text.matches(from).count();
            ensure!(count == 1, "{name} finds its text {count} times in {file}");
            *text = text.replace(from, to);
        }
        let mut case = Case {
            name: seed.id,
            files,
            expected: vec![],
        };
        let labels = seed.expected.into_iter();
        case.expected = labels.map(|label| case.named(label)).collect();
        cases.push(case);
    }
    Ok(cases)
}

impl Case {
    fn named(&self, hit: Hit) -> Hit {
        Hit {
            file: format!("{}/{}", self.name, hit.file),
            ..hit
        }
    }

    /// What a review of the whole workspace reports.
    pub fn review(&self) -> Result<Vec<Hit>> {
        let mut issues = vec![];
        syntax::review(
            &self.files,
            &Config::default(),
            &Budgets::default(),
            false,
            &None,
            Some(&mut Imports::pinned(&self.files)),
            &mut issues,
        );
        if let Some(issue) = issues.iter().find(|issue| issue.rule == "syntax.parse") {
            bail!("cannot read {} of {}", issue.file, self.name);
        }
        issues.retain(|issue| RULES.contains(&issue.rule.as_str()));
        let hits = issues.into_iter().map(|issue| Hit {
            file: issue.file,
            rule: issue.rule,
            line: issue.line,
        });
        Ok(hits.map(|hit| self.named(hit)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_defect_goes_into_the_one_place_that_it_names() {
        let plant = |text: &str, file: &str, from: &str| {
            let change = Change {
                file: file.into(),
                from: from.into(),
                to: "fn c() {}".into(),
            };
            let seed = Seed {
                id: "seed".into(),
                changes: vec![change],
                expected: vec![],
            };
            let files = Files::from([("a.rs".into(), text.into())]);
            let cases = cases(files, vec![seed]).map_err(|error| error.to_string())?;
            let texts = cases.iter().map(|case| case.files["a.rs"].clone());
            Ok::<_, String>(texts.collect::<Vec<_>>())
        };
        let once = plant("fn a() {}\nfn b() {}\n", "a.rs", "fn b() {}");
        assert_eq!(once.unwrap()[1], "fn a() {}\nfn c() {}\n");
        for (text, file, error) in [
            ("fn a() {}\n", "a.rs", "seed finds its text 0 times in a.rs"),
            (
                "fn b() {}\nfn b() {}\n",
                "a.rs",
                "seed finds its text 2 times in a.rs",
            ),
            (
                "fn b() {}\n",
                "b.rs",
                "seed changes b.rs, which is not there",
            ),
        ] {
            assert_eq!(plant(text, file, "fn b() {}").unwrap_err(), error);
        }
    }

    #[test]
    fn a_finding_of_another_rule_does_not_count() {
        let mut case = load().unwrap().remove(0);
        let test = "#[test]\nfn late() {\n    if !ready() {\n        return;\n    }\n    assert!(done());\n}\n";
        case.files.insert("core/src/late.rs".into(), test.into());
        assert_eq!(case.review().unwrap(), []);
    }

    #[test]
    fn a_workspace_that_nobody_can_read_gets_no_score() {
        let mut case = load().unwrap().remove(0);
        case.files.insert("core/src/json.rs".into(), "fn (".into());
        let error = case.review().unwrap_err().to_string();
        assert_eq!(error, "cannot read core/src/json.rs of clean");
    }
}
