//! The rules about Rust code, from the text of whole projects.
use alchemi_adapters::index::Indexer;
use alchemi_graph::cargo::Crates;
use std::collections::BTreeMap;

/// What the rules say about these files, as "rule file:line evidence".
fn check(files: &[(&str, &str)]) -> Vec<String> {
    let mut indexer = Indexer::default();
    let mut manifests = BTreeMap::new();
    let mut read = BTreeMap::new();
    for &(name, text) in files {
        if let Some(folder) = name.strip_suffix("Cargo.toml") {
            manifests.insert(folder, text);
        } else {
            read.insert(name, indexer.review_rust(name, text).unwrap().source);
        }
    }
    let sources = read.iter().map(|(name, source)| (*name, source)).collect();
    let found = Crates::new(&manifests, &sources).check();
    let line = |one: &alchemi_core::audit::Issue| {
        format!("{} {}:{} {}", one.rule, one.file, one.line, one.evidence)
    };
    found.iter().map(line).collect()
}

/// The lines that one rule reports in the library of a small package.
fn lines(rule: &str, code: &str) -> Vec<usize> {
    let found = check(&[(MANIFEST, "[package]\nname = \"a\""), ("src/lib.rs", code)]);
    let start = format!("{rule} src/lib.rs:");
    let lines = found.iter().filter_map(|one| one.strip_prefix(&start));
    lines
        .map(|one| one.split(' ').next().unwrap().parse().unwrap())
        .collect()
}

const MANIFEST: &str = "Cargo.toml";

#[test]
fn a_condition_on_a_feature_that_nobody_declares_is_reported() {
    let code = r#"
#[cfg(feature = "json")]
mod json;
#[cfg(all(unix, not(feature = "jsn")))]
fn a() {}
#[cfg_attr(feature = "serde", derive(Clone))]
struct B;
fn c() -> bool {
    cfg!(feature = "yaml") || cfg!(feature = "json")
}
#[cfg(feature = "jsn")]
fn d() {
    match 1 {
        #[cfg(feature = "arm")]
        1 => {}
        _ => {}
    }
}
"#;
    let json = "#![cfg(feature = \"deep\")]\n";
    let manifest = "[package]\nname = \"a\"\n[features]\njson = []\n[dependencies]\nserde = { version = \"1\", optional = true }\n";
    let says = |line: &str, name: &str| {
        format!(
            "cargo.undeclared-feature {line} Cargo.toml declares no feature {name}, so no build turns it on."
        )
    };
    let files = [
        (MANIFEST, manifest),
        ("src/lib.rs", code),
        ("src/json.rs", json),
    ];
    assert_eq!(
        check(&files),
        [
            says("src/json.rs:1", "deep"),
            says("src/lib.rs:4", "jsn"),
            says("src/lib.rs:9", "yaml"),
            says("src/lib.rs:11", "jsn"),
            says("src/lib.rs:14", "arm"),
        ]
    );
    // A name behind "dep:" is no feature by itself.
    let named = manifest.replace("json = []", "json = [\"dep:serde\"]");
    let found = check(&[
        (MANIFEST, &named),
        ("src/lib.rs", code),
        ("src/json.rs", ""),
    ]);
    assert!(found.contains(&says("src/lib.rs:6", "serde")), "{found:?}");
}

#[test]
fn a_feature_that_something_else_can_turn_on_is_not_reported() {
    let code = "#[cfg(feature = \"extra\")]\nfn a() {}\n";
    let manifest = "[package]\nname = \"a\"\n";
    let library = |manifest: &str, more: &[(&str, &str)]| {
        let mut files = vec![(MANIFEST, manifest), ("src/lib.rs", code)];
        files.extend(more);
        check(&files)
    };
    assert_eq!(library(manifest, &[]).len(), 1);
    let expects = |names: &str| {
        format!(
            "{manifest}[lints.rust]\nunexpected_cfgs = {{ level = \"warn\", check-cfg = ['cfg(feature, values({names}))'] }}"
        )
    };
    assert!(library(&expects("\"extra\""), &[]).is_empty());
    assert!(library(&expects("any()"), &[]).is_empty());
    let shared = expects("\"extra\"").replace("[lints.", "[workspace.lints.");
    assert_eq!(library(&shared, &[]).len(), 1);
    let shared = format!("{shared}\n[lints]\nworkspace = true");
    assert!(library(&shared, &[]).is_empty());
    assert_eq!(library(&expects("\"other\""), &[]).len(), 1);
    let script = "fn main() { println!(\"cargo:rustc-cfg=feature=\\\"extra\\\"\"); }";
    for (prints, count) in [
        ("cargo:rustc-cfg=feature=\\\"extra\\\"", 0),
        (
            "cargo::rustc-check-cfg=cfg(feature, values(\\\"extra\\\"))",
            0,
        ),
        // Nobody knows what this one prints.
        ("cargo:rustc-cfg={name}", 0),
        // A name of its own is no feature.
        ("cargo:rustc-cfg=has_extra", 1),
        ("cargo:rustc-cfg=_extra", 1),
        ("cargo::rustc-check-cfg=cfg(has_extra)", 1),
        ("cargo:rustc-env=NAME={name}", 1),
    ] {
        let script = format!("fn main() {{ println!(\"{prints}\"); }}");
        let found = library(manifest, &[("build.rs", &script)]);
        assert_eq!(found.len(), count, "{prints}");
    }
    // Nobody compiles this script.
    let off = "[package]\nname = \"a\"\nbuild = false\n";
    assert_eq!(library(off, &[("build.rs", script)]).len(), 1);
    // Nobody compiles these files either, or nobody knows how.
    for name in ["src/old.rs", "scripts/a.rs"] {
        assert!(check(&[(MANIFEST, manifest), (name, code)]).is_empty());
    }
    for (path, count) in [
        ("", 1),
        ("#[path = \"part.rs\"]", 1),
        ("#[path = r\"b.rs\"]", 0),
        ("#[cfg_attr(unix, path = \"b.rs\")]", 0),
    ] {
        let root = format!("{path}\nmod part;");
        let part = [("src/lib.rs", root.as_str()), ("src/part.rs", code)];
        let found = check(&[(MANIFEST, manifest), part[0], part[1]]);
        assert_eq!(found.len(), count, "{path}");
    }
    assert!(check(&[("src/lib.rs", code)]).is_empty());
    assert!(check(&[(MANIFEST, "[package"), ("src/lib.rs", code)]).is_empty());
    let clippy = "#[cfg_attr(feature = \"cargo-clippy\", allow(clippy::all))]\nfn a() {}\n";
    assert!(check(&[(MANIFEST, manifest), ("src/lib.rs", clippy)]).is_empty());
}

#[test]
fn every_target_belongs_to_its_package() {
    let code = "#[cfg(feature = \"none\")]\nfn a() {}\n";
    let manifest = r#"
[package]
name = "a"
autobenches = false
[[bin]]
name = "tool"
path = "tools/tool.rs"
[[test]]
name = "special"
path = "checks/special.rs"
"#;
    let inner = r#"
[package]
name = "b"
build = ["make/one.rs", "make/two.rs"]
[lib]
path = "code/b.rs"
"#;
    let compiled = [
        "build.rs",
        "checks/special.rs",
        "examples/one.rs",
        "examples/two/main.rs",
        "inner/code/b.rs",
        "inner/make/one.rs",
        "inner/make/two.rs",
        "last/make.rs",
        "src/bin/three.rs",
        "src/lib.rs",
        "src/main.rs",
        "tests/four.rs",
        "tools/tool.rs",
    ];
    let mut files = vec![
        (MANIFEST, manifest),
        ("inner/Cargo.toml", inner),
        (
            "last/Cargo.toml",
            "[package]\nname = \"c\"\nbuild = \"make.rs\"",
        ),
    ];
    files.extend(compiled.map(|name| (name, code)));
    let others = [
        "benches/five.rs",
        "examples/two/part.rs",
        "inner/build.rs",
        "inner/src/lib.rs",
        "last/build.rs",
        "tests/help/a.rs",
    ];
    files.extend(others.map(|name| (name, code)));
    let found = check(&files);
    let place = |one: &String| one.split([' ', ':']).nth(1).unwrap().to_owned();
    assert_eq!(found.iter().map(place).collect::<Vec<_>>(), compiled);
    assert!(found[4].contains(" inner/Cargo.toml declares no feature none,"));
}

#[test]
fn modules_are_where_the_compiler_looks_for_them() {
    let marked = "#[cfg(feature = \"none\")]\nfn a() {}\n";
    let run = |root: &str, more: &[(&str, &str)], last: &str| {
        let mut files = vec![(MANIFEST, "[package]\nname = \"a\""), ("src/lib.rs", root)];
        let names: Vec<_> = more.iter().map(|(name, _)| format!("src/{name}")).collect();
        files.extend(
            names
                .iter()
                .zip(more)
                .map(|(name, one)| (name.as_str(), one.1)),
        );
        let last = format!("src/{last}");
        files.push((&last, marked));
        check(&files).len()
    };
    let path = |to: &str, rest: &str| format!("#[path = \"{to}\"] {rest}");
    let xy = &path("x/y.rs", "mod a;");
    for (root, more, last) in [
        ("mod a;", &[("a.rs", "mod b;")][..], "a/b.rs"),
        ("mod a;", &[("a/mod.rs", "mod b;")], "a/b.rs"),
        ("mod a;", &[("a/mod.rs", "mod b;")], "a/b/mod.rs"),
        ("mod a { mod b; }", &[], "a/b.rs"),
        ("mod a { mod b { mod c; } }", &[], "a/b/c.rs"),
        ("mod a;", &[("a.rs", "mod b { mod c; }")], "a/b/c.rs"),
        ("mod a;", &[("a/mod.rs", "mod b { mod c; }")], "a/b/c.rs"),
        ("mod r#fn { mod r#type; }", &[], "fn/type.rs"),
        // A path starts at the folder of its file, or of the module around it.
        (xy, &[], "x/y.rs"),
        ("mod a;", &[("a.rs", &path("x.rs", "mod b;"))], "x.rs"),
        ("mod a;", &[("a/mod.rs", &path("x.rs", "mod b;"))], "a/x.rs"),
        (
            &format!("mod a {{ {} }}", path("x.rs", "mod b;")),
            &[],
            "a/x.rs",
        ),
        (
            "mod a;",
            &[("a.rs", &format!("mod b {{ {} }}", path("x.rs", "mod c;")))],
            "a/b/x.rs",
        ),
        // The modules of a file with a path are next to it.
        (xy, &[("x/y.rs", "mod b;")], "x/b.rs"),
        (xy, &[("x/y.rs", "mod b { mod c; }")], "x/b/c.rs"),
        // A module in a file can have a path too.
        (&path("x", "mod a { mod b; }"), &[], "x/b.rs"),
        (&path(".", "mod a { mod b; }"), &[], "b.rs"),
        (
            &format!("mod a {{ {} }}", path("x", "mod b { mod c; }")),
            &[],
            "a/x/c.rs",
        ),
        (
            "mod a;",
            &[("a.rs", &path("x", "mod b { mod c; }"))],
            "x/c.rs",
        ),
    ] {
        assert_eq!(run(root, more, last), 1, "{root} {more:?} {last}");
    }
    for (root, more, last) in [
        ("mod a;", &[("a.rs", "mod b;")], "b.rs"),
        (xy, &[("x/y.rs", "mod b;")], "x/y/b.rs"),
        (xy, &[("x/y.rs", "mod b { mod c; }")], "x/y/b/c.rs"),
        (
            "mod a;",
            &[("a.rs", &path("x", "mod b { mod c; }"))],
            "a/x/c.rs",
        ),
    ] {
        assert_eq!(run(root, more, last), 0, "{root} {more:?} {last}");
    }
    // Nobody looks deeper than this.
    let names: Vec<_> = (0..70)
        .map(|at| format!("src/{}a.rs", "a/".repeat(at)))
        .collect();
    let part = format!("{marked}mod a;");
    let mut files = vec![(MANIFEST, "[package]\nname = \"a\""), ("src/lib.rs", &part)];
    files.extend(names.iter().map(|name| (name.as_str(), part.as_str())));
    assert_eq!(check(&files).len(), 65);
}

const SERDE: &str = r#"
[package]
name = "a"
[features]
default = ["json"]
json = ["dep:serde", "std"]
std = []
[dependencies]
serde = { version = "1", optional = true }
"#;

#[test]
fn an_optional_dependency_needs_its_feature() {
    let run = |code: &str, more: &[(&str, &str)]| {
        let mut files = vec![(MANIFEST, SERDE), ("src/lib.rs", code)];
        files.extend(more);
        let found = check(&files);
        assert!(
            found
                .iter()
                .all(|one| one.starts_with("cargo.ungated-dependency "))
        );
        let short = |one: &String| {
            let (_, rest) = one.split_once(' ').unwrap();
            let asks = rest.split_once(", and ").unwrap().1;
            format!("{} {asks}", rest.split(' ').next().unwrap())
        };
        found.iter().map(short).collect::<Vec<_>>()
    };
    let none = "no condition here asks for that.";
    for code in [
        "use serde::Serialize;",
        "use ::serde::{Serialize, de::Error};",
        "extern crate serde;",
        "pub use serde;",
        "#[derive(Clone, serde::Serialize)]\nstruct A;",
        "fn a() { serde::a(); }",
        "fn a<T: serde::Serialize>(_: T) {}",
        "#[serde::attribute]\nfn a() {}",
        "#[cfg(unix)]\nuse serde::Serialize;",
        "#[cfg(not(test))]\nuse serde::Serialize;",
        "#[cfg_attr(unix, derive(serde::Serialize))]\nstruct A;",
        "struct A(#[cfg(unix)] pub serde::B);",
        "use serde::*;",
        "use serde::serde;",
        "fn a() { serde::A::<u8>::b(); }",
        "fn a() { println!(\"{}\", b(serde::c())); }",
        "fn a() { std::println!(\"{}\", serde::c()); }",
        "fn a() { debug_assert!(vec![serde::b()].is_empty()); }",
        // These leave the code as it is.
        "#[rustfmt::skip]\nfn a() { serde::b(); }",
        "#[clippy::msrv = \"1.9\"]\nfn a() { serde::b(); }",
        "#[diagnostic::do_not_recommend]\nimpl A for B {\n  const C: D = serde::e();\n}",
    ] {
        let line = code
            .lines()
            .position(|line| line.contains("serde"))
            .unwrap();
        assert_eq!(
            run(code, &[]),
            [format!("src/lib.rs:{} {none}", line + 1)],
            "{code}"
        );
    }
    // With the feature or without a build there is nothing to say.
    for code in [
        "#[cfg(feature = \"json\")]\nuse serde::Serialize;",
        "#![cfg(feature = \"json\")]\nuse serde::Serialize;",
        "#[cfg(feature = \"json\")]\nmod a {\n  use serde::Serialize;\n}",
        "#[cfg(all(unix, feature = \"json\"))]\nuse serde::Serialize;",
        "#[cfg(not(not(feature = \"json\")))]\nuse serde::Serialize;",
        "#[cfg_attr(feature = \"json\", derive(serde::Serialize))]\nstruct A;",
        "struct A(#[cfg(feature = \"json\")] pub serde::B);",
        "fn a() {\n  #[cfg(feature = \"json\")]\n  serde::a();\n}",
        "fn a() {\n  match 1 {\n    #[cfg(feature = \"json\")]\n    1 => serde::a(),\n    _ => {}\n  }\n}",
        "#[cfg(test)]\nmod tests {\n  use serde::Serialize;\n}",
        "#[test]\nfn a() { serde::a(); }",
        "#[cfg(not(feature = \"json\"))]\ncompile_error!(\"\");\nuse serde::Serialize;",
        "mod serde {\n  pub fn a() {}\n}\nfn a() { serde::a(); }",
        "use crate::x as serde;\nfn a() { serde::a(); }",
        "macro_rules! a { () => { serde::a(); } }",
        "/// `serde::a`\nfn a() { let serde = 1; let _ = \"serde::a\"; }",
        "#[derive(serde::Serialize)]\n#[cfg(feature = \"json\")]\nstruct A;",
        "fn a() { B { #[cfg(feature = \"json\")] c: serde::d(), e: 1 }; }",
        "#[cfg(feature = \"json\")]\nmod a {\n  #[cfg(unix)]\n  use serde::Serialize;\n}",
        // Nobody knows what these make of the code.
        "#[b]\nfn a() { serde::c(); }",
        "#[b]\nimpl A {\n  const C: D = serde::e();\n}",
        "#[b]\nmod a {\n  use serde::c;\n}",
        "#[b]\ntrait A {\n  const C: D = serde::e();\n}",
        "fn a() { assert!(b!(serde::c())); }",
        // Another thing with the same name.
        "fn a<T: A>() { <T as A>::serde(); }",
        "#[derive(serde)]\nstruct A;",
        "#[derive(crate::serde::A)]\nstruct B;",
    ] {
        assert!(run(code, &[]).is_empty(), "{code}");
    }
    let script = "fn main() { println!(\"cargo:rustc-cfg=feature=\\\"json\\\"\"); }";
    assert!(run("use serde::a;", &[("build.rs", script)]).is_empty());
    let dashed = SERDE.replace("serde", "serde-cbor");
    let found = check(&[(MANIFEST, &dashed), ("src/lib.rs", "use serde_cbor::a;")]);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains(":1 serde-cbor is only there with the feature"));
    // One finding for each condition, and only for what it really asks for.
    let code = "#[cfg(feature = \"json\")]\nuse serde::a;\n#[cfg(feature = \"std\")]\nfn a() { serde::a; }\n#[cfg(feature = \"std\")]\nfn b() { serde::b(); }\nuse serde::c;\nuse serde::d;\n";
    let std = "the conditions here only name std.";
    assert_eq!(
        run(code, &[]),
        [
            format!("src/lib.rs:4 {std}"),
            format!("src/lib.rs:7 {none}")
        ]
    );
    for when in ["not(feature = \"json\")", "any(unix, feature = \"json\")"] {
        let code = format!("#[cfg({when})]\nuse serde::Serialize;");
        let also = "src/lib.rs:2 the conditions here also hold without that.";
        assert_eq!(run(&code, &[]), [also], "{when}");
    }
    // The condition can be in the file with the module.
    let part = "use serde::Serialize;";
    let gated = "#[cfg(feature = \"json\")]\nmod part;";
    assert!(run(gated, &[("src/part.rs", part)]).is_empty());
    assert_eq!(
        run("mod part;", &[("src/part.rs", part)]),
        [format!("src/part.rs:1 {none}")]
    );
    let two = "#[cfg(feature = \"json\")]\nmod part;\n#[path = \"part.rs\"]\nmod again;";
    assert_eq!(
        run(two, &[("src/part.rs", part)]),
        [format!("src/part.rs:1 {none}")]
    );
}

#[test]
fn a_condition_counts_where_the_grammar_reads_none() {
    let run = |code: &str| check(&[(MANIFEST, SERDE), ("src/lib.rs", code)]);
    for place in [
        "fn a() { let b = #[cfg(X)] serde::a(); }",
        "fn a() { let b = #[cfg(X)] /* c */ serde::a(1).b(serde::c()); }",
        "fn a() { let b = (1, #[cfg(X)] serde::a()); }",
        "fn a() { let b = (1, #[cfg(X)] (2, #[c] serde::a())); }",
        "fn a() { match b { _ => #[cfg(X)] serde::a() } }",
        "fn a(#[cfg(X)] #[b] c: serde::A) {}",
        "fn a(#[b] #[cfg(X)] c: serde::A, d: u8) {}",
        "fn a() { let B { #[cfg(X)] c: serde::A { .. }, d } = e; }",
        "type A = fn(#[cfg(X)] serde::A, #[b] u8);",
        // syn gives back what comes last first.
        "impl A for fn(#[cfg(X)] serde::B) where C<fn(#[cfg(unix)] u8)>: D {}",
        // The grammar reads these, but not the rest of the file.
        "const A: u8 = #[b] c; fn a() { #[cfg(X)] serde::a(); }",
        "const A: u8 = #[b] c; fn a() { #[cfg(X)] d[1] = serde::a(); }",
        "const A: u8 = #[b] c; fn a() { b(1, #[cfg(X)] serde::a()); }",
    ] {
        let with = |feature: &str| run(&place.replace('X', &format!("feature = \"{feature}\"")));
        assert!(with("json").is_empty(), "{place}");
        let found = with("std");
        assert_eq!(found.len(), 1, "{place}: {found:?}");
        assert!(found[0].ends_with("the conditions here only name std."));
    }
    // It ends with the code that it is on.
    let json = "#[cfg(feature = \"json\")]";
    for code in [
        format!("fn a() {{ let b = ({json} serde::a(), serde::b()); }}"),
        format!("fn a() {{ let b = (serde::a(), {json} serde::b()); }}"),
        format!("fn a({json} #[b] c: u8, d: serde::A) {{}}"),
        format!("fn a() {{ let b = {json} c; }} use serde::d;"),
        format!("const A: u8 = #[b] c; fn a() {{ {json} d[1] = 2; serde::e(); }}"),
    ] {
        assert_eq!(run(&code).len(), 1, "{code}");
    }
    let code =
        "fn a() {\n  let b = (\n    1,\n    #[c]\n    #[cfg(feature = \"no\")]\n    d,\n  );\n}";
    let found = run(code);
    assert_eq!(found.len(), 1);
    assert!(found[0].starts_with("cargo.undeclared-feature src/lib.rs:5 "));
}

#[test]
fn all_other_code_counts_where_the_grammar_reads_none() {
    let gap = "const A: u8 = #[b] c;";
    for code in [
        "fn a() { let b = #[allow(unused)] serde::a(); }",
        "fn a() { let b = #[cfg_attr(unix, allow(unused))] serde::a(); }",
        "fn a<T>() where (serde::A, T): Copy {}",
        "struct A<T>(T) where T: serde::B;",
        "fn a() { for b in 0..[1, 2][serde::c()] {} }",
        "fn a() { let b = serde::c() as D <= e; }",
    ] {
        let found = check(&[(MANIFEST, SERDE), ("src/lib.rs", &format!("{gap} {code}"))]);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
    }
    let told =
        "fn a() {\n  let b = (\n    1,\n    /// SAFETY: checked.\n    unsafe { c() },\n  );\n}";
    assert!(lines(UNSAFE, &format!("{gap}\n{told}")).is_empty());
    let other = told.replace("SAFETY: checked", "Fast");
    assert_eq!(lines(UNSAFE, &format!("{gap}\n{other}")), [6]);
}

#[test]
fn a_file_can_be_part_of_more_than_one_package() {
    let part = "#[cfg(feature = \"extra\")]\nfn a() {}\n";
    let run = |a: &str, b: &str| {
        check(&[
            ("a/Cargo.toml", a),
            ("a/src/lib.rs", "mod part;"),
            ("a/src/part.rs", part),
            ("b/Cargo.toml", b),
            (
                "b/src/lib.rs",
                "#[path = \"../../a/src/part.rs\"]\nmod part;",
            ),
        ])
    };
    let without = "[package]\nname = \"a\"\n";
    let with = "[package]\nname = \"a\"\n[features]\nextra = []\n";
    let found = run(without, without);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains(" a/Cargo.toml declares no feature extra"));
    for (a, b) in [(with, without), (without, with), (with, with)] {
        assert!(run(a, b).is_empty());
    }
}

#[test]
fn only_builds_that_can_exist_need_a_condition() {
    let many: String = (0..13).map(|at| format!("f{at} = []\n")).collect();
    let manifest = format!(
        r#"
[package]
name = "a"
[features]
std = ["alloc"]
alloc = []
json = ["dep:serde", "_text"]
yaml = ["dep:serde", "_text"]
lines = ["_lines"]
_text = []
_lines = []
{many}
[dependencies]
serde = {{ version = "1", optional = true }}
"#
    );
    let run = |more: &str, code: &str| {
        let code = format!("{more}\n{code}");
        check(&[(MANIFEST, &manifest), ("src/lib.rs", &code)]).len()
    };
    let all = |count: usize| {
        let names = (0..count).map(|at| format!("feature = \"f{at}\""));
        format!("all({})", names.collect::<Vec<_>>().join(", "))
    };
    for (when, count) in [
        // One feature turns the other one on, but not the other way round.
        ("all(feature = \"std\", not(feature = \"alloc\"))", 0),
        ("all(feature = \"alloc\", not(feature = \"std\"))", 1),
        // Only others turn on what begins with a line.
        ("feature = \"_text\"", 0),
        ("feature = \"_lines\"", 1),
        ("any(feature = \"alloc\", unix)", 1),
        ("windows", 1),
        ("target_os = \"linux\"", 1),
        ("not(miri)", 1),
        ("miri", 0),
        // A build script can turn this on.
        ("has_serde", 0),
        ("not(has_none)", 0),
        // There is an end to the names that anybody tries.
        (&all(12), 1),
        (&all(13), 0),
    ] {
        let code = format!("#[cfg({when})]\nuse serde::A;");
        assert_eq!(run("", &code), count, "{when}");
    }
    let stop = |when: &str| format!("#[cfg({when})]\ncompile_error!(\"\");");
    let gone = stop("feature = \"std\"");
    let std = "#[cfg(feature = \"std\")]\nuse serde::A;";
    assert_eq!((run("", std), run(&gone, std)), (1, 0));
    let without = stop("not(any(feature = \"json\", feature = \"yaml\"))");
    assert_eq!(run(&without, "use serde::A;"), 0);
    // Other systems can still do without it.
    let system = format!("#[cfg(unix)]\nmod a {{\n{without}\n}}");
    assert_eq!(run(&system, "use serde::A;"), 1);
    // Nobody knows which builds have this one.
    let macros = format!("#[b]\nmod a {{\n{without}\n}}");
    assert_eq!(run(&macros, "use serde::A;"), 0);
    // Other errors do not matter here, however many there are.
    assert_eq!(run(&stop(&all(13)), "use serde::A;"), 1);
}

#[test]
fn a_script_can_refuse_a_build_because_of_its_features() {
    let manifest = "[package]\nname = \"a\"\n[features]\nb = [\"dep:serde\"]\n[dependencies]\nserde = { version = \"1\", optional = true }";
    let run = |name: &str, body: &str| {
        let script = format!("fn main() {{ {body} }}");
        let code = "#[cfg(not(feature = \"c\"))]\nuse serde::Serialize;";
        let files = [(MANIFEST, manifest), ("src/lib.rs", code), (name, &script)];
        let found = check(&files);
        // No build has a feature that nobody declares.
        let undeclared = "cargo.undeclared-feature src/lib.rs:1";
        assert!(
            found.iter().any(|one| one.starts_with(undeclared)),
            "{body}"
        );
        let rule = "cargo.ungated-dependency";
        let found = found.iter().filter(|one| one.starts_with(rule));
        found.count()
    };
    for body in [
        "if !cfg!(feature = \"b\") { panic!(\"Choose the feature b or c.\") }",
        "assert!(cfg!(feature = \"b\"), \"choose one\");",
        "assert!(std::env::var(\"CARGO_FEATURE_B\").is_ok());",
        "assert_eq!(count, 1, \"Features exclude each other\");",
        "assert_ne!(count, 0, \"choose a feature\");",
        "anyhow::bail!(\"this needs a feature\");",
        "#[cfg(not(feature = \"b\"))] compile_error!(\"choose one\");",
    ] {
        assert_eq!(run("build.rs", body), 0, "{body}");
        // Other code can only refuse a build where `compile_error` says so.
        assert_eq!(run("src/main.rs", body), 1, "{body}");
    }
    for body in [
        "if cfg!(feature = \"b\") { b() } else { std::process::exit(1) }",
        "if !path.exists() { panic!(\"There is no compiler.\") }",
        "println!(\"cargo:warning=the feature b is off\");",
    ] {
        assert_eq!(run("build.rs", body), 1, "{body}");
    }
}

#[test]
fn a_target_can_ask_for_the_features_of_a_dependency() {
    let files = |more: &str| {
        let manifest = format!("{SERDE}\n{more}");
        let found = check(&[(MANIFEST, &manifest), ("src/main.rs", "use serde::a;")]);
        found.len()
    };
    assert_eq!(files(""), 1);
    let bin = "[[bin]]\nname = \"a\"\npath = \"src/main.rs\"\n";
    assert_eq!(files(bin), 1);
    assert_eq!(files(&format!("{bin}required-features = [\"json\"]")), 0);
    assert_eq!(files(&format!("{bin}required-features = [\"std\"]")), 1);
    let named = "[[bin]]\nname = \"b\"\nrequired-features = [\"json\"]\n";
    assert_eq!(files(named), 0);
    for file in ["src/bin/b.rs", "src/bin/b/main.rs"] {
        let manifest = format!("{SERDE}\n{named}");
        let main = (file, "use serde::a;");
        assert!(check(&[(MANIFEST, &manifest), main]).is_empty(), "{file}");
        assert_eq!(check(&[(MANIFEST, SERDE), main]).len(), 1, "{file}");
    }
    // Only tests need it.
    let tests = [
        (MANIFEST, SERDE),
        ("tests/a.rs", "use serde::a;"),
        ("examples/a.rs", "use serde::a;"),
    ];
    assert!(check(&tests).is_empty());
}

#[test]
fn features_that_turn_each_other_on_are_followed() {
    let manifest = r#"
[package]
name = "a"
[features]
full = ["net"]
net = ["_net", "tls?/fast"]
_net = ["dep:socket"]
tls = ["dep:tls", "net"]
other = []
[dependencies]
socket = { version = "1", optional = true }
tls = { version = "1", optional = true }
"#;
    let run = |code: &str| check(&[(MANIFEST, manifest), ("src/lib.rs", code)]);
    for gate in ["net", "full", "_net", "tls"] {
        let code = format!("#[cfg(feature = \"{gate}\")]\nuse socket::a;");
        assert!(run(&code).is_empty(), "{gate}");
    }
    let found = run("#[cfg(feature = \"other\")]\nuse socket::a;");
    assert_eq!(
        found,
        [
            "cargo.ungated-dependency src/lib.rs:2 socket is only there with the feature _net or another one, and the conditions here only name other."
        ]
    );
    // "tls?/fast" does not turn it on.
    assert_eq!(run("#[cfg(feature = \"net\")]\nuse tls::a;").len(), 1);
    assert!(run("#[cfg(any(feature = \"tls\", feature = \"none\"))]\nuse tls::a;").len() == 1);
}

/// `app` uses `core`, which has parts for some features only.
fn workspace<'a>(app: &'a str, main: &'a str, core: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        (
            MANIFEST,
            "[workspace]\nmembers = [\"app\", \"core\"]\n[workspace.dependencies]\nshared = { path = \"core\", features = [\"net\"] }\n",
        ),
        ("app/Cargo.toml", app),
        ("app/src/main.rs", main),
        (
            "core/Cargo.toml",
            "[package]\nname = \"core-parts\"\n[features]\ndefault = [\"std\"]\nstd = []\njson = []\nnet = [\"json\"]\n",
        ),
        ("core/src/lib.rs", core),
        (
            "core/src/json.rs",
            "pub fn read() {}\n#[cfg(feature = \"net\")]\npub fn send() {}\n",
        ),
    ]
}

const CORE: &str = r#"
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "std")]
pub mod files {}
#[cfg(any(feature = "net", feature = "json"))]
pub struct Page;
#[cfg(not(feature = "json"))]
pub struct Plain;
#[cfg(test)]
pub struct Fake;
pub struct Always;
"#;

#[test]
fn a_package_has_to_turn_on_what_it_uses_of_another_one() {
    let depends =
        |on: &str| format!("[package]\nname = \"app\"\n[dependencies]\ncore-parts = {on}\n");
    let run = |on: &str, main: &str| {
        let app = depends(on);
        check(&workspace(&app, main, CORE))
    };
    let plain = "{ path = \"../core\" }";
    let says = |path: &str, feature: &str| {
        format!(
            "cargo.missing-feature app/src/main.rs:1 {path} is only there with the feature {feature} of core, which only other packages can turn on."
        )
    };
    let json = "use core_parts::json::read;";
    assert_eq!(run(plain, json), [says("core_parts::json", "json")]);
    let page = run(plain, "fn main() { core_parts::Page; }");
    assert_eq!(page, [says("core_parts::Page", "json or net")]);
    let with = "{ path = \"../core\", features = [\"json\"] }";
    assert!(run(with, json).is_empty());
    assert_eq!(
        run(with, "use core_parts::json::send;"),
        [says("core_parts::json::send", "net")]
    );
    let all = "{ path = \"../core\", features = [\"net\"] }";
    assert!(run(all, "use core_parts::json::{read, send};").is_empty());
    // The default features are on unless somebody turns them off.
    let files = "use core_parts::files;";
    assert!(run(plain, files).is_empty());
    let bare = "{ path = \"../core\", default-features = false }";
    assert_eq!(run(bare, files), [says("core_parts::files", "std")]);
    // No package at all can turn on what does not exist.
    let gone = CORE.replace("\"std\"", "\"files\"");
    let mut projects = workspace("", files, &gone);
    let app = depends(plain);
    projects[1].1 = &app;
    let found = check(&projects);
    let nobody = "files of core, which its own manifest does not declare.";
    assert!(found.iter().any(|one| one.ends_with(nobody)), "{found:?}");
    assert_eq!(found.len(), 2);
    // Without a doubt there, or gone for another reason.
    for main in [
        "use core_parts::Always;",
        "use core_parts::Plain;",
        "use core_parts::Fake;",
        "use core_parts::Unknown;",
        "use other::json::read;",
        "mod core_parts;\nuse core_parts::json::read;",
    ] {
        assert!(run(plain, main).is_empty(), "{main}");
    }
}

#[test]
fn a_name_is_looked_up_in_its_module() {
    let app = "[package]\nname = \"app\"\n[dependencies]\ncore-parts = { path = \"../core\" }\n";
    let gate = "#[cfg(feature = \"json\")]";
    // Each has "GATE" in front of what only a feature brings.
    for (core, file, main, path) in [
        ("pub mod a { GATE pub fn b() {} }", "", "a::b", "a::b"),
        (
            "pub mod a { pub mod b { GATE pub fn c() {} } }",
            "",
            "a::b::c",
            "a::b::c",
        ),
        (
            "GATE pub mod a { pub mod b { pub fn c() {} } }",
            "",
            "a::b::c",
            "a",
        ),
        // Another module has the same name for it.
        (
            "pub mod a { pub fn c() {} pub mod b { GATE pub fn c() {} } } pub mod b {}",
            "",
            "a::b::c",
            "a::b::c",
        ),
        (
            "#[cfg(feature = \"std\")] pub mod a { GATE pub fn b() {} }\n#[cfg(not(feature = \"std\"))] pub mod a { pub fn b() {} }",
            "",
            "a::b",
            "a::b",
        ),
        ("pub mod a { GATE pub mod b; }", "", "a::b::c", "a::b"),
        (
            "pub mod a { pub mod b; } pub mod c { pub mod b; }",
            "GATE pub fn c() {}",
            "a::b::c",
            "a::b::c",
        ),
        (
            "pub mod r#a { pub mod r#b; }",
            "GATE pub fn c() {}",
            "r#a::b::r#c",
            "a::b::c",
        ),
        (
            "pub mod a_name_with_many_words { GATE pub fn b() {} }",
            "",
            "a_name_with_many_words::b",
            "a_name_with_many_words::b",
        ),
        (
            "pub mod a { #![cfg(feature = \"json\")] #[cfg(unix)] pub fn b() {} }",
            "",
            "a::b",
            "a::b",
        ),
        (
            "#[cfg(any(miri, feature = \"json\"))] pub mod a;",
            "",
            "a",
            "a",
        ),
        ("GATE pub use other::A;", "", "A", "A"),
        (
            "GATE pub use other::{B, c::{self as d, E as A}};",
            "",
            "A",
            "A",
        ),
        (
            "GATE pub use other::{B, c::{self as d, E as A}};",
            "",
            "d::A",
            "d",
        ),
        ("GATE pub use serde;", "", "serde::A", "serde"),
        ("GATE pub mod a;", "", "{Always, a::b}", "a"),
        ("GATE pub mod a;", "", "{Always, b::{self, *}, a as c}", "a"),
        (
            "#[cfg(all(feature = \"std\", feature = \"json\"))] pub mod a;",
            "",
            "a",
            "a",
        ),
    ] {
        let core = core.replace("GATE", gate);
        let file = file.replace("GATE", gate);
        let main = format!("use core_parts::{main};");
        let mut files = workspace(app, &main, &core);
        files.push(("core/src/a/b.rs", &file));
        let found = check(&files);
        assert_eq!(found.len(), 1, "{core} {main}: {found:?}");
        let says =
            "is only there with the feature json of core, which only other packages can turn on.";
        let says = format!("cargo.missing-feature app/src/main.rs:1 core_parts::{path} {says}");
        assert_eq!(found[0], says, "{core} {main}");
    }
}

#[test]
fn another_way_to_a_name_or_a_feature_keeps_the_rule_silent() {
    let json = "use core_parts::json::read;";
    let plain = "[package]\nname = \"app\"\n[dependencies]\ncore-parts = { path = \"../core\" }\n";
    assert_eq!(check(&workspace(plain, json, CORE)).len(), 1);
    let doubled = "\n#[cfg(not(feature = \"json\"))]\npub mod json {\n  pub fn read() {}\n}\n";
    for more in [doubled, "pub use other::*;", "make! {}", "make!();"] {
        let core = format!("{CORE}{more}");
        assert!(check(&workspace(plain, json, &core)).is_empty(), "{more}");
    }
    for more in [
        // Its own feature or a test can turn it on.
        "[features]\njson = [\"core-parts/json\"]\n",
        "[dev-dependencies]\ncore-parts = { path = \"../core\", features = [\"json\"] }\n",
        "[target.'cfg(unix)'.dependencies]\ncore-parts = { path = \"../core\", features = [\"net\"] }\n",
    ] {
        let app = format!("{plain}{more}");
        assert!(check(&workspace(&app, json, CORE)).is_empty(), "{more}");
    }
    // The workspace says what the package leaves out.
    let shared = "[package]\nname = \"app\"\n[dependencies]\nshared.workspace = true\n";
    let main = "use shared::json::read;";
    let mut files = workspace(shared, main, CORE);
    assert!(check(&files).is_empty());
    files[0].1 = "[workspace]\n[workspace.dependencies]\nshared = { path = \"core\" }\n";
    assert_eq!(check(&files).len(), 1);
    // A package between the two turns it on.
    let app = format!("{plain}middle = {{ path = \"../middle\" }}\n");
    let mut files = workspace(&app, json, CORE);
    let middle = "[package]\nname = \"middle\"\n[dependencies]\ncore-parts = { path = \"../core\", features = [\"json\"] }\n";
    files.push(("middle/Cargo.toml", middle));
    assert!(check(&files).is_empty());
    // One that has nothing to do with the program does not help it.
    files[1].1 = plain;
    assert_eq!(check(&files).len(), 1);
    // A script can turn it on, and a program can have its own conditions.
    let script = "fn main() { println!(\"cargo:rustc-cfg=feature=\\\"json\\\"\"); }";
    let mut files = workspace(plain, json, CORE);
    files.push(("core/build.rs", script));
    assert!(check(&files).is_empty());
    // One that refuses a build turns on nothing.
    let refuses = "fn main() { panic!(\"Choose a feature.\"); }";
    for name in ["app/build.rs", "core/build.rs"] {
        let mut files = workspace(plain, json, CORE);
        files.push((name, refuses));
        assert_eq!(check(&files).len(), 1, "{name}");
    }
    let mut files = workspace(plain, "use core_parts::a::b;", "pub mod a;");
    files.extend([
        ("core/src/a.rs", "#[cfg(feature = \"std\")]\npub fn b() {}"),
        (
            "core/src/bin/c.rs",
            "#[cfg(feature = \"json\")]\n#[path = \"../a.rs\"]\nmod a;",
        ),
    ]);
    assert!(check(&files).is_empty());
}

#[test]
fn a_library_is_known_by_the_name_that_the_code_uses() {
    let run = |library: &str, on: &str, main: &str| {
        let app = format!("[package]\nname = \"app\"\n[dependencies]\n{on}\n");
        let mut files = workspace(&app, main, CORE);
        let core = format!("{}[lib]\n{library}\n", files[3].1);
        files[3].1 = &core;
        check(&files).len()
    };
    let plain = "core-parts = { path = \"../core\" }";
    let renamed = "short = { path = \"../core\", package = \"core-parts\" }";
    let named = "name = \"parts\"";
    let use_of = |name: &str| format!("use {name}::json::read;");
    assert_eq!(run("", plain, &use_of("core_parts")), 1);
    assert_eq!(run(named, plain, &use_of("parts")), 1);
    assert_eq!(run(named, plain, &use_of("core_parts")), 0);
    assert_eq!(run(named, renamed, &use_of("short")), 1);
    assert_eq!(run(named, renamed, &use_of("parts")), 0);
}

/// The program "app" with a library "core" and one more package.
struct Project {
    root: String,
    app: String,
    core: &'static str,
    more: String,
    files: Vec<(&'static str, &'static str)>,
}

impl Project {
    /// The program asks for `on` and the root says `resolver`.
    fn new(resolver: &str, on: &str) -> Self {
        Self {
            root: format!("[workspace]\nresolver = \"{resolver}\"\n"),
            app: format!("[package]\nname = \"app\"\n[dependencies]\ncore-parts = {on}\n"),
            core: CORE,
            more: "[package]\nname = \"more\"\n".into(),
            files: vec![("app/src/main.rs", "use core_parts::json::read;")],
        }
    }

    fn files(&self) -> Vec<(&str, &str)> {
        let mut files = workspace(&self.app, "", self.core);
        files[0].1 = &self.root;
        files.remove(2);
        files.extend([
            ("more/Cargo.toml", self.more.as_str()),
            ("more/src/lib.rs", ""),
        ]);
        files.extend(&self.files);
        files
    }

    /// What is said about each file, as "file:line who".
    fn said(&self) -> Vec<String> {
        let short = |one: &String| {
            let rest = one.strip_prefix("cargo.missing-feature ").unwrap();
            let place = rest.split(' ').next().unwrap();
            let who = rest.rsplit_once("which ").unwrap().1;
            format!("{place} {who}")
        };
        check(&self.files()).iter().map(short).collect()
    }
}

const PLAIN: &str = "{ path = \"../core\" }";
const JSON: &str = "{ path = \"../core\", features = [\"json\"] }";

#[test]
fn tests_and_build_scripts_have_features_of_their_own() {
    let others = "app/src/main.rs:1 only other packages can turn on.";
    let tests = "app/src/main.rs:1 only the tests of this package turn on.";
    let script = "app/build.rs:1 no build dependency here turns on.";
    let code = "use core_parts::json::read;";
    let run = |resolver: &str, on: &str, more: &str, files: &[(&'static str, &'static str)]| {
        let mut project = Project::new(resolver, on);
        project.app += more;
        project.files.extend(files);
        project.said()
    };
    let dev = format!("[dev-dependencies]\ncore-parts = {JSON}\n");
    let build = format!("[build-dependencies]\ncore-parts = {JSON}\n");
    let bare = format!("[build-dependencies]\ncore-parts = {PLAIN}\n");
    assert_eq!(run("2", PLAIN, "", &[]), [others]);
    // What only the tests ask for does not help the program.
    assert_eq!(run("2", PLAIN, &dev, &[]), [tests]);
    assert!(run("1", PLAIN, &dev, &[]).is_empty());
    assert_eq!(run("2", PLAIN, &build, &[]), [others]);
    assert!(run("1", PLAIN, &build, &[]).is_empty());
    // And what the program asks for does not help the script.
    let files = [("app/build.rs", code)];
    assert!(run("2", JSON, &build, &files).is_empty());
    assert_eq!(run("2", JSON, &bare, &files), [script]);
    assert!(run("1", JSON, &bare, &files).is_empty());
    // The tests have both.
    let files = [
        ("app/tests/a.rs", code),
        (
            "app/src/lib.rs",
            "#[cfg(test)]\nmod a {\n  use core_parts::json::read;\n}",
        ),
    ];
    assert_eq!(run("2", PLAIN, &dev, &files), [tests]);
    let all = run("2", PLAIN, "", &files);
    assert_eq!(all.len(), 3, "{all:?}");
    // Nobody knows which builds have what a macro writes.
    let mut project = Project::new("2", PLAIN);
    project.app += &dev;
    let call = "fn a() { core_parts::json::read(); }";
    project.files = vec![("app/src/main.rs", call)];
    assert_eq!(project.said(), [tests]);
    let odd = format!("#[b]\n{call}");
    project.files = vec![("app/src/main.rs", odd.leak())];
    assert!(project.said().is_empty());
    // The edition of a package decides if nobody says more.
    for (edition, expected) in [("2018", 0), ("2021", 1), ("2024", 1)] {
        let mut project = Project::new("2", PLAIN);
        project.root =
            format!("[workspace]\n[package]\nname = \"root\"\nedition = \"{edition}\"\n");
        project.app += &dev;
        assert_eq!(project.said().len(), expected, "{edition}");
        let shared = "[workspace.package]\nedition = \"EDITION\"\n[workspace]\n[package]\nname = \"root\"\nedition.workspace = true\n";
        project.root = shared.replace("EDITION", edition);
        assert_eq!(
            project.said().len(),
            expected,
            "{edition} from the workspace"
        );
        // The package at the root can say more.
        for (resolver, expected) in [("1", 0), ("2", 1), ("3", 1)] {
            project.root = format!(
                "[workspace]\n[package]\nname = \"root\"\nedition = \"{edition}\"\nresolver = \"{resolver}\"\n"
            );
            assert_eq!(project.said().len(), expected, "{edition} and {resolver}");
        }
        // One that the workspace leaves out decides for itself.
        project.root = "[workspace]\nresolver = \"2\"\nexclude = [\"app\"]\n".into();
        project.app = project
            .app
            .replacen('\n', &format!("\nedition = \"{edition}\"\n"), 1);
        assert_eq!(project.said().len(), expected, "{edition} alone");
    }
}

#[test]
fn code_without_the_dependency_has_another_problem() {
    let code = "use core_parts::json::read;";
    let run = |table: &str, file: &'static str| {
        let one = |resolver: &str| {
            let mut project = Project::new(resolver, PLAIN);
            // Another name in front of it.
            let first = "[dependencies]\nzeta = { path = \"../more\", package = \"more\" }\n";
            project.app =
                format!("[package]\nname = \"app\"\n{first}[{table}]\ncore-parts = {PLAIN}\n");
            project.app = project.app.replacen("[dependencies]\ncore", "core", 1);
            project.files = vec![(file, code)];
            project.said().len()
        };
        let (old, new) = (one("1"), one("2"));
        assert_eq!(old, new, "{table} {file}");
        old
    };
    for (table, file, count) in [
        ("dependencies", "app/src/main.rs", 1),
        ("dependencies", "app/tests/a.rs", 1),
        ("dependencies", "app/build.rs", 0),
        ("dev-dependencies", "app/src/main.rs", 0),
        ("dev-dependencies", "app/tests/a.rs", 1),
        ("dev-dependencies", "app/build.rs", 0),
        ("build-dependencies", "app/src/main.rs", 0),
        ("build-dependencies", "app/tests/a.rs", 0),
        ("build-dependencies", "app/build.rs", 1),
    ] {
        assert_eq!(run(table, file), count, "{table} {file}");
    }
}

#[test]
fn what_runs_during_a_build_has_features_of_its_own() {
    let run = |resolver: &str, table: &str, more: &str| {
        let mut project = Project::new(resolver, PLAIN);
        project.app += &format!("[{table}]\nmore = {{ path = \"../more\" }}\n");
        project.app = project.app.replace("[dependencies]\nmore", "more");
        project.more += &format!("{more}\n[dependencies]\ncore-parts = {JSON}\n");
        project.said().len()
    };
    let compiles = "[lib]\nproc-macro = true";
    assert_eq!(run("2", "dependencies", ""), 0);
    assert_eq!(run("2", "dependencies", compiles), 1);
    assert_eq!(run("2", "build-dependencies", ""), 1);
    for more in ["", compiles] {
        for table in ["dependencies", "build-dependencies"] {
            assert_eq!(run("1", table, more), 0, "{table} {more}");
        }
    }
    // A macro is judged like any other package.
    for resolver in ["1", "2"] {
        let mut project = Project::new(resolver, PLAIN);
        project.app += compiles;
        project.files = vec![("app/src/lib.rs", "use core_parts::json::read;")];
        assert_eq!(project.said().len(), 1);
        project.app = project.app.replace(PLAIN, JSON);
        assert_eq!(project.said().len(), 0);
    }
}

#[test]
fn a_package_between_two_others_only_turns_on_what_a_build_asks_for() {
    let run = |more: &str, asks: &str| {
        let one = |resolver: &str| {
            let mut project = Project::new(resolver, PLAIN);
            project.app += &format!("more = {asks}\n");
            project.more += more;
            project.said().len()
        };
        let (old, new) = (one("1"), one("2"));
        assert_eq!(old, new, "{more} {asks}");
        old
    };
    let more = "{ path = \"../more\" }";
    let full = "{ path = \"../more\", features = [\"full\"] }";
    let needs = format!("[dependencies]\ncore-parts = {JSON}\n");
    assert_eq!(run(&needs, more), 0);
    // Its tests are no part of the program.
    let tests = needs.replace("dependencies", "dev-dependencies");
    assert_eq!(run(&tests, more), 1);
    // One of its features turns it on, and only that one.
    let feature =
        format!("[features]\nfull = [\"core-parts/json\"]\n[dependencies]\ncore-parts = {PLAIN}\n");
    assert_eq!(run(&feature, more), 1);
    assert_eq!(run(&feature, full), 0);
    let default = feature.replace("[features]", "[features]\ndefault = [\"full\"]");
    assert_eq!(run(&default, more), 0);
    let bare = "{ path = \"../more\", default-features = false }";
    assert_eq!(run(&default, bare), 1);
    // An optional one counts when a feature brings it in.
    let optional = "{ path = \"../core\", optional = true, features = [\"json\"] }";
    let optional = format!(
        "[features]\nfull = [\"dep:core-parts\"]\nweak = [\"core-parts?/net\"]\n[dependencies]\ncore-parts = {optional}\n"
    );
    assert_eq!(run(&optional, more), 1);
    assert_eq!(run(&optional, full), 0);
    let weak = "{ path = \"../more\", features = [\"weak\"] }";
    assert_eq!(run(&optional, weak), 1);
    // This only counts together with the dependency.
    let optional = optional.replace(", features = [\"json\"]", "");
    let both = "{ path = \"../more\", features = [\"full\", \"weak\"] }";
    for (asks, count) in [(full, 1), (weak, 1), (both, 0)] {
        assert_eq!(run(&optional, asks), count, "{asks}");
    }
    // Another package asks for the feature later.
    let mut project = Project::new("2", PLAIN);
    project.app += "extra = { path = \"../extra\" }\nmore = { path = \"../more\" }\n";
    project.more += &feature;
    let extra = format!("[package]\nname = \"extra\"\n[dependencies]\nmore = {full}\n");
    assert_eq!(project.said().len(), 1);
    project.files.push(("extra/Cargo.toml", extra.leak()));
    assert_eq!(project.said().len(), 0);
}

#[test]
fn a_feature_of_a_dependency_turns_on_the_one_with_its_name() {
    let run = |list: &str| {
        let app =
            "[package]\nname = \"app\"\n[dependencies]\ncore-parts = { path = \"../core\" }\n";
        let core = "#[cfg(feature = \"serde\")]\npub mod json;";
        let mut files = workspace(app, "use core_parts::json;", core);
        let manifest = format!(
            "[package]\nname = \"core-parts\"\n[features]\ndefault = [{list}]\nnet = []\n[dependencies]\nserde = {{ version = \"1\", optional = true }}\n"
        );
        files[3].1 = &manifest;
        check(&files).len()
    };
    for (list, count) in [
        ("", 1),
        ("\"serde\"", 0),
        ("\"serde/std\"", 0),
        ("\"serde?/std\"", 1),
    ] {
        assert_eq!(run(list), count, "{list}");
    }
}

#[test]
fn what_the_workspace_leaves_on_stays_on() {
    let run = |shared: &str, own: &str| {
        let mut project = Project::new("2", PLAIN);
        project.root += &format!("[workspace.dependencies]\ncore-parts = {shared}\n");
        project.app = format!("[package]\nname = \"app\"\n[dependencies]\ncore-parts = {own}\n");
        project.files = vec![("app/src/main.rs", "use core_parts::files;")];
        project.said().len()
    };
    let shared = "{ path = \"core\" }";
    let off = "{ path = \"core\", default-features = false }";
    let plain = "{ workspace = true }";
    assert_eq!(run(shared, plain), 0);
    assert_eq!(
        run(shared, "{ workspace = true, default-features = false }"),
        0
    );
    assert_eq!(run(off, plain), 1);
    assert_eq!(run(off, "{ workspace = true, default-features = true }"), 0);
    assert_eq!(run(off, "{ workspace = true, features = [\"std\"] }"), 0);
    // One that does not refer to the workspace has its own settings.
    let own = "{ path = \"../core\", default-features = false }";
    assert_eq!(run(shared, own), 1);
}

#[test]
fn a_name_with_more_than_one_meaning_keeps_the_rule_silent() {
    let run = |core: &'static str, main: &'static str| {
        let mut project = Project::new("2", PLAIN);
        project.core = core;
        project.files = vec![("app/src/main.rs", main)];
        project.said().len()
    };
    let json = "use core_parts::json;";
    let gated = "#[cfg(feature = \"json\")]\npub mod json;\n";
    assert_eq!(run(gated, json), 1);
    // A macro has its name in the root of its crate, wherever it is.
    let same = "#[cfg(feature = \"json\")]\npub mod json;\nmod a {\n  #[macro_export]\n  macro_rules! json { () => {} }\n}";
    assert_eq!(run(same, json), 0);
    let private = "#[cfg(feature = \"json\")]\npub mod json;\nmacro_rules! json { () => {} }";
    assert_eq!(run(private, json), 1);
    let only = "mod a {\n  #[cfg(feature = \"json\")]\n  #[macro_export]\n  macro_rules! page { () => {} }\n}";
    assert_eq!(run(only, "fn main() { core_parts::page!(); }"), 1);
    assert_eq!(
        run(only, "fn main() { assert_eq!(1, core_parts::page!()); }"),
        1
    );
    assert_eq!(run(only, "fn main() { other!(core_parts::page!()); }"), 0);
    // It is not in the module with the same name.
    let page = "#[cfg(feature = \"json\")]\n#[macro_export]\nmacro_rules! page { () => {} }\npub mod a { pub fn page() {} }";
    assert_eq!(run(page, "use core_parts::page;"), 1);
    assert_eq!(run(page, "use core_parts::a::page;"), 0);
    // Something else than a feature can bring it or take it away.
    for when in [
        "any(unix, feature = \"json\")",
        "all(test, feature = \"std\")",
        "not(feature = \"std\")",
    ] {
        let core: &str = format!("#[cfg({when})]\npub mod json;").leak();
        assert_eq!(run(core, json), 0, "{when}");
    }
    // Only the variant that this build has counts.
    let two = "#[cfg(feature = \"json\")]\npub mod part {\n  #[cfg(feature = \"net\")]\n  pub fn send() {}\n}\n#[cfg(not(feature = \"json\"))]\npub mod part {\n  pub fn send() {}\n}";
    assert_eq!(run(two, "use core_parts::part::send;"), 0);
    let two = "#[cfg(unix)]\npub mod part {\n  #[cfg(feature = \"net\")]\n  pub fn send() {}\n}\n#[cfg(windows)]\npub mod part {\n  pub fn send() {}\n}";
    assert_eq!(run(two, "use core_parts::part::send;"), 0);
    // These bring in no name that another crate can use.
    for quiet in [
        "compile_error!(\"\");",
        "static_assertions::const_assert!(true);",
        "assert_impl_all!(A: Send);",
        "fn a() { struct json; }",
        "fn a() { mod json {} }",
        "fn a() { use other::json; }",
        "fn a() { pub use other::*; }",
        "use std::fmt::*;",
        "pub(crate) use other::*;",
    ] {
        let core: &str = format!("{gated}{quiet}").leak();
        assert_eq!(run(core, json), 1, "{quiet}");
    }
    let foreign = "#[cfg(feature = \"json\")]\npub mod json;\nextern \"C\" { pub fn json(); }";
    assert_eq!(run(foreign, json), 0);
    let renamed = "#[cfg(feature = \"json\")]\npub mod json;\npub extern crate other as json;";
    assert_eq!(run(renamed, json), 0);
}

#[test]
fn code_that_no_ordinary_build_has_is_left_alone() {
    let run = |main: &'static str| {
        let mut project = Project::new("2", PLAIN);
        project.app += "[features]\na = []\n";
        project.files = vec![("app/src/main.rs", main)];
        project.said().len()
    };
    let code = "use core_parts::json::read;";
    for gate in [
        "unix",
        "feature = \"a\"",
        "not(loom)",
        "any(loom, unix)",
        "test",
    ] {
        assert_eq!(run(format!("#[cfg({gate})]\n{code}").leak()), 1, "{gate}");
    }
    for gate in ["loom", "all(unix, fuzzing)", "any()", "docsrs", "miri"] {
        assert_eq!(run(format!("#[cfg({gate})]\n{code}").leak()), 0, "{gate}");
    }
    // Packages from elsewhere can ask for more.
    let mut project = Project::new("2", PLAIN);
    assert_eq!(project.said().len(), 1);
    project.root += "[patch.crates-io]\ncore-parts = { path = \"core\" }\n";
    assert!(project.said().is_empty());
}

const TESTS: [&str; 7] = [
    "test",
    "tokio::test",
    "bench",
    "rstest",
    "quickcheck",
    "test_case(1)",
    "db_test",
];

const PANIC: &str = "quality.panic-on-error";
/// Functions with such a name say that something can go wrong.
const WARNING: [&str; 4] = ["best_effort", "ignoring_all", "or_panic", "or_unwrap"];

#[test]
fn a_failure_from_outside_should_not_end_the_program() {
    for body in [
        "std::fs::read(\"a\").unwrap()",
        "std::fs::read_to_string(\"a\").expect(\"a file\")",
        "std::process::Command::new(\"git\").arg(\"x\").output().unwrap()",
        "std::process::Command::new(\"git\").arg(\"x\").status().unwrap()",
        "std::process::Command::new(\"git\").arg(\"x\").spawn().unwrap()",
        "std::fs::OpenOptions::new().append(true).open(path).unwrap()",
        "std::fs::File::options().write(true).open(path).unwrap()",
        "child.wait_with_output().unwrap()",
        "std::env::current_dir().unwrap()",
        "std::fs::File::open(path).unwrap_or_else(|e| panic!(\"{e}\"))",
        "std::fs::File::open(path).unwrap_or_else(|_| { panic!(\"no\") })",
        "std::fs::File::open(path).unwrap_or_else(|_| { panic!(\"no\"); })",
        "match std::fs::read(path) { Ok(a) => a, Err(e) => panic!(\"{e}\") }",
        "serde_json::from_str(&text).unwrap()",
        "(std::fs::read(path)).map_err(|e| e.kind()).unwrap()",
        "std::fs::read(path).context(\"no file\").unwrap()",
        "std::fs::read(path).with_context(|| a).unwrap()",
        "tokio::fs::read(path).await.unwrap()",
        "if a { std::fs::read(path).unwrap() } else { b }",
        "a.iter().map(|x| std::fs::read(x).unwrap())",
    ] {
        for gives in ["Result<A, B>", "io::Result<A>", "A"] {
            let code = format!("pub fn a() -> {gives} {{\n  {body}\n}}");
            assert_eq!(lines(PANIC, &code), [2], "{code}");
        }
    }
    let code = "use std::fs::{self, File};\nuse serde_json as json;\nfn a() -> Result<(), ()> {\n  fs::read(p).unwrap();\n  File::create(p).unwrap();\n  json::from_slice(b).unwrap();\n  fs::write(p, b)\n    .unwrap();\n}";
    assert_eq!(lines(PANIC, code), [4, 5, 6, 8]);
    let code = "use serde_json::{self as json, Error};\npub fn a() {\n  match json::from_str(&b) {\n    Ok(c) => c,\n    Err(d) => panic!(),\n  }\n}";
    assert_eq!(lines(PANIC, code), [5]);
    for (kind, names) in [
        ("fs", "read read_to_string read_dir read_link metadata"),
        ("fs", "symlink_metadata canonicalize write copy rename"),
        ("fs", "hard_link set_permissions create_dir create_dir_all"),
        ("fs", "remove_file remove_dir remove_dir_all"),
        ("fs::File", "open create create_new"),
        ("net::TcpListener", "bind"),
        ("net::UdpSocket", "bind"),
        ("os::unix::net::UnixListener", "bind"),
        ("net::TcpStream", "connect"),
        ("os::unix::net::UnixStream", "connect"),
    ] {
        for name in names.split(' ') {
            let code = format!("pub fn a() {{ std::{kind}::{name}(p).unwrap(); }}");
            assert_eq!(lines(PANIC, &code), [1], "{code}");
        }
    }
    for name in ["serde_json", "toml", "serde_yaml", "ron"] {
        for from in ["from_str::<A>", "from_slice", "from_reader"] {
            let code = format!("pub fn a() {{ {name}::{from}(p).unwrap(); }}");
            assert_eq!(lines(PANIC, &code), [1], "{code}");
        }
    }
}

#[test]
fn a_panic_that_somebody_wrote_counts_where_a_caller_cannot_expect_it() {
    for body in [
        "std::fs::read(path).unwrap_or_else(|e| panic!(\"{e}\"))",
        "match std::fs::read(path) { Ok(a) => a, Err(e) => panic!(\"{e}\") }",
    ] {
        for (start, found) in [
            ("pub fn a() -> A", 1),
            ("pub async unsafe fn a() -> A", 1),
            ("fn a() -> Result<A, B>", 1),
            ("fn a() -> A", 0),
            ("async fn a() -> A", 0),
            ("pub(crate) fn a() -> A", 0),
            ("pub(in crate::b) fn a() -> A", 0),
        ] {
            let code = format!("{start} {{ {body} }}");
            assert_eq!(lines(PANIC, &code).len(), found, "{code}");
        }
    }
    // Nobody decided anything here.
    let code = "fn a() -> A { std::fs::read(path).unwrap() }";
    assert_eq!(lines(PANIC, code), [1]);
    // With a condition it is about one kind of error.
    let some = "match std::fs::read(b) { Ok(c) => c, Err(d) if d.e() => panic!(), Err(_) => f }";
    assert!(lines(PANIC, &format!("pub fn a() {{ {some} }}")).is_empty());
}

#[test]
fn the_evidence_names_the_function_and_what_can_fail() {
    let run = |code: &str| {
        let found = check(&[(MANIFEST, "[package]\nname = \"a\""), ("src/lib.rs", code)]);
        assert_eq!(found.len(), 1, "{found:?}");
        let rest = found[0].split_once(' ').unwrap().1;
        rest.split_once(' ').unwrap().1.to_owned()
    };
    let read = "std::fs::read(p).unwrap()";
    assert_eq!(
        run(&format!("fn a() -> io::Result<()> {{ {read} }}")),
        "a returns a Result, but panics if fs::read fails."
    );
    let name = "b".repeat(100);
    assert_eq!(
        run(&format!("fn {name}() {{ {read} }}")),
        format!(
            "{} panics if fs::read fails, and nothing says so.",
            &name[..80]
        )
    );
    assert_eq!(
        run("fn a() { let _ = File::create(p); }"),
        "a goes on without a word if File::create fails."
    );
    assert_eq!(
        run("unsafe impl Send\n  for A<\n    B,\n  > {}"),
        "No comment says why A< B, > can be Send."
    );
}

#[test]
fn an_error_that_leaves_or_that_somebody_expects_is_fine() {
    for body in [
        "std::fs::read(\"a\")?",
        "std::fs::read(\"a\").unwrap_or_default()",
        "std::fs::read(\"a\").unwrap_or_else(|_| vec![])",
        "match std::fs::read(p) { Ok(a) => a, Err(e) => return Err(e.into()) }",
        "match std::fs::read(p) { Ok(_) => panic!(\"there\"), Err(_) => b }",
        // Nothing from outside.
        "values.first().unwrap()",
        "std::fs::read(\"a\").unwrap_or_default().first().unwrap()",
        "\"12\".parse::<u8>().unwrap()",
        "reads(\"a\").unwrap()",
        "self.fs.read(\"a\").unwrap()",
        "Door::new().open(\"a\").unwrap()",
        "OpenOptions::new().append(true).check().unwrap()",
        // The program brings the text along.
        "serde_json::from_str(\"{}\").unwrap()",
        "serde_json::from_str(r#\"{}\"#).unwrap()",
        "toml::from_str(include_str!(\"a.toml\")).unwrap()",
        "toml::from_str(DEFAULT).unwrap()",
        "toml::from_str(&DEFAULT).unwrap()",
        "toml::from_str(crate::a::DEFAULT.trim()).unwrap()",
        "let b = r#\"{}\"#;\n  serde_json::from_str(b).unwrap()",
        "let b: &str = \"{}\";\n  let c = b.trim();\n  serde_json::from_str(c).unwrap()",
        "let b = include_bytes!(\"a.toml\");\n  toml::from_str(from_utf8(b).unwrap()).unwrap()",
        "let b = include_bytes!(\"a.toml\");\n  toml::from_str(&String::from_utf8_lossy(b)).unwrap()",
        // The program wrote the text itself.
        "let b = toml::to_string(&c).unwrap();\n  toml::from_str(&b).unwrap()",
        "let b = serde_json::to_vec(&c)?;\n  serde_json::from_slice(&b).unwrap()",
        "serde_json::from_str(&serde_json::to_string(&c)?).unwrap()",
        // Somebody thought of it.
        "// The build wrote this file, so it cannot fail.\n  std::fs::read(\"a\").unwrap()",
        "std::fs::read(\"a\").unwrap() // Never fails here.",
        "std::fs::read(\"a\")\n    // It is always there.\n    .unwrap()",
        // An error does not get out of these.
        "std::thread::spawn(|| { std::fs::read(\"a\").unwrap() })",
        "async { std::fs::read(\"a\").unwrap() }",
        "static A: B = B::new(|| std::fs::read(\"a\").unwrap());",
    ] {
        let code = format!("pub fn a() -> Result<A, B> {{\n  {body}\n}}");
        assert!(lines(PANIC, &code).is_empty(), "{code}");
    }
    let read = "std::fs::read(\"a\").unwrap()";
    let long = format!("pub fn a() {{\n  b();\n  {read}\n}}");
    let panics = "/// # Panics\n/// If the file is missing.";
    let other = format!("{panics}\npub fn b() {{}}\n{long}");
    assert_eq!(lines(PANIC, &other), [6]);
    let tested = format!("#[cfg(test)]\nmod a {{ pub fn b() {{ {read} }} }}\n{long}");
    assert_eq!(lines(PANIC, &tested), [5]);
    for test in TESTS {
        let code = format!("#[{test}]\n{long}");
        assert!(lines(PANIC, &code).is_empty(), "{code}");
    }
    for name in WARNING {
        let code = format!("pub fn {name}() {{ {read} }}");
        assert!(lines(PANIC, &code).is_empty(), "{code}");
    }
    for code in [
        format!("{panics}\n{long}"),
        format!("#[track_caller]\n{long}"),
        format!("#[cfg(test)]\nmod tests {{\n  fn a() {{ {read}; }}\n}}"),
        format!("static A: B = B::new(|| {read});"),
        format!("macro_rules! a {{ () => {{ {read} }} }}"),
    ] {
        assert!(lines(PANIC, &code).is_empty(), "{code}");
    }
}

#[test]
fn a_text_from_elsewhere_can_be_wrong_whatever_its_name_is() {
    let parse = "serde_json::from_str(&b).unwrap()";
    for before in [
        "let b = read();",
        // The path of a file says nothing about its text.
        "let b = std::fs::read_to_string(\"a.json\")?;",
        "let b = \"{}\";\nlet b = read();",
        "let mut b = \"{}\".to_owned();\nfile.read_to_string(&mut b)?;",
        "let c = \"{}\";",
        "let b = name::to_string(&c);",
        "let b = toml::load(&c)?;",
    ] {
        let code = format!("pub fn a() -> Result<A, B> {{\n{before}\n{parse}\n}}");
        let line = 3 + before.matches('\n').count();
        assert_eq!(lines(PANIC, &code), [line], "{code}");
    }
    // Another function has a text of its own with this name.
    let code = format!("fn c() {{ let b = \"{{}}\"; }}\npub fn a(b: &str) {{ {parse} }}");
    assert_eq!(lines(PANIC, &code), [2]);
}

#[test]
fn a_program_may_end_itself_but_a_result_is_a_promise() {
    let manifest = "[package]\nname = \"a\"";
    let run = |name: &str, code: &str| check(&[(MANIFEST, manifest), (name, code)]).len();
    let plain = "fn main() { std::fs::read(\"a\").unwrap(); }";
    let promise = "fn a() -> Result<(), ()> { std::fs::read(\"a\").unwrap(); }";
    assert_eq!(run("src/main.rs", plain), 0);
    assert_eq!(run("src/main.rs", promise), 1);
    assert_eq!(run("src/lib.rs", plain), 1);
    for (gives, count) in [
        ("io::Result<()>", 1),
        ("LuaResult<()>", 1),
        ("fmt::Result", 0),
    ] {
        let code = plain.replacen("()", &format!("() -> {gives}"), 1);
        assert_eq!(run("src/main.rs", &code), count, "{gives}");
    }
    let dropped = "fn main() { std::fs::read(\"a\").unwrap(); let _ = std::fs::write(p, b); }";
    assert_eq!(run("src/main.rs", dropped), 1);
    assert_eq!(run("src/lib.rs", dropped), 2);
    // This is no test, and nobody knows what this file is.
    assert_eq!(run("src/bin/contest.rs", promise), 1);
    assert_eq!(check(&[("a.rs", promise)]).len(), 1);
    assert_eq!(check(&[("a.rs", plain)]).len(), 0);
    for name in [
        "build.rs",
        "tests/a.rs",
        "examples/a.rs",
        "benches/a.rs",
        "src/test_util.rs",
        "src/testing/mod.rs",
        "src/testkit/a.rs",
    ] {
        assert_eq!(run(name, promise), 0, "{name}");
    }
    // Only tests have the module.
    let mut files = vec![
        (MANIFEST, manifest),
        ("src/lib.rs", "#[cfg(test)]\nmod helper;"),
        ("src/helper.rs", promise),
        ("tests/a.rs", "#[path = \"../src/helper.rs\"]\nmod helper;"),
    ];
    assert!(check(&files).is_empty());
    // One place that is no test is enough.
    files[1].1 = "mod helper;";
    assert_eq!(check(&files).len(), 1);
    // A macro has no other way to report an error.
    for kind in ["proc-macro = true", "crate-type = [\"proc-macro\"]"] {
        let manifest = format!("{manifest}\n[lib]\n{kind}");
        assert!(check(&[(MANIFEST, &manifest), ("src/lib.rs", plain)]).is_empty());
    }
}

#[test]
fn a_build_script_has_no_other_way_to_report_an_error() {
    let plain = "pub fn a() { std::fs::read(\"a\").unwrap(); }";
    let run = |name: &str, features: &str, files: &[(&str, &str)]| {
        let manifest = format!("[package]\nname = \"{name}\"\n[features]\n{features}");
        check(&[&[(MANIFEST, manifest.as_str())], files].concat()).len()
    };
    let library = [("src/lib.rs", plain)];
    assert_eq!(run("a", "", &library), 1);
    assert_eq!(run("a-build", "", &library), 0);
    assert_eq!(run("build", "", &library), 1);
    assert_eq!(run("a-builder", "", &library), 1);
    // This is only about the end of a program. The function could return it,
    let promise = "pub fn a() -> Result<(), ()> { std::fs::read(\"a\").unwrap(); }";
    assert_eq!(run("a-build", "", &[("src/lib.rs", promise)]), 1);
    // and nobody learns of this, or why that is safe.
    let other = "pub fn a() { let _ = std::fs::write(p, b); }\nfn b() { unsafe { c() } }";
    assert_eq!(run("a-build", "", &[("src/lib.rs", other)]), 2);
    // It is the same with code behind a feature for scripts, but not any other.
    for (feature, count) in [("build", 0), ("builds", 1)] {
        let features = format!("{feature} = []");
        let gate = format!("#[cfg(feature = \"{feature}\")]\n");
        let file = [("src/lib.rs", format!("{gate}{plain}"))];
        let file = file.each_ref().map(|(name, code)| (*name, code.as_str()));
        assert_eq!(run("a", &features, &file), count, "{feature}");
        let module = [
            ("src/lib.rs", format!("{gate}pub mod b;")),
            ("src/b.rs", plain.into()),
        ];
        let module = module.each_ref().map(|(name, code)| (*name, code.as_str()));
        assert_eq!(run("a", &features, &module), count, "{feature}");
    }
}

#[test]
fn a_package_that_only_helps_with_tests_or_builds_may_panic() {
    let code = "pub fn a() { std::fs::read(\"a\").unwrap(); }";
    let run = |helper: &str, user: &str, table: &str| {
        let depends =
            format!("[package]\nname = \"user\"\n[{table}]\nb = {{ path = \"/{helper}\" }}");
        let depends = depends.replace(
            "\"/",
            &format!("\"{}", "../".repeat(user.matches('/').count())),
        );
        let (helper, user) = (format!("{helper}/"), user);
        check(&[
            (&format!("{helper}Cargo.toml"), "[package]\nname = \"b\""),
            (&format!("{helper}src/lib.rs"), code),
            (&format!("{user}Cargo.toml"), &depends),
        ])
        .len()
    };
    let (dev, normal) = ("dev-dependencies", "dependencies");
    assert_eq!(run("dev-utils", "app/", dev), 0);
    assert_eq!(run("dev-utils", "app/", normal), 1);
    // The package that uses it is a test itself.
    assert_eq!(run("dev-utils", "app/tests/", normal), 0);
    // Another product can also be good for a test.
    assert_eq!(run("client", "app/", dev), 1);
    // Every package that uses this one needs it for a script.
    assert_eq!(run("client", "app/", "build-dependencies"), 0);
    assert_eq!(run("client", "app/tests/", "build-dependencies"), 1);
    let alone = [
        ("dev-utils/Cargo.toml", "[package]\nname = \"b\""),
        ("dev-utils/src/lib.rs", code),
    ];
    assert_eq!(check(&alone).len(), 1);
    // One that needs it for its own code is enough.
    let uses = |table: &str| {
        format!("[package]\nname = \"c\"\n[{table}]\nb = {{ path = \"../dev-utils\" }}")
    };
    let [test, real] = [uses(dev), uses(normal)];
    let users = [("a/Cargo.toml", test.as_str()), ("c/Cargo.toml", &real)];
    assert_eq!(check(&[alone, users].concat()).len(), 1);
}

#[test]
fn a_project_can_be_in_a_folder() {
    let mut project = Project::new("2", PLAIN);
    project.root += "[workspace.dependencies]\ncore-parts = { path = \"core\" }\n";
    let run = |project: &Project| {
        let files = project.files();
        let names: Vec<_> = files
            .iter()
            .map(|(name, _)| format!("rust/{name}"))
            .collect();
        let below = names
            .iter()
            .zip(&files)
            .map(|(name, one)| (name.as_str(), one.1));
        let here = check(&files);
        let there = check(&below.collect::<Vec<_>>());
        let moved: Vec<_> = here
            .iter()
            .map(|one| {
                one.replace(" app/", " rust/app/")
                    .replace("of core,", "of rust/core,")
            })
            .collect();
        assert_eq!(there, moved);
        here.len()
    };
    assert_eq!(run(&project), 1);
    project.app = project.app.replace(PLAIN, "{ workspace = true }");
    assert_eq!(run(&project), 1);
    project.root += "[patch.crates-io]\nother = { path = \"core\" }\n";
    assert_eq!(run(&project), 0);
}

#[test]
fn a_write_that_fails_in_silence_is_reported() {
    let rule = "quality.dropped-error";
    for body in [
        "let _ = std::fs::write(p, b);",
        "std::fs::write(p, b).ok();",
        "if let Err(_) = std::fs::rename(p, b) {}",
        "match std::fs::write(p, b) { Ok(()) => done(), Err(_) => {} }",
        "match std::fs::write(p, b) { Ok(()) => done(), Err(_) => () }",
        "let _ = tokio::fs::copy(p, b).await;",
        "_ = std::fs::write(p, b);",
        "match std::fs::write(p, b) { Ok(()) => {} Err(e) if a => log(e), Err(_) => {} }",
        "let _ = std::fs::write(p, b); // The .gitignore of the project.",
    ] {
        let code = format!("fn a() {{\n  {body}\n}}");
        assert_eq!(lines(rule, &code), [2], "{code}");
    }
    for body in [
        "let _ = std::fs::read(p);",
        "let _ = std::fs::remove_file(p);",
        "let _ = std::fs::create_dir_all(p);",
        "let _written = std::fs::write(p, b);",
        "let done = std::fs::write(p, b).ok();",
        "std::fs::write(p, b)?;",
        "if let Err(e) = std::fs::write(p, b) { log(e); }",
        "if let Err(_) = std::fs::write(p, b) {} else { done(); }",
        "// Best effort.\n  let _ = std::fs::write(p, b);",
        "let _ = std::fs::write(p, b); // It does not matter.",
        "let _ = std::fs::write(p, b); // ignored",
        "if let Err(_) = std::fs::write(p, b) {\n    // Ignore it.\n  }",
        "match std::fs::write(p, b) { Ok(()) => {} Err(e) => log(e) }",
        "std::fs::write(p, b).unwrap();",
        "if done(std::fs::write(p, b)) {}",
        "let _ = std::fs::write(p, b).map_err(|e| log(e));",
        "std::fs::write(p, b).map_err(|e| log(e)).ok();",
        "match std::fs::write(p, b) { Err(e) if e.kind() == a => {} c => c? }",
        "a = std::fs::write(p, b);",
        "_ = std::fs::read(p);",
    ] {
        let code = format!("fn a() {{\n  {body}\n}}");
        assert!(lines(rule, &code).is_empty(), "{code}");
    }
    let dropped = "let _ = std::fs::write(p, b);";
    for name in WARNING {
        let code = format!("fn {name}() {{ {dropped} }}");
        assert!(lines(rule, &code).is_empty(), "{code}");
    }
    let code = format!("fn write_gitignore() {{ {dropped} }}");
    assert_eq!(lines(rule, &code), [1]);
    for (says, found) in [
        ("Writes the log (best-effort).", 0),
        ("Writes the log. Errors are ignored.", 0),
        ("Writes the log. Ignore a failure.", 0),
        ("Ignores hidden files.", 1),
        ("Returns an error.", 1),
        ("Writes the .gitignore, or fails.", 1),
    ] {
        let code = format!("/// {says}\nfn a() {{\n  b();\n  {dropped}\n}}");
        assert_eq!(lines(rule, &code).len(), found, "{code}");
    }
    // An effort that ends the program is another thing.
    let code = "/// Best effort.\npub fn a() {\n  b();\n  std::fs::read(p).unwrap();\n}";
    assert_eq!(lines(PANIC, code), [4]);
}

#[test]
fn undoing_a_step_after_an_error_may_fail_in_silence() {
    let rule = "quality.dropped-error";
    let undo = "let _ = std::fs::rename(q, p);";
    for end in [
        "return Err(e);",
        "return Err(e).context(\"no\");",
        "Err(e.into())",
        "bail!(\"no\")",
        "anyhow::bail!(\"no\");",
        "return Err(e); // It is as before.",
    ] {
        for undo in [undo, &format!("if moved {{ {undo} }}")] {
            let code = format!(
                "fn a() -> A {{\n  if let Err(e) = b() {{\n    {undo}\n    {end}\n  }}\n  Ok(())\n}}"
            );
            assert!(lines(rule, &code).is_empty(), "{code}");
        }
    }
    // A closure for an error, and a macro from any package.
    for code in [
        "b().or_else(|e| match e {\n    e => {\n      UNDO\n      Err(e)\n    }\n  })",
        "if b() {\n    UNDO\n    color_eyre::eyre::bail!(\"no\");\n  }\n  Ok(())",
    ] {
        let code = format!("fn a() -> A {{\n  {}\n}}", code.replace("UNDO", undo));
        assert!(lines(rule, &code).is_empty(), "{code}");
    }
    for (code, line) in [
        // One step of a long function that can only fail in the end.
        ("UNDO\n  Err(b())", 2),
        ("if b {\n    UNDO\n  }\n  Err(b())", 3),
        // This path leaves without the error.
        (
            "if let Err(e) = b() {\n    if c {\n      UNDO\n      return Ok(());\n    }\n    return Err(e);\n  }",
            4,
        ),
        (
            "for b in c {\n    if let Err(e) = b {\n      if d {\n        UNDO\n        continue;\n      }\n      return Err(e);\n    }\n  }",
            5,
        ),
        (
            "loop {\n    if b {\n      if d {\n        UNDO\n        break;\n      }\n      bail!(e);\n    }\n  }",
            5,
        ),
        ("if b() {\n    UNDO\n    fail!(\"no\");\n  }\n  Ok(())", 3),
        // The function goes on after this,
        ("if let Err(e) = b() {\n    UNDO\n  }\n  Ok(())", 3),
        ("if b() {\n    return Err(e);\n  }\n  UNDO\n  Ok(())", 5),
        ("if let Err(e) = b() {\n    UNDO\n    return Error;\n  }", 3),
        ("while { bail!(e) } {\n    UNDO\n  }\n  Ok(())", 3),
        // or this does not run where it ends.
        (
            "if let Err(e) = b() {\n    let c = || { UNDO };\n    return Err(e);\n  }",
            3,
        ),
        (
            "if let Err(e) = b() {\n    let c = async { UNDO };\n    return Err(e);\n  }",
            3,
        ),
        (
            "if let Err(e) = b() {\n    fn c() { UNDO }\n    return Err(e);\n  }",
            3,
        ),
        ("let b = || { UNDO };\n  Err(e)", 2),
        ("let b = || UNDONE;\n  Err(e)", 2),
        ("let b = async { UNDO };\n  Err(e)", 2),
        ("fn b() { UNDO }\n  Err(e)", 2),
    ] {
        let code = code.replace("UNDONE", &format!("{{ {undo} }}"));
        let code = format!("fn a() -> A {{\n  {}\n}}", code.replace("UNDO", undo));
        assert_eq!(lines(rule, &code), [line], "{code}");
    }
}

const UNSAFE: &str = "quality.unexplained-unsafe";
const CONTRACT: &str = "quality.unsafe-contract";

#[test]
fn unsafe_code_needs_a_reason_near_it() {
    let code = r#"
fn a() {
    unsafe { one() };
    let x = 1;
    let y = unsafe { two(x) };
}
unsafe impl Send for A {}
const B: u8 = unsafe { three() };
"#;
    assert_eq!(lines(UNSAFE, code), [3, 5, 7, 8]);
    for body in [
        "// SAFETY: the pointer is valid.\n  unsafe { one() }",
        "// This is sound because nobody else has it.\n  let a = b(unsafe { one() });",
        "unsafe {\n    // SAFETY: checked above.\n    one()\n  }",
        "unsafe { one() } // Never null.",
        "unsafe {\n    a!(\n      // SAFETY: checked above.\n      one()\n    )\n  }",
        "/* SAFETY: checked. */ unsafe { one() }",
        "// nosemgrep: unsafe-block The pointer is valid.\n  unsafe { one() }",
        "unsafe { one() } // nosemgrep SAFETY: checked.",
        "// SAFETY: checked.\n  #[allow(unused)]\n  unsafe { one() }",
        "// SAFETY: both are valid.\n  let a = unsafe { one() };\n  let b = unsafe { two() };",
        "#[doc = \"This is safe because of the check.\"]\n  unsafe { one() }",
        "#[doc = include_str!(\"reasons.md\")]\n  unsafe { one() }",
        "let a = Some(1)\n    // SAFETY: checked.\n    .map(|x| unsafe { one(x) });",
        "// SAFETY: checked.\n  let a = b(\n    1,\n    unsafe { one() },\n  );",
        "match a {\n    // SAFETY: checked.\n    1 =>\n      unsafe { one() },\n    _ => {}\n  }",
        "b(); // SAFETY: for b.\n  unsafe { one() } // SAFETY: for one.",
        "// SAFETY: a.\n  unsafe { a() };\n  b();\n  // SAFETY: c.\n  unsafe { c() };\n  d();\n  // SAFETY: e.\n  unsafe { e() };",
    ] {
        let code = format!("fn a() {{\n  {body}\n}}");
        assert!(lines(UNSAFE, &code).is_empty(), "{code}");
    }
    for body in [
        "// Fast path.\n  unsafe { one() }",
        "// SAFETY: checked.\n\n  let x = 1;\n  unsafe { one() }",
        "// SAFETY: checked.\n  let x = 1;\n  unsafe { one() }",
        "unsafe { one() }\n  // SAFETY: too late.\n  done();",
        "// SAFETY: for b.\n  b();\n  // Fast.\n  unsafe { one() }",
        "// Fast.\n  b(); // SAFETY: for b.\n  unsafe { one() }",
        "// SAFETY: for b.\n  if a { b(); }\n  unsafe { one() }",
        "// SAFETY: valid.\n  unsafe { one() };\n  b();\n  unsafe { two() }",
        // An attribute is no reason, whatever its words.
        "#[doc(alias = \"never\")]\n  unsafe { one() }",
        "#[expect(clippy::undocumented_unsafe_blocks)]\n  unsafe { one() }",
        // Neither is what somebody tells a tool,
        "// nosemgrep: rust.lang.security.unsafe-usage\n  unsafe { one() }",
        "unsafe { one() } // nosemgrep:unsafe-block",
        "/* nosemgrep: unsafe-block */\n  unsafe { one() }",
        "// nosemgrep\n  unsafe { one() }",
        // or a comment about something else.
        "// Ignored in tests.\n  unsafe { one() }",
    ] {
        let code = format!("fn a() {{\n  {body}\n}}");
        assert_eq!(lines(UNSAFE, &code).len(), 1, "{code}");
    }
    for code in [
        "// SAFETY: checked.\nstatic A: B =\n  unsafe { b() };",
        "impl A {\n  // SAFETY: checked.\n  const B: C =\n    unsafe { d() };\n}",
        // What callers promise to an unsafe function holds in all of it.
        "/// # Safety\n/// `p` is valid.\npub unsafe fn a(p: *const u8) {\n  b();\n  unsafe { *p };\n}",
    ] {
        assert!(lines(UNSAFE, code).is_empty(), "{code}");
    }
    // These words are about other code in the same file, type or match.
    for (code, line) in [
        (
            "unsafe impl A for B {\n  // Never called.\n  fn c() {}\n}",
            1,
        ),
        (
            "//! A safe queue.\nstruct A;\n\nunsafe impl Send for A {}",
            4,
        ),
        (
            "/// A valid pointer.\nstruct A;\nunsafe impl Send for A {}",
            3,
        ),
        (
            "impl A {\n  // It is never null.\n  fn a() {}\n  const B: u8 = unsafe { c() };\n}",
            4,
        ),
        (
            "fn a() {\n  match b {\n    // SAFETY: c is valid.\n    1 => unsafe { c() },\n    2 => {}\n    _ => unsafe { d() },\n  }\n}",
            6,
        ),
    ] {
        assert_eq!(lines(UNSAFE, code), [line], "{code}");
    }
    assert!(
        lines(
            UNSAFE,
            "#[cfg(test)]\nmod tests {\n  fn a() { unsafe { b() } }\n}"
        )
        .is_empty()
    );
    assert!(lines(UNSAFE, "impl Send for A {}\nfn unsafe_a() {}").is_empty());
}

#[test]
fn callers_have_to_know_what_an_unsafe_function_needs() {
    let missing = [
        "pub unsafe fn a() {}",
        "/// Reads a byte.\npub unsafe fn a() {}",
        "pub unsafe extern \"C\" fn a() {}",
        "pub const unsafe fn a() {}",
        "impl A {\n  pub unsafe fn a() {}\n}",
        "pub unsafe trait A {}",
        "/// Marks a type.\npub unsafe trait A { fn a(); }",
        "#[must_use]\npub unsafe fn a() {}",
        "/// Reads a byte.\n#[doc(alias = \"valid\")]\npub unsafe fn a() {}",
    ];
    for code in missing {
        assert_eq!(lines(CONTRACT, code).len(), 1, "{code}");
        let line = code
            .lines()
            .position(|line| line.contains("unsafe"))
            .unwrap();
        let documented = code.lines().enumerate().map(|(at, text)| match at {
            at if at == line => format!("/// # Safety\n/// The pointer is valid.\n{text}\n"),
            _ => format!("{text}\n"),
        });
        let documented: String = documented.collect();
        assert!(lines(CONTRACT, &documented).is_empty(), "{documented}");
    }
    for code in [
        "unsafe fn a() {}",
        "pub(crate) unsafe fn a() {}",
        "pub fn a() {}",
        "pub trait A { fn a(); }",
        "pub trait A { unsafe fn a(); }",
        "/// # Safety\n/// The pointer is valid.\n\npub unsafe fn a() {}",
        "trait A {}\nunsafe impl A for B {} // SAFETY: it is valid.",
        "#[doc = include_str!(\"a.md\")]\npub unsafe fn a() {}",
        "/// The caller has to own the lock and must not free it.\n#[inline]\npub unsafe fn a() {}",
    ] {
        assert!(lines(CONTRACT, code).is_empty(), "{code}");
    }
    let other = "/// # Safety\n/// It is valid.\npub unsafe fn a() {}\npub unsafe fn b() {}";
    assert_eq!(lines(CONTRACT, other), [4]);
    let beside = "fn a() {} // SAFETY: valid.\npub unsafe fn b() {}";
    assert_eq!(lines(CONTRACT, beside), [2]);
}

#[test]
fn a_file_notes_only_what_the_rules_need() {
    let code = "use std::fs;\nuse serde::{a::B, c};\nstruct D;\n#[cfg(feature = \"x\")]\npub struct E;\n#[cfg(unix)]\nstruct F;\n#[g]\nfn h() {}\nfn f() {\n  serde::a::b();\n  serde::a::b();\n  crate::g();\n  Vec::h();\n  core::i();\n}";
    let source = Indexer::default().review_rust("a.rs", code).unwrap().source;
    let crates: Vec<_> = source.crates.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(crates, ["serde::c", "serde::a::B", "serde::a::b"]);
    let declared = source.declared.iter().map(|one| one.name.as_str());
    assert_eq!(declared.collect::<Vec<_>>(), ["E"]);
}

#[test]
fn every_report_says_what_to_do() {
    let mut indexer = Indexer::default();
    let code = "pub unsafe fn a() {}\nfn b() { unsafe { a() }; let _ = std::fs::write(p, b); std::fs::read(p).unwrap(); }\n#[cfg(feature = \"x\")]\nuse serde::a;\nuse serde::b;\n";
    let source = indexer.review_rust("src/lib.rs", code).unwrap().source;
    let manifests = BTreeMap::from([("", SERDE)]);
    let sources = BTreeMap::from([("src/lib.rs", &source)]);
    let mut found = Crates::new(&manifests, &sources).check();
    // Somebody has to ask for a feature, or to declare it first.
    let mut read = |code| indexer.review_rust("lib.rs", code).unwrap().source;
    let (app, core) = (
        read("use core_parts::files;"),
        read("#[cfg(feature = \"std\")]\npub mod files;"),
    );
    let sources = BTreeMap::from([("app/src/lib.rs", &app), ("core/src/lib.rs", &core)]);
    let depends = "[package]\nname = \"app\"\n[dependencies]\ncore-parts = { path = \"../core\" }";
    for (features, action) in [
        ("[features]\nstd = []", "Add the feature to this dependency"),
        ("", "Declare the feature there or correct"),
    ] {
        let core = format!("[package]\nname = \"core-parts\"\n{features}");
        let manifests = BTreeMap::from([("app/", depends), ("core/", &core)]);
        let mut missing = Crates::new(&manifests, &sources).check();
        missing.retain(|one| one.rule == "cargo.missing-feature");
        assert_eq!(missing.len(), 1, "{features}");
        assert!(missing[0].action.starts_with(action), "{features}");
        found.extend(missing);
    }
    let mut rules: Vec<_> = found.iter().map(|one| one.rule.as_str()).collect();
    rules.sort_unstable();
    rules.dedup();
    assert_eq!(
        rules,
        [
            "cargo.missing-feature",
            "cargo.undeclared-feature",
            "cargo.ungated-dependency",
            "quality.dropped-error",
            PANIC,
            UNSAFE,
            CONTRACT,
        ]
    );
    for one in found {
        assert!(one.title.len() > 20 && !one.title.ends_with('.'));
        assert!(one.evidence.ends_with('.') && one.action.ends_with('.'));
        assert!(one.priority == alchemi_core::audit::Priority::Review);
    }
}
