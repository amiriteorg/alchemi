//! Notice when a repair changed a check instead of the code.
use super::super::{
    Tree,
    base::{self, Edit},
    graph, identity,
};
use super::trail::Commit;
use alchemi_adapters::{
    AnalyzerAdapter, WebSyntax,
    cases::{Case, Loss, Reader, weakened},
    python::PythonSyntax,
};
use alchemi_core::{Config, audit::Issue, gate::Tampered};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
};

/// What changed between the commit that a repair is measured from and the head.
#[derive(Default)]
pub(super) struct Changes {
    /// No repair may touch these: the review's own settings and protected files.
    pub always: Vec<Tampered>,
    /// Weaker tests and other test settings.
    pub tests: Vec<Tampered>,
    /// Files that left the review, by their earlier path.
    pub hidden: BTreeMap<String, Tampered>,
    /// Empty handlers that only got a comment, by the position of the finding.
    pub excused: BTreeMap<usize, Tampered>,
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

/// Compare the commit that a repair is measured from with the head. `shown` had
/// the findings, so a file that is still the same as there hides none of them.
/// `base` is as the operator had it, so whoever puts that back loosens nothing.
/// `own` holds the findings under repair. Their own assertions may change.
pub(super) fn since(
    root: &Path,
    base: &str,
    (seen, shown, head): (&Commit, &str, &Commit),
    protect: &[String],
    own: &BTreeSet<(&str, usize)>,
) -> Result<Changes> {
    let mut out = Changes::default();
    let mut tests = vec![];
    let mut edits = base::differing(root, &seen.id, &head.id)?;
    if shown != seen.id {
        let other = base::differing(root, shown, &head.id)?;
        let other: BTreeSet<_> = other.into_iter().map(|(path, _)| path).collect();
        edits.retain(|(path, _)| other.contains(path));
    }
    let own_settings = |path: &str| path == ".alchemi.toml" || path.starts_with(".alchemi/");
    let protected = |path: &str| protect.iter().any(|prefix| base::covers(prefix, path));
    let fixed = |(path, _): &(String, Edit)| own_settings(path) || protected(path);
    let altered = match edits.iter().any(fixed) {
        true => base::differing(root, base, &head.id)?,
        false => vec![],
    };
    let altered: BTreeSet<_> = altered.into_iter().map(|(path, _)| path).collect();
    for (path, edit) in &edits {
        if let Some(end) = head.links.get(path)
            && !head.read(end)
        {
            let what = "is a link now, to something that the review does not read";
            out.hidden.insert(path.clone(), note(path, None, what));
        }
        let back = !altered.contains(path);
        if own_settings(path) {
            if !back {
                out.always
                    .push(note(path, None, "changed the review settings"));
            }
        } else if protected(path) {
            // The base never had one that is gone now. Somebody else can need it.
            if back && *edit != Edit::Removed {
                continue;
            }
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
pub(super) fn restored(file: &str, before: &Tree, head: &Tree) -> Vec<Tampered> {
    let mut out = vec![];
    if before.get(file) == head.get(file) {
        return out;
    }
    let mut pairs = vec![(file, before.get(file), head.get(file))];
    let changed = before.changed(head);
    let others = changed
        .iter()
        .filter(|path| *path != file && code(path) && graph::test_candidate(path));
    pairs.extend(others.filter_map(|path| Some((path.as_str(), None, Some(head.get(path)?)))));
    losses(&pairs, &BTreeSet::new(), &mut out);
    out
}

/// Which of these findings are only gone because their empty handler has a comment
/// now? A comment can spare new code a finding, but it does not repair one.
pub(super) fn excused(seen: &Commit, gone: &[usize], head: &Commit) -> BTreeMap<usize, Tampered> {
    if gone.is_empty() {
        return BTreeMap::new();
    }
    let changed = seen.files.changed(&head.files);
    let read = |files: &Tree| -> Vec<Issue> {
        let (mut web, mut python) = (WebSyntax::default(), PythonSyntax::default());
        let review = |file: &String| {
            let text = files.get(file)?;
            if file.ends_with(".py") {
                python.review(file, text, None).ok()
            } else if web.supports(file) {
                web.review(file, text, &Config::default(), None).ok()
            } else {
                None
            }
        };
        let reviews = changed.iter().filter_map(review);
        reviews.flat_map(|review| review.excused).collect()
    };
    let (mut before, after) = (read(&seen.files), read(&head.files));
    let known = before.len();
    before.extend(gone.iter().map(|&issue| seen.issues[issue].clone()));
    let pairs = identity::pair(&before, &after, &seen.files, &head.files);
    let excused = after.iter().zip(pairs).filter_map(|(now, pair)| {
        let issue = gone[pair?.0.checked_sub(known)?];
        let comment = note(&now.file, Some(now.line), "only got a comment");
        Some((issue, comment))
    });
    excused.collect()
}

/// Public names of a contract that are gone. Whoever deletes a placeholder has
/// not written what other parts rely on.
pub(super) fn dropped(file: &str, seen: &Tree, head: &Tree) -> Vec<Tampered> {
    let Some(now) = head.get(file) else {
        return vec![note(file, None, "was removed")];
    };
    let python = file.ends_with(".py");
    let names = seen.get(file).map(|text| {
        if python {
            PythonSyntax::default().surface(text)
        } else {
            WebSyntax::default().surface(file, text)
        }
    });
    let Some(Ok(names)) = names else {
        return vec![];
    };
    // A name can come from another file now. Then it is still in this one,
    // unless this file passes on everything.
    let word = if python { "import" } else { "export" };
    let mut rest = now.split(word).skip(1);
    if rest.any(|text| text.trim_start().starts_with('*')) {
        return vec![];
    }
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let words: HashSet<_> = now.split(|c| !part(c)).collect();
    let gone = names.0.into_iter();
    gone.filter(|(name, _)| !words.contains(name.as_str()))
        .map(|(_, line)| note(file, Some(line), "lost a name that other parts rely on"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_keeps_its_public_names() {
        let lost = |file: &str, before: &str, after: &str| {
            let list = dropped(
                file,
                &Tree::alone(&[(file, before)]),
                &Tree::alone(&[(file, after)]),
            );
            list.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        let stub = "export type A = 1;\nexport function a() { throw new Error('TODO'); }\n";
        for kept in [
            "export type A = 1;\nexport const a = () => 1;\n",
            "export type A = 1;\nexport { a } from './b';\n",
            "export * from './b';\n",
        ] {
            assert!(lost("a.ts", stub, kept).is_empty(), "{kept}");
        }
        assert_eq!(
            lost(
                "a.ts",
                stub,
                "export type A = 1;\nexport const other = 1;\n"
            ),
            ["a.ts:2 lost a name that other parts rely on"]
        );
        let stub = "def save(item):\n    raise NotImplementedError\n";
        assert!(lost("a.py", stub, "from .b import save\n").is_empty());
        assert!(lost("a.py", stub, "from .b import *\n").is_empty());
        assert_eq!(lost("a.py", stub, "import b\n").len(), 1);
        let files = Tree::alone(&[("a.py", stub)]);
        let gone = dropped("a.py", &files, &Tree::alone(&[]));
        assert_eq!(gone[0].to_string(), "a.py was removed");
    }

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
        let files = Tree::alone;
        let case = "test('a', () => { expect(1).toBe(1); });\n";
        let before = files(&[("a.test.ts", case)]);
        assert!(restored("a.test.ts", &before, &before).is_empty());
        let empty = restored("a.test.ts", &before, &files(&[("a.test.ts", "")]));
        assert_eq!(empty[0].to_string(), "a.test.ts:1 lost a test");
        let moved = files(&[("a.test.ts", ""), ("b.test.ts", case)]);
        assert!(restored("a.test.ts", &before, &moved).is_empty());
    }
}
