//! Notice a file that only moved. What it held is still there, so nobody has to
//! look for it.
use super::{Tree, graph};
use alchemi_adapters::{WebSyntax, cases::Reader, python::PythonSyntax};
use std::{
    cell::{Cell, OnceCell},
    collections::{BTreeMap, BTreeSet},
};

/// How many places with one name or one path a file is compared with,
const PLACES: usize = 20;
/// how many names and lines all files of a change are compared by,
const STEPS: usize = 50_000_000;
/// and how many new tests are kept. What nobody compared is reported.
const CASES: usize = 200_000;

/// Names with their lines.
pub(super) type Lines = BTreeMap<String, usize>;

/// Reads the public names of files, each with its line.
#[derive(Default)]
pub(super) struct Names {
    web: WebSyntax,
    python: PythonSyntax,
}

impl Names {
    /// `None` if the file does not parse.
    pub fn read(&mut self, file: &str, text: &str) -> Option<Lines> {
        let names = if python(file) {
            self.python.surface(text)
        } else {
            self.web.surface(file, text)
        };
        names.ok().map(|names| names.0)
    }
}

fn python(file: &str) -> bool {
    file.ends_with(".py")
}

/// What a changed file has that it did not have before.
struct Place<'a> {
    names: Lines,
    text: &'a str,
    lines: OnceCell<Vec<&'a str>>,
}

/// The public names that a change added, and where.
pub(super) struct Added<'a> {
    places: Vec<Place<'a>>,
    /// The positions of the places by a name that they added,
    by_name: BTreeMap<String, Vec<usize>>,
    /// and by the ends of their paths.
    by_path: BTreeMap<String, Vec<usize>>,
    texts: BTreeSet<&'a str>,
    steps: Cell<usize>,
}

impl<'a> Added<'a> {
    pub fn new(names: &mut Names, before: &Tree, after: &'a Tree, changed: &[String]) -> Self {
        let (mut by_name, mut by_path) =
            (BTreeMap::<_, Vec<_>>::new(), BTreeMap::<_, Vec<_>>::new());
        let mut places = Vec::new();
        for file in changed {
            let Some(text) = after.get(file) else {
                continue;
            };
            let Some(mut now) = names.read(file, text) else {
                continue;
            };
            if let Some(old) = before.get(file) {
                let Some(old) = names.read(file, old) else {
                    continue;
                };
                now.retain(|name, _| !old.contains_key(name));
            }
            for name in now.keys() {
                by_name.entry(name.clone()).or_default().push(places.len());
            }
            for path in ends(file) {
                by_path.entry(path).or_default().push(places.len());
            }
            places.push(Place {
                names: now,
                text,
                lines: OnceCell::new(),
            });
        }
        let texts = changed.iter().filter_map(|file| after.get(file));
        Self {
            texts: texts.map(String::as_str).collect(),
            places,
            by_name,
            by_path,
            steps: Cell::new(STEPS),
        }
    }

    /// Takes some of the steps that this change has left.
    fn spend(&self, steps: usize) -> bool {
        let left = self.steps.get().checked_sub(steps);
        self.steps.set(left.unwrap_or(0));
        left.is_some()
    }

    /// The names of a file that is gone, without the ones that it took along.
    /// Their new file has most of its lines too, because a name such as `default`
    /// or `main` alone would prove nothing.
    pub fn lost(&self, file: &str, text: &str, mut names: Lines) -> Lines {
        if self.texts.contains(text) {
            return Lines::new();
        }
        // A file mostly keeps its own name or its folder's name. After that,
        // the rarest of its names leads to the fewest places.
        let paths = ends(file).into_iter();
        let paths: Vec<_> = paths.filter_map(|path| self.by_path.get(&path)).collect();
        let lists = names.keys().filter_map(|name| self.by_name.get(name));
        let mut lists: Vec<_> = lists.collect();
        lists.sort_by_key(|list| list.len());
        let lists = paths.into_iter().chain(lists);
        let own = lines(text);
        let mut seen = BTreeSet::new();
        for &at in lists.flat_map(|list| list.iter().take(PLACES)) {
            let place = &self.places[at];
            if !seen.insert(at) {
                continue;
            }
            let few = names.len().min(place.names.len());
            if !self.spend(few) {
                break;
            }
            let shared = match few == names.len() {
                true => names.keys().any(|name| place.names.contains_key(name)),
                false => place.names.keys().any(|name| names.contains_key(name)),
            };
            if !shared {
                continue;
            }
            let other = place.lines.get_or_init(|| lines(place.text));
            if !self.spend(own.len() + other.len()) {
                break;
            }
            if most(&own, other) {
                names.retain(|name, _| !place.names.contains_key(name));
            }
            if names.is_empty() {
                break;
            }
        }
        names
    }
}

/// The last parts of a path as people read them, without case, dashes and the
/// ending. The longest one comes first.
fn ends(file: &str) -> Vec<String> {
    let path = file.rsplit_once('.').map_or(file, |(path, _)| path);
    let letters = |part: &str| -> String {
        let letters = part.chars().filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect()
    };
    let mut ends = Vec::<String>::new();
    for part in path.rsplit('/').take(4).map(letters) {
        let longer = ends.last().map(|end| format!("{part}/{end}"));
        ends.push(longer.unwrap_or(part));
    }
    ends.reverse();
    ends
}

/// The lines of a text that tell it from others, sorted. Many files have the same
/// license or the same imports, and some imports change with the folder.
fn lines(text: &str) -> Vec<&str> {
    let common = |line: &str| {
        let starts = ["//", "/*", "*", "#", "import ", "from "];
        starts.iter().any(|start| line.starts_with(start))
    };
    let lines = text.lines().map(str::trim);
    let mut lines: Vec<_> = lines
        .filter(|line| line.contains(char::is_alphanumeric) && !common(line))
        .collect();
    lines.sort_unstable();
    lines
}

/// Are most of these sorted lines among the other ones?
fn most(lines: &[&str], other: &[&str]) -> bool {
    let (mut kept, mut at) = (0, 0);
    for line in lines {
        while other.get(at).is_some_and(|next| next < line) {
            at += 1;
        }
        if other.get(at) == Some(line) {
            (kept, at) = (kept + 1, at + 1);
        }
    }
    kept * 2 > lines.len()
}

/// What decides whether a runner takes a file as a test. Most runners go by its
/// name, and Cargo by its folder.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Kind<'a> {
    language: &'a str,
    named: bool,
    target: bool,
}

impl<'a> Kind<'a> {
    fn of(file: &'a str) -> Self {
        const PARTS: [&str; 7] = [
            ".test.", ".spec.", ".cy.", ".e2e.", ".test-d.", ".spec-d.", ".tst.",
        ];
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
        let stem = name.split('.').next().unwrap_or(name);
        let ending = name.rsplit('.').next().unwrap_or(name);
        Self {
            language: match ending {
                "py" | "rs" | "swift" => ending,
                _ => "",
            },
            named: PARTS.iter().any(|part| name.contains(part))
                || ["test_", "test-"].iter().any(|word| stem.starts_with(word))
                || ["_test", "-test"].iter().any(|word| stem.ends_with(word)),
            target: folder.rsplit('/').next() == Some("tests"),
        }
    }

    /// Would a runner that takes a file like this take the other one as well?
    fn runs(self, other: Self) -> bool {
        self.language == other.language
            && (other.named || !self.named)
            && (self.language != "rs" || other.target)
    }
}

/// The tests that a change added, and in what kind of file.
pub(super) struct Tests<'a> {
    reader: Reader,
    /// The files that were added with a text.
    copies: BTreeMap<&'a str, BTreeSet<Kind<'a>>>,
    /// The files that got a test, and whether it always runs there.
    cases: BTreeMap<String, BTreeSet<(Kind<'a>, bool)>>,
}

impl<'a> Tests<'a> {
    pub fn new(before: &Tree, after: &'a Tree, changed: &'a [String]) -> Self {
        let mut reader = Reader::default();
        let mut copies = BTreeMap::<_, BTreeSet<_>>::new();
        let mut cases = BTreeMap::<_, BTreeSet<_>>::new();
        for file in changed.iter().filter(|file| graph::test_candidate(file)) {
            let Some(text) = after.get(file) else {
                continue;
            };
            let kind = Kind::of(file);
            let mut known = BTreeSet::new();
            match before.get(file).map(|old| reader.cases(file, old)) {
                Some(Some(old)) => known.extend(old.iter().filter_map(|case| case.key())),
                Some(None) => continue,
                None => _ = copies.entry(text.as_str()).or_default().insert(kind),
            }
            for case in reader.cases(file, text).into_iter().flatten() {
                if let Some(key) = case.key().filter(|key| !known.contains(key))
                    && cases.len() < CASES
                {
                    cases
                        .entry(key)
                        .or_default()
                        .insert((kind, !case.skipped()));
                }
            }
        }
        Self {
            reader,
            copies,
            cases,
        }
    }

    /// Does every test of a file that is gone have a new place, with the same
    /// titles and assertions? A copy of the file needs no test in it.
    pub fn kept(&mut self, file: &str, text: &str) -> bool {
        let kind = Kind::of(file);
        let copies = self.copies.get(text);
        if copies.is_some_and(|kinds| kinds.iter().any(|&other| kind.runs(other))) {
            return true;
        }
        let cases = self.reader.cases(file, text).unwrap_or_default();
        let key = |case: &alchemi_adapters::cases::Case| Some((case.key()?, case.skipped()));
        let mut cases = cases.iter().filter_map(key).peekable();
        cases.peek().is_some()
            && cases.all(|(key, skipped)| {
                self.cases.get(&key).is_some_and(|places| {
                    let mut places = places.iter();
                    places.any(|&(other, always)| (always || skipped) && kind.runs(other))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many files with a path and a text by their number.
    fn many(path: impl Fn(usize) -> String, text: impl Fn(usize) -> String) -> Tree<'static> {
        let files: Vec<_> = (0..300).map(|n| (path(n), text(n))).collect();
        let files = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()));
        Tree::alone(&files.collect::<Vec<_>>())
    }

    fn lost(before: &[(&str, &str)], after: &[(&str, &str)]) -> Vec<String> {
        between(&Tree::alone(before), &Tree::alone(after))
    }

    fn between(before: &Tree, after: &Tree) -> Vec<String> {
        let changed: Vec<_> = before.changed(after).into_iter().collect();
        let mut names = Names::default();
        let added = Added::new(&mut names, before, after, &changed);
        let gone = changed.iter().filter(|file| !after.contains_key(file));
        let mut lost = Vec::new();
        for file in gone {
            let text = before.get(file).unwrap();
            let names = names.read(file, text).unwrap();
            lost.extend(added.lost(file, text, names).into_keys());
        }
        lost
    }

    const CART: &str = "import { tax } from './tax';\nexport const total = (a) => a + tax(a);\nexport default total;\nexport function empty() {\n  return [];\n}\n";

    #[test]
    fn a_moved_file_takes_its_names_along() {
        let moved = CART.replace("./tax", "../price/tax");
        assert!(lost(&[("a/cart.ts", CART)], &[("b/basket.ts", &moved)]).is_empty());
        assert!(lost(&[("a/cart.js", CART)], &[("a/cart.ts", CART)]).is_empty());
        // Another file can take all of it in.
        let shop = "export const open = true;\n";
        let both = format!(
            "{shop}{}",
            CART.replace("default total", "{ total as default }")
        );
        assert!(
            lost(
                &[("cart.ts", CART), ("shop.ts", shop)],
                &[("shop.ts", &both)]
            )
            .is_empty()
        );
        // One name did not come along.
        let less = CART.replace("export function empty", "function empty");
        assert_eq!(lost(&[("cart.ts", CART)], &[("b.ts", &less)]), ["empty"]);
        // Only the larger part of a file that was split is like the old one.
        let empty = "export function empty() {\n  return [];\n}\n";
        let whole = format!("{CART}export const open = true;\n");
        let first = whole.replace(empty, "");
        let split = [("cart/total.ts", first.as_str()), ("cart/empty.ts", empty)];
        assert_eq!(lost(&[("cart.ts", &whole)], &split), ["empty"]);
    }

    #[test]
    fn a_name_alone_proves_no_move() {
        let page = "export default function Page() {\n  return 'about';\n}\n";
        let other = "import { a } from './a';\nexport default a('home', { wide: true });\n";
        assert_eq!(
            lost(&[("about.ts", page)], &[("home.ts", other)]),
            ["default"]
        );
        // Both begin with the same license or the same imports.
        for start in [
            "// Anybody may copy it,\n// change it\n// and sell it.\n",
            "/* Anybody may copy it, */\n/* change it */\n/* and sell it. */\n",
            "/**\n * Anybody may copy it,\n * change it\n * and sell it.\n */\n",
            "import a from 'a';\nimport b from 'b';\nimport c from 'c';\n",
        ] {
            let (page, other) = (start.to_owned() + page, start.to_owned() + other);
            let gone = lost(&[("about.ts", &page)], &[("home.ts", &other)]);
            assert_eq!(gone, ["default"], "{start}");
        }
        for start in [
            "# Anybody may copy it,\n# change it\n# and sell it.\n",
            "from a import b\nfrom c import d\nfrom e import f\n",
        ] {
            let run = |body: &str| format!("{start}def run():{body}\n");
            let gone = lost(&[("a.py", &run("pass"))], &[("b.py", &run("return 1"))]);
            assert_eq!(gone, ["run"], "{start}");
        }
        // It had the names and the lines already.
        let copies = [("a.ts", CART), ("b.ts", CART)];
        let edited = format!("{CART}// More.\n");
        assert_eq!(lost(&copies, &[("b.ts", &edited)]).len(), 3);
        // Nobody knows what a file had that did not parse.
        let broken = [("a.ts", CART), ("b.ts", "export const {")];
        assert_eq!(lost(&broken, &[("b.ts", &edited)]).len(), 3);
        assert_eq!(
            lost(&[("a.py", "def run(): pass\n")], &[("a.ts", CART)]),
            ["run"]
        );
        let python = "def run():\n    return 1\n";
        assert!(lost(&[("a.py", python)], &[("b.py", python)]).is_empty());
        assert_eq!(
            lost(&[("a.py", python)], &[("b.py", "def go(): pass\n")]),
            ["run"]
        );
    }

    #[test]
    fn most_lines_have_to_be_there_as_often_as_before() {
        assert!(most(&["a", "b", "c"], &["a", "c", "d"]));
        assert!(!most(&["a", "b"], &["a", "c"]));
        assert!(!most(&["a", "a", "a", "b"], &["a", "b"]));
        assert!(!most(&[], &["a"]));
    }

    #[test]
    fn the_rarest_name_leads_to_the_new_place_first() {
        let new = "export const rare = 1;\nexport default rare;\n";
        let old = format!("// Old.\n{new}");
        let others = (0..PLACES).map(|n| (format!("b{n}.ts"), format!("export default {n};\n")));
        let mut files: Vec<_> = others.collect();
        files.push(("z.ts".into(), new.into()));
        let files = files.iter().map(|(file, text)| (&**file, &**text));
        let after = Tree::alone(&files.collect::<Vec<_>>());
        let before = Tree::alone(&[("a.ts", &old)]);
        let changed: Vec<_> = before.changed(&after).into_iter().collect();
        let mut names = Names::default();
        let added = Added::new(&mut names, &before, &after, &changed);
        added.steps.set(10);
        let own = names.read("a.ts", &old).unwrap();
        assert_eq!(added.lost("a.ts", &old, own), Lines::new());
    }

    #[test]
    fn each_file_of_a_large_move_finds_its_own_place() {
        assert_eq!(
            ends("a/b/c/d/e-F.test.ts"),
            ["b/c/d/eftest", "c/d/eftest", "d/eftest", "eftest"]
        );
        assert_eq!(ends("UserCard.jsx"), ["usercard"]);
        // All of them have the same name, and each has a text of its own.
        let text = |from: &'static str| {
            move |n: usize| {
                let calls = (0..9).map(|k| format!("call({n}, {k});\n"));
                let calls: String = calls.collect();
                format!("import a from '{from}';\n{calls}export default a;\n")
            }
        };
        let old = many(|n| format!("old/Card{n}/index.js"), text("./a"));
        for path in [
            |n| format!("lib/card-{n}/index.ts"),
            |n| format!("old/card_{n}/index.js"),
            |n| format!("new/deep/Card{n}/index.tsx"),
        ] {
            assert!(between(&old, &many(path, text("../a"))).is_empty());
        }
        let other = |n| format!("lib/{}/index.ts", n + 1_000);
        assert!(between(&old, &many(other, text("./a"))).is_empty());
        assert!(!between(&old, &many(other, text("../a"))).is_empty());
    }

    #[test]
    fn a_change_that_is_too_large_to_compare_hides_nothing() {
        let after = Tree::alone(&[("b.ts", CART)]);
        let old = format!("// Old.\n{CART}");
        let before = Tree::alone(&[("a.ts", &old)]);
        let changed = ["a.ts".into(), "b.ts".into()];
        let mut names = Names::default();
        let added = Added::new(&mut names, &before, &after, &changed);
        let mut lost = |steps| {
            added.steps.set(steps);
            added
                .lost("a.ts", &old, names.read("a.ts", &old).unwrap())
                .len()
        };
        assert_eq!([lost(0), lost(3), lost(9), lost(STEPS)], [3, 3, 3, 0]);
    }

    fn kept(file: &str, before: &[(&str, &str)], after: &[(&str, &str)]) -> bool {
        let (before, after) = (Tree::alone(before), Tree::alone(after));
        let changed: Vec<_> = before.changed(&after).into_iter().collect();
        let text = before.get(file).unwrap();
        Tests::new(&before, &after, &changed).kept(file, text)
    }

    const WEB: &str = "import { add, remove } from './cart';\ndescribe('cart', () => {\n  test('adds', () => {\n    expect(add(1, 2)).toBe(3);\n  });\n  it('removes', async () => {\n    await expect(remove()).resolves.toBe(1);\n  });\n});\n";

    #[test]
    fn a_moved_test_file_brings_every_test_along() {
        let gone = [("cart.test.ts", WEB)];
        let there = |after: &[(&str, &str)]| kept("cart.test.ts", &gone, after);
        let import = WEB.replace("./cart", "../src/cart");
        let more = format!("{WEB}test('new', () => {{ expect(1).toBe(1); }});\n");
        assert!(there(&[("lib/cart.test.ts", &import)]));
        assert!(there(&[("lib/basket.spec.tsx", &more)]));
        // Two files can share the tests, but each one has to be there.
        let adds = WEB.replace("it('removes'", "it('takes'");
        let removes = WEB.replace("test('adds'", "test('sums'");
        assert!(there(&[("a.test.ts", &adds), ("b.test.ts", &removes)]));
        for lost in [
            adds,
            removes,
            WEB.replace("describe('cart'", "describe('other'"),
            WEB.replace(".toBe(3)", ".toBe(4)"),
            WEB.replace("    expect(add(1, 2)).toBe(3);\n", ""),
            WEB.replace("it('removes'", "it.skip('removes'"),
            "test('broken', () => {".into(),
        ] {
            assert!(!there(&[("a.test.ts", &lost)]), "{lost}");
        }
        // Runners would not find these, and this is no test of the project.
        for place in ["tests/cart.ts", "src/cart.ts", "cart.test.d.ts"] {
            assert!(!there(&[(place, WEB)]), "{place}");
        }
        // A skipped test may run in its new place.
        let skipped = WEB.replace("it('removes'", "it.skip('removes'");
        let gone = [("a.test.ts", skipped.as_str())];
        assert!(kept("a.test.ts", &gone, &[("b.test.ts", WEB)]));
        let still = skipped.replace("./cart", "./basket");
        assert!(kept("a.test.ts", &gone, &[("b.test.ts", &still)]));
    }

    #[test]
    fn tests_that_were_there_before_are_no_new_place() {
        let both = [("a.test.ts", WEB), ("b.test.ts", WEB)];
        let edited = format!("{WEB}// More.\n");
        assert!(!kept("a.test.ts", &both, &[("b.test.ts", &edited)]));
        // Nobody knows what a file had that did not parse.
        let broken = [("a.test.ts", WEB), ("b.test.ts", "test('a', () => {")];
        assert!(!kept("a.test.ts", &broken, &[("b.test.ts", WEB)]));
    }

    #[test]
    fn a_helper_or_script_can_move_too() {
        let helper = "export const user = { name: 'Ada' };\n";
        let gone = [("tests/user.ts", helper)];
        assert!(kept("tests/user.ts", &gone, &[("test/users.ts", helper)]));
        let changed = "export const user = { name: 'Bob' };\n";
        assert!(!kept("tests/user.ts", &gone, &[("test/users.ts", changed)]));
        assert!(!kept("tests/user.ts", &gone, &[("test/users.py", helper)]));
        let script = |path: &str| {
            format!(
                "import assert from 'node:assert';\nimport {{ a }} from '{path}';\nassert(a());\n"
            )
        };
        let (old, new) = (script("../a"), script("../../a"));
        assert!(kept(
            "test/a.mjs",
            &[("test/a.mjs", &old)],
            &[("test/b/a.mjs", &new)]
        ));
        let python = "from cart import add\n\nclass TestCart:\n    def test_add(self):\n        assert add(1) == 2\n";
        let moved = python.replace("from cart", "from shop.cart");
        let gone = [("test_cart.py", python)];
        assert!(kept(
            "test_cart.py",
            &gone,
            &[("tests/test_basket.py", &moved)]
        ));
        assert!(!kept("test_cart.py", &gone, &[("tests/basket.py", &moved)]));
        let gone = [("cart_test.py", python)];
        let there = |place| kept("cart_test.py", &gone, &[(place, &moved)]);
        assert!(there("tests/basket_test.py") && !there("tests/basket.py"));
    }

    #[test]
    fn a_rust_test_stays_a_target_of_its_own() {
        let text = "use cart::add;\n#[test]\nfn adds() { assert_eq!(add(1), 2); }\n";
        let moved = text.replace("cart::", "shop::");
        let gone = [("tests/cart.rs", text)];
        assert!(kept(
            "tests/cart.rs",
            &gone,
            &[("shop/tests/cart.rs", &moved)]
        ));
        for place in ["tests/common/cart.rs", "src/tests.rs"] {
            assert!(!kept("tests/cart.rs", &gone, &[(place, &moved)]), "{place}");
        }
    }
}
