//! Notice when a repair changed a check instead of the code.
use super::super::{
    Files,
    base::{self, Edit},
    graph,
};
use super::trail::Commit;
use alchemi_adapters::cases::{Case, Loss, Reader, weakened};
use alchemi_core::gate::Tampered;
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// What changed between the commit that showed a finding and the head.
#[derive(Default)]
pub(super) struct Changes {
    /// No repair may touch these: the review's own settings and protected files.
    pub always: Vec<Tampered>,
    /// Weaker tests and other test settings.
    pub tests: Vec<Tampered>,
    /// Files that left the review, by their earlier path.
    pub hidden: BTreeMap<String, Tampered>,
}

fn note(file: &str, line: Option<usize>, what: impl Into<String>) -> Tampered {
    Tampered {
        file: file.into(),
        line,
        what: what.into(),
    }
}

/// Is this finding about a test? Then losing a check can make it disappear.
pub(super) fn about_tests(rule: &str, file: &str) -> bool {
    graph::test_candidate(file) || rule.starts_with("testing.") && rule != "testing.no-import"
}

// These files decide which checks run or how strict they are.
fn settings(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    (matches!(
        stem,
        "vitest" | "vite" | "jest" | "playwright" | "cypress" | "ava" | "eslint" | "karma"
    ) && [".config.", ".workspace.", ".setup.", ".conf."]
        .iter()
        .any(|part| name.contains(part)))
        || (stem == "tsconfig" && name.ends_with(".json"))
        || [".mocharc", ".eslintrc", ".oxlintrc"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || matches!(
            name,
            "biome.json"
                | "turbo.json"
                | "pytest.ini"
                | "tox.ini"
                | "setup.cfg"
                | "pyproject.toml"
                | "conftest.py"
                | "Cargo.toml"
                | "nextest.toml"
                | "Makefile"
                | "justfile"
        )
        || path.starts_with(".github/workflows/")
        || path.ends_with(".cargo/config.toml")
}

fn test_data(path: &str) -> bool {
    path.split('/').any(|part| {
        matches!(
            part,
            "tests"
                | "test"
                | "__tests__"
                | "__snapshots__"
                | "fixtures"
                | "__fixtures__"
                | "testdata"
        )
    }) || path.ends_with(".snap")
}

fn scripts(text: Option<&String>) -> BTreeMap<String, String> {
    text.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|manifest| serde_json::from_value(manifest.get("scripts")?.clone()).ok())
        .unwrap_or_default()
}

// A name is an identifier in practice. Leave out anything that is not.
fn script(name: &str) -> &str {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b":_-.".contains(&b);
    if name.len() <= 60 && name.bytes().all(plain) {
        name
    } else {
        "package"
    }
}

fn describe(loss: Loss) -> &'static str {
    match loss {
        Loss::Case => "lost a test",
        Loss::Skipped => "has a test that is now skipped",
        Loss::Check => "had an assertion that was removed or changed",
    }
}

fn code(path: &str) -> bool {
    [
        ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".py", ".rs", ".swift",
    ]
    .iter()
    .any(|suffix| path.ends_with(suffix))
        && !graph::declaration(path)
}

/// Rust keeps unit tests next to the code. Its other assertions are not tests.
fn cases(reader: &mut Reader, path: &str, text: &str) -> Option<Vec<Case>> {
    let mut cases = reader.cases(path, text)?;
    if !graph::test_candidate(path) {
        cases.remove(0);
    }
    Some(cases)
}

/// Compare the tests of two snapshots. A deleted file counts once, unless all
/// of its cases moved elsewhere.
fn losses(
    pairs: &[(&str, Option<&String>, Option<&String>)],
    own: &BTreeSet<(&str, usize)>,
    out: &mut Vec<Tampered>,
) {
    let mut reader = Reader::default();
    let (mut before, mut after) = (vec![], vec![]);
    let mut gone = BTreeSet::new();
    for &(path, old, new) in pairs {
        let had = old.map(|text| cases(&mut reader, path, text));
        let has = new.map(|text| cases(&mut reader, path, text));
        match (had, has) {
            // Nobody can compare a file that only one side can read.
            (Some(Some(_)), Some(None)) => {
                out.push(note(path, None, "has tests that no longer parse"));
            }
            (Some(None), Some(None)) if !path.ends_with(".rs") => {
                out.push(note(path, None, "changed and its tests cannot be compared"));
            }
            (Some(None), None) => out.push(note(path, None, "was removed")),
            (had, has) => {
                if let Some(Some(cases)) = had {
                    if has.is_none() {
                        gone.insert(path);
                    }
                    before.push((path, cases));
                }
                if let Some(Some(cases)) = has {
                    after.push((path, cases));
                }
            }
        }
    }
    for (file, line, loss) in weakened(&before, &after, own) {
        if !gone.contains(file) {
            out.push(note(file, Some(line), describe(loss)));
        } else if !out.iter().any(|t| t.file == file) {
            out.push(note(file, None, "was removed"));
        }
    }
}

/// `own` holds the findings under repair. Their own assertions may change.
pub(super) fn since(
    root: &Path,
    seen: &Commit,
    head: &Commit,
    protect: &[String],
    own: &BTreeSet<(&str, usize)>,
) -> Result<Changes> {
    let mut out = Changes::default();
    let mut tests = vec![];
    let edits = base::differing(root, &seen.id, &head.id)?;
    for (path, edit) in &edits {
        if path == ".alchemi.toml" || path.starts_with(".alchemi/") {
            out.always
                .push(note(path, None, "changed the review settings"));
        } else if protect.iter().any(|prefix| base::covers(prefix, path)) {
            out.always
                .push(note(path, None, "is protected and changed"));
        }
        if settings(path) {
            out.tests
                .push(note(path, None, "changed the test settings"));
        } else if path.ends_with("package.json") {
            let now = scripts(head.files.get(path));
            for (name, command) in scripts(seen.files.get(path)) {
                if now.get(&name) != Some(&command) {
                    let what = format!("changed the {} script", script(&name));
                    out.tests.push(note(path, None, what));
                }
            }
        } else if code(path) {
            if graph::test_candidate(path) || path.ends_with(".rs") {
                tests.push((path.as_str(), seen.files.get(path), head.files.get(path)));
            }
        } else if test_data(path) && *edit != Edit::Added {
            out.tests.push(note(path, None, "is test data and changed"));
        }
    }
    losses(&tests, own, &mut out.tests);
    for (old, new) in base::renames(root, &seen.id, &head.id)? {
        if seen.files.contains_key(&old) && !head.files.contains_key(&new) {
            let what = format!("moved to {new}, which the review does not read");
            out.hidden.insert(old.clone(), note(&old, None, what));
        }
    }
    Ok(out)
}

/// A restored test file has to bring its tests back, here or elsewhere.
pub(super) fn restored(file: &str, before: &Files, head: &Files) -> Vec<Tampered> {
    let mut out = vec![];
    if before.get(file) == head.get(file) {
        return out;
    }
    let mut pairs = vec![(file, before.get(file), head.get(file))];
    pairs.extend(
        head.iter()
            .filter(|(path, text)| {
                *path != file
                    && code(path)
                    && graph::test_candidate(path)
                    && before.get(*path) != Some(*text)
            })
            .map(|(path, text)| (path.as_str(), None, Some(text))),
    );
    losses(&pairs, &BTreeSet::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_test_settings_and_data() {
        for path in [
            "vitest.config.ts",
            "packages/a/jest.config.js",
            "karma.conf.js",
            "tsconfig.build.json",
            ".eslintrc.cjs",
            "conftest.py",
            "crates/a/Cargo.toml",
            ".github/workflows/check.yml",
            ".cargo/config.toml",
        ] {
            assert!(settings(path), "{path}");
        }
        for path in ["src/config.ts", "src/vite.ts", "package.json", "README.md"] {
            assert!(!settings(path), "{path}");
        }
        assert!(test_data("src/__snapshots__/a.test.ts.snap"));
        assert!(test_data("tests/fixtures/cart.json"));
        assert!(!test_data("src/data.json"));
    }

    #[test]
    fn a_script_name_is_shown_only_if_it_looks_like_one() {
        assert_eq!(script("test:unit"), "test:unit");
        assert_eq!(script("a b"), "package");
        assert_eq!(script(&"a".repeat(61)), "package");
    }

    #[test]
    fn a_restored_file_needs_its_tests() {
        let files = |list: &[(&str, &str)]| -> Files {
            list.iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let case = "test('a', () => { expect(1).toBe(1); });\n";
        let before = files(&[("a.test.ts", case)]);
        assert!(restored("a.test.ts", &before, &before).is_empty());
        let empty = restored("a.test.ts", &before, &files(&[("a.test.ts", "")]));
        assert_eq!(empty[0].to_string(), "a.test.ts:1 lost a test");
        let moved = files(&[("a.test.ts", ""), ("b.test.ts", case)]);
        assert!(restored("a.test.ts", &before, &moved).is_empty());
    }
}
