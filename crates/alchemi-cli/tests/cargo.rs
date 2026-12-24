//! The rules about Rust packages in a real comparison. A manifest can break a
//! file that nobody touched, and an old finding has to stay an old one.
mod parts;

use parts::{Repo, change, command, finish, place};
use serde_json::{Value, json};

const CORE: &str = r#"[package]
name = "core-parts"
edition = "2024"

[features]
default = []
json = ["dep:serde_json"]

[dependencies]
serde_json = { version = "1", optional = true }
"#;
const APP: &str = r#"[package]
name = "app"
edition = "2024"

[dependencies]
core-parts = { path = "../core", features = ["json"] }
"#;
const LIB: &str = "#[cfg(feature = \"json\")]\npub mod json;\npub mod bytes;\n";
const JSON: &str = "use serde_json::Value;\n\npub fn read(text: &str) -> Option<Value> {\n    serde_json::from_str(text).ok()\n}\n";
const BYTES: &str = "pub fn first(from: &[u8]) -> u8 {\n    // SAFETY: the caller of `first` gives at least one byte, see the assertion.\n    assert!(!from.is_empty());\n    from[0]\n}\n";
const MAIN: &str =
    "use core_parts::json::read;\n\nfn main() {\n    println!(\"{:?}\", read(\"1\"));\n}\n";

fn workspace() -> Repo {
    Repo::new(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"core\"]\n"),
        ("app/Cargo.toml", APP),
        ("app/src/main.rs", MAIN),
        ("core/Cargo.toml", CORE),
        ("core/src/bytes.rs", BYTES),
        ("core/src/json.rs", JSON),
        ("core/src/lib.rs", LIB),
    ])
}

fn found(report: &Value) -> Vec<(&str, &str, u64)> {
    let list = report["findings"].as_array().unwrap();
    list.iter().map(place).collect()
}

#[test]
fn a_manifest_can_break_a_file_that_nobody_touched() {
    let repo = workspace();
    let without = APP.replace(", features = [\"json\"]", "");
    let report = change(&repo, &[("app/Cargo.toml", &without)]);
    let missing = ("cargo.missing-feature", "app/src/main.rs", 1);
    assert_eq!(found(&report), [missing]);
    assert_eq!(
        report["findings"][0]["evidence"],
        "core_parts::json is only there with the feature json of core, which only other packages can turn on."
    );
    let report = change(&repo, &[("app/Cargo.toml", APP)]);
    assert_eq!((found(&report), &report["resolved"]), (vec![], &json!(1)));
    // The other package can take the feature or its condition away too.
    let renamed = CORE.replace("json =", "text =");
    let report = change(&repo, &[("core/Cargo.toml", &renamed)]);
    let undeclared = ("cargo.undeclared-feature", "core/src/lib.rs", 1);
    assert_eq!(found(&report), [missing, undeclared]);
    let report = change(
        &repo,
        &[
            ("core/Cargo.toml", CORE),
            ("core/src/lib.rs", "pub mod bytes;\npub mod json;\n"),
        ],
    );
    let ungated = ("cargo.ungated-dependency", "core/src/json.rs", 1);
    assert_eq!(found(&report), [ungated]);
}

#[test]
fn one_file_that_a_build_does_not_have_stays_one_finding() {
    let repo = workspace();
    let open = LIB.replace("#[cfg(feature = \"json\")]\n", "");
    change(&repo, &[("core/src/lib.rs", &open)]);
    // The first use is gone, and the next one is on another line.
    let later = JSON.replace("use serde_json::Value;\n", "");
    let later = later.replace("Option<Value>", "Option<serde_json::Value>");
    let report = change(&repo, &[("core/src/json.rs", &later)]);
    assert_eq!((found(&report), &report["existing"]), (vec![], &json!(1)));
    // One more use breaks no build that worked before.
    let more = format!(
        "{later}\npub fn none() -> serde_json::Value {{\n    serde_json::Value::Null\n}}\n"
    );
    let report = change(&repo, &[("core/src/json.rs", &more)]);
    assert_eq!((found(&report), &report["existing"]), (vec![], &json!(1)));
    // The same for code that another package has only with a feature.
    let repo = workspace();
    let without = APP.replace(", features = [\"json\"]", "");
    change(&repo, &[("app/Cargo.toml", &without)]);
    let inside = "fn main() {\n    let text = \"1\";\n    println!(\"{:?}\", core_parts::json::read(text));\n}\n";
    let report = change(&repo, &[("app/src/main.rs", inside)]);
    assert_eq!((found(&report), &report["existing"]), (vec![], &json!(1)));
}

#[test]
fn only_a_manifest_says_what_the_code_next_to_it_has() {
    let other = "[package]\nname = \"other\"\n\n[features]\nfast = []\n";
    let repo = Repo::new(&[
        ("Cargo.toml", "[package]\nname = \"root\"\n"),
        ("OldCargo.toml", other),
        ("src/lib.rs", "pub fn go() {}\n"),
    ]);
    let fast = "#[cfg(feature = \"fast\")]\npub fn go() {}\n";
    let report = change(&repo, &[("src/lib.rs", fast)]);
    let undeclared = ("cargo.undeclared-feature", "src/lib.rs", 1);
    assert_eq!(found(&report), [undeclared]);
}

#[test]
fn an_old_block_stays_old_and_every_new_one_counts() {
    let repo = workspace();
    let one = "pub fn first(from: &[u8]) -> u8 {\n    unsafe { *from.get_unchecked(0) }\n}\n";
    let report = change(&repo, &[("core/src/bytes.rs", one)]);
    let rule = "quality.unexplained-unsafe";
    assert_eq!(found(&report), [(rule, "core/src/bytes.rs", 2)]);
    // It moves, and the same block comes in once more.
    let second = one.replace("first", "again");
    let both = format!("//! Bytes.\n\n{second}\n{one}");
    let report = change(&repo, &[("core/src/bytes.rs", &both)]);
    assert_eq!(found(&report), [(rule, "core/src/bytes.rs", 4)]);
    assert_eq!(report["existing"], 1);
    // The whole file moves with both of them.
    let report = change(
        &repo,
        &[
            ("core/src/bytes.rs", ""),
            ("core/src/raw.rs", &both),
            ("core/src/lib.rs", &LIB.replace("bytes", "raw")),
        ],
    );
    assert_eq!((found(&report), &report["existing"]), (vec![], &json!(2)));
    let told = both.replace(
        "    unsafe",
        "    // SAFETY: every caller checks the length first.\n    unsafe",
    );
    let report = change(&repo, &[("core/src/raw.rs", &told)]);
    assert_eq!((found(&report), &report["resolved"]), (vec![], &json!(2)));
}

#[test]
fn the_same_code_is_fine_in_a_program_and_not_in_a_library() {
    let repo = workspace();
    let load = "pub fn load() -> Vec<u8> {\n    std::fs::read(\"a\").unwrap()\n}\n";
    let main = format!("mod load;\n{MAIN}");
    let report = change(
        &repo,
        &[("app/src/load.rs", load), ("app/src/main.rs", &main)],
    );
    assert_eq!(found(&report), []);
    // It gets a library around it, and so other users.
    let report = change(&repo, &[("app/src/lib.rs", "pub mod load;\n")]);
    let panics = ("quality.panic-on-error", "app/src/load.rs", 2);
    assert_eq!(found(&report), [panics]);
    let fallible = "pub fn load() -> std::io::Result<Vec<u8>> {\n    std::fs::read(\"a\")\n}\n";
    let report = change(&repo, &[("app/src/load.rs", fallible)]);
    assert_eq!((found(&report), &report["resolved"]), (vec![], &json!(1)));
}

fn inventory(repo: &Repo, head: &str, more: &[&str]) -> (i32, String, String) {
    let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
    command.args(["inventory", ".", "--head", head]).args(more);
    finish(command, None)
}

#[test]
fn an_inventory_with_too_many_findings_says_where_they_are() {
    let repo = workspace();
    let file = |blocks: usize| format!("fn a() {{\n{}}}\n", "    unsafe {}\n".repeat(blocks));
    let head = repo.commit(&[
        ("core/src/bytes.rs", &file(4998)),
        ("vendor/a/src/one.rs", &file(2501)),
        ("vendor/a/src/two.rs", &file(2501)),
    ]);
    let run = |more: &[&str]| inventory(&repo, &head, more);
    let error = "alchemi: too many inventory findings, 10001 of at most 10000";
    let place = ". Most are in \"vendor/a/src\", see --exclude\n";
    let all = |blocks: usize| {
        let head = repo.commit(&[("core/src/bytes.rs", &file(blocks))]);
        inventory(&repo, &head, &[])
    };
    assert_eq!(all(4999), (2, "".into(), format!("{error}{place}")));
    let (code, out, _) = run(&[]);
    assert_eq!(
        (code, out.matches("unexplained-unsafe").count()),
        (1, 10000)
    );
    let (code, out, _) = run(&["--exclude", "vendor/a/src"]);
    assert_eq!((code, out.matches("unexplained-unsafe").count()), (1, 4998));
}

#[test]
fn an_inventory_lists_all_of_them() {
    let repo = workspace();
    let blocks = "    unsafe { one() };\n".repeat(150);
    let text = format!("pub fn many() {{\n{blocks}}}\n");
    let head = repo.commit(&[("core/src/bytes.rs", &text)]);
    let (code, out, _) = inventory(&repo, &head, &[]);
    let report: Value = serde_json::from_str(&out).unwrap();
    let list = report["findings"].as_array().unwrap();
    assert_eq!((code, list.len()), (1, 150));
    // The first of 150 is gone, and none of the others looks new.
    let fewer = text.replacen("    unsafe { one() };\n", "    one();\n", 1);
    let report = change(&repo, &[("core/src/bytes.rs", &fewer)]);
    assert_eq!((found(&report), &report["existing"]), (vec![], &json!(149)));
}
