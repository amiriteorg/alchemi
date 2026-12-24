use super::*;
use std::collections::BTreeMap;

fn project(files: &[(&str, &str)]) -> (Build, Known) {
    let sources = files.iter();
    let sources = sources.map(|(path, text)| ((*path).to_owned(), (*text).to_owned()));
    let sources = sources.collect();
    let paths = files.iter().map(|(path, _)| (*path).to_owned());
    let build = Build::from_sources(&sources).unwrap();
    (build, paths.filter(|path| imports::web(path)).collect())
}

/// Where a name leads, with a star if a package has it and a plus if the
/// project offers it under this name.
fn lead((build, known): &(Build, Known), file: &str, name: &str) -> String {
    let Some(lead) = build.lead(file, name, known) else {
        return "nothing".into();
    };
    let target = lead.target.unwrap_or_else(|| "unknown".into());
    let package = if lead.package { "*" } else { "" };
    let offered = if lead.offered { "+" } else { "" };
    format!("{target}{package}{offered}")
}

const SETTINGS: &str = r#"{"compilerOptions":{"baseUrl":".","paths":{
    "@/*":["./src/*"],
    "db":["./src/data/client.ts"],
    "price/*":["./lib/price/src/*"],
    "tax":["./gone.ts"],
    "two":["./gone.ts","./src/x.ts"]
}}}"#;

#[test]
fn the_settings_come_first_and_then_the_packages() {
    let project = project(&[
        ("tsconfig.json", SETTINGS),
        (
            "package.json",
            r##"{"workspaces":["lib/*"],"imports":{"#x":"./src/x.ts","#s/*":"./src/*.ts"},
                "dependencies":{"price":"workspace:*","tax":"workspace:*","open":"workspace:*","react":"1","src":"1"}}"##,
        ),
        (
            "lib/price/package.json",
            r#"{"name":"price","exports":{".":"./src/index.ts","./cart":"./src/cart.ts","./built":"./dist/cart.js"}}"#,
        ),
        (
            "lib/price/tsconfig.json",
            r#"{"compilerOptions":{"rootDir":"src","outDir":"dist"}}"#,
        ),
        (
            "lib/tax/package.json",
            r#"{"name":"tax","main":"dist/a.js","types":"dist/a.d.ts"}"#,
        ),
        (
            "lib/tax/tsconfig.json",
            r#"{"compilerOptions":{"rootDir":"src","outDir":"dist","declaration":true}}"#,
        ),
        ("lib/open/package.json", r#"{"name":"open"}"#),
        ("lib/open/index.js", ""),
        ("lib/open/src/a.tsx", ""),
        ("lib/price/src/cart.ts", ""),
        ("lib/price/src/index.ts", ""),
        ("lib/price/src/secret.ts", ""),
        ("lib/tax/src/a.ts", ""),
        ("src/data/client.ts", ""),
        ("src/index.ts", ""),
        ("src/ui/index.tsx", ""),
        ("src/x.ts", ""),
    ]);
    for (name, target) in [
        ("@/", "unknown"),
        ("@/x", "src/x.ts"),
        ("@/x.js", "src/x.ts"),
        ("@/ui", "src/ui/index.tsx"),
        ("@/ui/", "src/ui/index.tsx"),
        ("@/x/", "unknown"),
        ("@/gone", "unknown"),
        ("db", "src/data/client.ts+"),
        ("two", "src/x.ts+"),
        ("src/x", "src/x.ts"),
        ("lib/open/src/a", "lib/open/src/a.tsx"),
        ("react", "nothing"),
        ("src/gone", "nothing"),
        ("left/gone", "unknown"),
        ("#x", "src/x.ts+"),
        ("#s/x", "src/x.ts"),
        ("price", "lib/price/src/index.ts*+"),
        // The settings open up each file, but the package offers only one.
        ("price/cart", "lib/price/src/cart.ts+"),
        ("price/secret", "lib/price/src/secret.ts"),
        ("price/built", "lib/price/src/cart.ts*+"),
        ("tax", "lib/tax/src/a.ts*+"),
        ("open", "lib/open/index.js*+"),
        ("open/src/a", "lib/open/src/a.tsx*"),
        ("open/src/b", "unknown*"),
    ] {
        assert_eq!(lead(&project, "src/main.ts", name), target, "{name}");
    }
}

#[test]
fn a_link_in_a_package_leads_to_its_end() {
    let (mut build, mut known) = project(&[
        ("tsconfig.json", SETTINGS),
        ("shared/x.ts", ""),
        ("shared/y.ts", ""),
    ]);
    known.extend(["src/x.ts".to_owned(), "src/lost.ts".to_owned()]);
    build.links = BTreeMap::from([
        ("src/x.ts".to_owned(), Some("shared/x.ts".to_owned())),
        ("src/lost.ts".to_owned(), Some("../x.ts".to_owned())),
    ]);
    let project = (build, known);
    assert_eq!(lead(&project, "a.ts", "@/x"), "shared/x.ts");
    assert_eq!(lead(&project, "a.ts", "@/lost"), "unknown");
}

#[test]
fn several_files_for_one_name_are_no_answer() {
    let manifest = r#"{"name":"a","exports":{
        ".":{"browser":"./web.ts","default":"./node.ts"},
        "./same":{"import":"./src/a.ts","require":"./src/a.js"},
        "./typed":{"types":"./typed.d.ts","default":"./typed.js"}
    },"dependencies":{"b":"link:./b"}}"#;
    let project = project(&[
        ("package.json", manifest),
        (
            "b/package.json",
            r#"{"main":"./typed.js","types":"./typed.d.ts"}"#,
        ),
        ("b/typed.d.ts", ""),
        ("b/typed.js", ""),
        ("typed.d.ts", ""),
        ("typed.js", ""),
        ("web.ts", ""),
        ("node.ts", ""),
        ("src/a.ts", ""),
    ]);
    assert_eq!(lead(&project, "x.ts", "a"), "unknown*+");
    assert_eq!(lead(&project, "x.ts", "a/same"), "src/a.ts*+");
    // A declaration only says what the code next to it has.
    assert_eq!(lead(&project, "x.ts", "a/typed"), "typed.js*+");
    assert_eq!(lead(&project, "x.ts", "b"), "b/typed.js*+");
}

#[test]
fn a_name_with_too_many_files_is_no_answer() {
    for (n, target) in [(16, "src/3.ts*+"), (17, "unknown*+")] {
        let all: Vec<_> = (0..n).map(|n| format!("./src/{n}.ts")).collect();
        let manifest = format!(r#"{{"name":"a","exports":{all:?}}}"#);
        let project = project(&[("package.json", &manifest), ("src/3.ts", "")]);
        assert_eq!(lead(&project, "x.ts", "a"), target, "{n}");
    }
}

/// Is the file of a name lost if these are left of the project?
fn gone(files: &[(&str, &str)], name: &str, old: &str, unread: &[&str]) -> bool {
    let (build, known) = project(files);
    let unread = unread.iter().map(|path| (*path).to_owned()).collect();
    build.gone("src/main.ts", name, old, [&known, &unread])
}

#[test]
fn a_name_is_gone_when_its_only_file_is() {
    let root = r#"{"workspaces":["lib/*"],"dependencies":{"price":"workspace:*"}}"#;
    let exports = |target: &str| format!(r#"{{"name":"price","exports":{target}}}"#);
    let check = |settings: &str, manifest: &str, files: &[&str], unread: &[&str], name, old| {
        let mut all = vec![
            ("tsconfig.json", settings),
            ("package.json", root),
            ("lib/price/package.json", manifest),
        ];
        all.extend(files.iter().map(|file| (*file, "")));
        gone(&all, name, old, unread)
    };
    let none = r#"{"name":"price"}"#;
    let sources = |n: usize| {
        let all = (0..n).map(|n| format!("./src/{n}.ts"));
        format!("{:?}", all.collect::<Vec<_>>())
    };
    // Through the settings.
    for (settings, files, unread, name, old, expected) in [
        (SETTINGS, vec![], vec![], "@/x", "src/x.ts", true),
        (
            SETTINGS,
            vec!["src/x.tsx"],
            vec![],
            "@/x",
            "src/x.ts",
            false,
        ),
        (SETTINGS, vec![], vec!["src/x.ts"], "@/x", "src/x.ts", false),
        (
            SETTINGS,
            vec![],
            vec!["src/x/index.ts"],
            "@/x",
            "src/x.ts",
            false,
        ),
        // Now they name a source that is not there, which nothing writes.
        (SETTINGS, vec![], vec![], "db", "src/old.ts", true),
        (
            r#"{"compilerOptions":{"paths":{"db":["./gen/db"]}}}"#,
            vec![],
            vec![],
            "db",
            "src/old.ts",
            false,
        ),
        (
            r#"{"compilerOptions":{"paths":{"db":["./gen/db","./x.ts"]}}}"#,
            vec![],
            vec![],
            "db",
            "src/old.ts",
            false,
        ),
        // It can still be outside of the project.
        (
            r#"{"compilerOptions":{"paths":{"db":["./src/old.ts","../db.ts"]}}}"#,
            vec![],
            vec![],
            "db",
            "src/old.ts",
            false,
        ),
        // Without them the name can be anything.
        ("{}", vec![], vec![], "@/x", "src/x.ts", false),
        ("{", vec![], vec![], "@/x", "src/x.ts", false),
    ] {
        let found = check(settings, none, &files, &unread, name, old);
        assert_eq!(found, expected, "{name} {settings} {files:?} {unread:?}");
    }
    // Through a package.
    let old = "lib/price/src/a.ts";
    for (manifest, files, name, expected) in [
        (exports(r#""./src/a.ts""#), vec![], "price", true),
        (exports(r#""./src/a.ts""#), vec![old], "price", false),
        (
            exports(r#"{"types":"./src/b.ts","default":"./dist/b.js"}"#),
            vec![],
            "price",
            true,
        ),
        (exports(r#""./dist/b.js""#), vec![], "price", false),
        (exports(r#""./src/b.d.ts""#), vec![], "price", false),
        (exports(r#"{"./b":"./src/b.ts"}"#), vec![old], "price", true),
        (exports(r#"{"./":"./"}"#), vec![], "price/src/a", false),
        (exports(r#"{".":"react"}"#), vec![], "price", false),
        (exports(&sources(16)), vec![], "price", true),
        (exports(&sources(17)), vec![], "price", false),
        (
            exports(r#"{"node":"./src/x.ts","default":"./src/y.ts"}"#),
            vec!["lib/price/src/x.ts", "lib/price/src/y.ts"],
            "price",
            false,
        ),
        (none.into(), vec![], "price/src/a", true),
        (none.into(), vec![], "price/src/b", false),
        (none.into(), vec![], "price/src/b.ts", true),
        (none.into(), vec![], "price", false),
        (
            r#"{"name":"price","main":"src/a"}"#.into(),
            vec![],
            "price",
            true,
        ),
        (
            r#"{"name":"price","main":"src/b.ts"}"#.into(),
            vec![],
            "price",
            true,
        ),
        (
            r#"{"name":"price","main":"src/b"}"#.into(),
            vec![],
            "price",
            false,
        ),
        (
            r#"{"name":"price","main":"src/b.ts"}"#.into(),
            vec!["lib/price/index.js"],
            "price",
            false,
        ),
        // The package is not there any more.
        (r#"{"name":"tax"}"#.into(), vec![], "price", true),
        ("{".into(), vec![], "price", false),
    ] {
        let found = check("{}", &manifest, &files, &[], name, old);
        assert_eq!(found, expected, "{name} {manifest} {files:?}");
    }
}

#[test]
fn an_index_is_gone_only_if_the_package_names_no_other_file() {
    let root = r#"{"workspaces":["lib/*"],"dependencies":{"price":"workspace:*"}}"#;
    for (manifest, old, expected) in [
        (r#"{"name":"price"}"#, "lib/price/index.ts", true),
        (r#"{"name":"price"}"#, "lib/price/other.ts", false),
        (
            r#"{"name":"price","main":"dist/a.js"}"#,
            "lib/price/index.ts",
            false,
        ),
    ] {
        let files = [("package.json", root), ("lib/price/package.json", manifest)];
        assert_eq!(gone(&files, "price", old, &[]), expected, "{manifest}");
        let index = [files[0], files[1], ("lib/price/index.js", "")];
        assert!(!gone(&index, "price", old, &[]), "{manifest}");
        let unread = &["lib/price/index.ts"];
        assert!(!gone(&files, "price", old, unread), "{manifest}");
    }
}

#[test]
fn a_name_from_elsewhere_is_never_gone() {
    for (range, expected) in [("workspace:*", true), ("^1.0.0", false)] {
        let root = format!(r#"{{"workspaces":["lib/*"],"dependencies":{{"price":"{range}"}}}}"#);
        let files = [
            ("package.json", root.as_str()),
            ("tsconfig.json", SETTINGS),
            ("lib/price/package.json", r#"{"name":"price"}"#),
        ];
        let old = "lib/price/src/x.ts";
        assert_eq!(gone(&files, "price/x", old, &[]), expected, "{range}");
    }
}
