//! What the parts of a team agreed on, as far as a gate uses it. A planner
//! writes more than this. Everything else is dropped when the plan is read.
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<Contract>,
    pub parts: Vec<Part>,
}

/// Files that several parts rely on, and who writes them.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Contract {
    pub files: Vec<String>,
    /// A part, or a step that is not one, such as a common scaffold.
    pub owner: String,
}

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    /// The files that only this part changes.
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Tests::is_empty")]
    pub tests: Tests,
}

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Tests {
    #[serde(default)]
    pub files: Vec<String>,
}

impl Tests {
    fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// An entry that ends in a slash is a folder. Any other one is a single file.
pub fn covers(entries: &[String], file: &str) -> bool {
    entries.iter().any(|entry| {
        if entry.ends_with('/') {
            file.starts_with(entry.as_str())
        } else {
            file == entry
        }
    })
}

impl Plan {
    pub fn part(&self, id: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.id == id)
    }

    /// The part whose own files include this one.
    pub fn holder(&self, file: &str) -> Option<&Part> {
        self.parts.iter().find(|part| covers(&part.scope, file))
    }

    pub fn contract(&self, file: &str) -> Option<&Contract> {
        self.contracts.iter().find(|c| covers(&c.files, file))
    }

    /// The part that has to write this file. A contract names its owner,
    /// wherever the file is.
    pub fn writer(&self, file: &str) -> Option<&Part> {
        match self.contract(file) {
            Some(contract) => self.part(&contract.owner),
            None => self.holder(file),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn a_folder_ends_in_a_slash_and_any_other_entry_is_one_file() {
        let entries = paths(&["src/api/", "src/app.ts"]);
        for file in ["src/api/a.ts", "src/api/deep/b.ts", "src/app.ts"] {
            assert!(covers(&entries, file), "{file}");
        }
        for file in ["src/api", "src/apis/a.ts", "src/app.tsx", "src/app.ts/x"] {
            assert!(!covers(&entries, file), "{file}");
        }
    }

    #[test]
    fn a_contract_says_who_writes_a_file_before_its_folder_does() {
        let part = |id: &str, scope: &[&str]| Part {
            id: id.into(),
            scope: paths(scope),
            ..Part::default()
        };
        let contract = |file: &str, owner: &str| Contract {
            files: paths(&[file]),
            owner: owner.into(),
        };
        let plan = Plan {
            contracts: vec![
                contract("src/db/store.ts", "db"),
                contract("src/db/item.ts", "scaffold"),
                contract("src/api/client.ts", "db"),
            ],
            parts: vec![part("api", &["src/api/"]), part("db", &["src/db/"])],
        };
        let writer = |file: &str| plan.writer(file).map(|part| part.id.as_str());
        assert_eq!(writer("src/db/store.ts"), Some("db"));
        assert_eq!(writer("src/db/pool.ts"), Some("db"));
        assert_eq!(writer("src/api/client.ts"), Some("db"));
        // The scaffold wrote this one, so no part has to.
        assert_eq!(writer("src/db/item.ts"), None);
        assert_eq!(plan.holder("src/db/item.ts").unwrap().id, "db");
        assert_eq!(writer("src/app.ts"), None);
    }

    #[test]
    fn only_what_a_gate_needs_is_read_and_written() {
        let text = r#"{"split":true,"parts":[{"id":"a","title":"T","scope":["x/"],"tests":{"files":[],"command":"c"}}],"contracts":[]}"#;
        let plan: Plan = serde_json::from_str(text).unwrap();
        let short = serde_json::to_string(&plan).unwrap();
        assert_eq!(short, r#"{"parts":[{"id":"a","scope":["x/"]}]}"#);
        assert_eq!(serde_json::from_str::<Plan>(&short).unwrap(), plan);
    }
}
