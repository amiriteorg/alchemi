use super::*;

fn projects(files: &[(&str, &str)]) -> Projects {
    let files = files.iter();
    Projects::read(
        &files
            .map(|(path, text)| ((*path).into(), (*text).into()))
            .collect(),
    )
}

fn known(files: &[&str]) -> BTreeSet<String> {
    files.iter().map(|file| (*file).to_owned()).collect()
}

/// Settings that write `src` to `dist`, with more of them.
fn building(more: &str) -> String {
    format!(r#"{{"compilerOptions":{{"rootDir":"src","outDir":"dist",{more}}}}}"#)
}

#[test]
fn an_output_leads_to_the_only_source_that_it_can_come_from() {
    let settings = r#"{
        "$schema":"https://example.invalid/*/,}",
        // local files
        "compilerOptions":{"rootDir":"./src/","outDir":"dist","jsx":"preserve",},
        "files":["./src/ignored/forced.ts",],
        "include":["src/**/*"],"exclude":["src/ignored"], /* trailing */
    }"#;
    let projects = projects(&[("lib/tsconfig.json", settings)]);
    let known = known(&[
        "lib/outside.ts",
        "lib/src/a/b.ts",
        "lib/src/ignored/forced.ts",
        "lib/src/ignored/other.ts",
        "lib/src/item.tsx",
        "lib/src/only.d.ts",
        "lib/src/plain.js",
        "lib/src/x.cts",
        "lib/src/x.mts",
        "src/a/b.ts",
    ]);
    for (output, source) in [
        ("lib/dist/a/b.js", Some("lib/src/a/b.ts")),
        ("lib/dist/x.mjs", Some("lib/src/x.mts")),
        ("lib/dist/x.cjs", Some("lib/src/x.cts")),
        ("lib/dist/item.jsx", Some("lib/src/item.tsx")),
        (
            "lib/dist/ignored/forced.js",
            Some("lib/src/ignored/forced.ts"),
        ),
        ("lib/dist/item.js", None),
        ("lib/dist/ignored/other.js", None),
        ("lib/dist/only.js", None),
        ("lib/dist/only.d.js", None),
        ("lib/dist/plain.js", None),
        ("lib/dist/outside.js", None),
        ("lib/dist/a/b.d.ts", None),
        ("lib/dist/a/b.ts", None),
        ("dist/a/b.js", None),
    ] {
        let found = projects.source(output, &known);
        assert_eq!(found.as_deref(), source, "{output}");
    }
}

#[test]
fn only_what_a_build_writes_has_a_source() {
    let known = known(&[
        "dist/old.ts",
        "src/a.ts",
        "src/both.ts",
        "src/both.tsx",
        "src/p.js",
        "types/old.ts",
    ]);
    for (settings, output, source) in [
        (
            building(r#""jsx":"react-jsx""#),
            "dist/a.js",
            Some("src/a.ts"),
        ),
        (building(r#""jsx":"react-jsx""#), "dist/both.js", None),
        (building(r#""noEmit":true"#), "dist/a.js", None),
        (building(r#""noEmit":tr/**/ue"#), "dist/a.js", None),
        (building(r#""outFile":"bundle.js""#), "dist/a.js", None),
        (building(r#""allowJs":true"#), "dist/p.js", Some("src/p.js")),
        (building(r#""checkJs":true"#), "dist/p.js", Some("src/p.js")),
        (building(r#""checkJs":false"#), "dist/p.js", None),
        (
            building(r#""declaration":true"#),
            "dist/a.d.ts",
            Some("src/a.ts"),
        ),
        (
            building(r#""composite":true"#),
            "dist/a.d.ts",
            Some("src/a.ts"),
        ),
        (building(r#""declaration":true"#), "dist/both.d.ts", None),
        (
            building(r#""declaration":true,"declarationDir":"types""#),
            "types/a.d.ts",
            Some("src/a.ts"),
        ),
        (
            building(r#""declaration":true,"declarationDir":"types""#),
            "dist/a.d.ts",
            None,
        ),
        (
            building(r#""declarationDir":"types""#),
            "types/a.d.ts",
            None,
        ),
        (
            building(r#""declaration":true,"emitDeclarationOnly":true"#),
            "dist/a.d.ts",
            Some("src/a.ts"),
        ),
        (
            building(r#""declaration":true,"emitDeclarationOnly":true"#),
            "dist/a.js",
            None,
        ),
        // An output next to its source is no other file.
        (
            r#"{"compilerOptions":{"rootDir":"src"}}"#.into(),
            "src/a.js",
            None,
        ),
        // What is in the folder of an output is no input unless settings say so.
        (
            r#"{"compilerOptions":{"rootDir":"src","outDir":"."}}"#.into(),
            "a.js",
            None,
        ),
        (
            r#"{"compilerOptions":{"rootDir":"src","outDir":"."},"exclude":[]}"#.into(),
            "a.js",
            Some("src/a.ts"),
        ),
        (
            r#"{"compilerOptions":{"rootDir":".","outDir":"dist"}}"#.into(),
            "dist/dist/old.js",
            None,
        ),
        (
            r#"{"compilerOptions":{"rootDir":"dist","outDir":"dist"},"exclude":[]}"#.into(),
            "dist/old.js",
            Some("dist/old.ts"),
        ),
        (
            r#"{"compilerOptions":{"rootDir":".","outDir":"dist"}}"#.into(),
            "dist/types/old.js",
            Some("types/old.ts"),
        ),
        (
            r#"{"compilerOptions":{"rootDir":".","outDir":"dist","declarationDir":"types"}}"#
                .into(),
            "dist/types/old.js",
            None,
        ),
        (
            r#"{"compilerOptions":{"rootDir":"../src","outDir":"dist"}}"#.into(),
            "dist/a.js",
            None,
        ),
        (
            r#"{"compilerOptions":{"rootDir":"src","outDir":"/dist"}}"#.into(),
            "dist/a.js",
            None,
        ),
    ] {
        let projects = projects(&[("tsconfig.json", &settings)]);
        let found = projects.source(output, &known);
        assert_eq!(found.as_deref(), source, "{settings} {output}");
    }
}

#[test]
fn a_jsconfig_takes_scripts_without_being_told() {
    let known = known(&["src/p.js"]);
    for (settings, source) in [("jsconfig.json", Some("src/p.js")), ("tsconfig.json", None)] {
        let projects = projects(&[(settings, &building(r#""noEmit":false"#))]);
        let found = projects.source("dist/p.js", &known);
        assert_eq!(found.as_deref(), source, "{settings}");
    }
}

#[test]
fn without_a_root_the_inputs_show_where_a_build_starts() {
    let known = known(&["a.ts", "src/a.ts", "src/sub/b.ts", "test/a.ts"]);
    for (settings, output, source) in [
        (
            r#"{"compilerOptions":{"outDir":"dist"}}"#,
            "dist/src/a.js",
            Some("src/a.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist"},"include":["src"]}"#,
            "dist/a.js",
            Some("src/a.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist"},"include":["src/**/*.ts"]}"#,
            "dist/sub/b.js",
            Some("src/sub/b.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist"},"files":["src/a.ts","src/sub/b.ts"]}"#,
            "dist/sub/b.js",
            Some("src/sub/b.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist"},"include":["src","test"]}"#,
            "dist/test/a.js",
            Some("test/a.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist"},"include":["src","test"]}"#,
            "dist/a.js",
            None,
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist","composite":true},"include":["src"]}"#,
            "dist/src/a.js",
            Some("src/a.ts"),
        ),
        (
            r#"{"compilerOptions":{"outDir":"dist","composite":true},"include":["src"]}"#,
            "dist/a.js",
            None,
        ),
    ] {
        let projects = projects(&[("tsconfig.json", settings)]);
        let found = projects.source(output, &known);
        assert_eq!(found.as_deref(), source, "{settings} {output}");
    }
}

#[test]
fn comments_and_trailing_commas_are_all_that_json_may_have_more() {
    let read = |text: &str| jsonc::<serde_json::Value>(text).map(|value| value.to_string());
    for (text, value) in [
        ("\u{feff}{\"a\":1} // end", r#"{"a":1}"#),
        ("[1,/* 2, */3,]", "[1,3]"),
        (r#"{"a":"/* , ] \" // ","b":[],}"#, ""),
    ] {
        let found = read(text).unwrap();
        assert!(value.is_empty() || found == value, "{found}");
    }
    let quoted = read(r#"{"a":"/* , ] \" // ","b":[],}"#).unwrap();
    assert!(quoted.contains(r#"/* , ] \" // "#), "{quoted}");
    for text in [
        "[,]", "{,}", "[1,,2]", "[1,,]", "tr/**/ue", "/*", "/", "\"a", "\"\\", "", "1 2",
    ] {
        assert_eq!(read(text), None, "{text}");
    }
}

fn led(projects: &Projects, file: &str, name: &str) -> (Vec<String>, bool, bool) {
    let places = projects.places(file, name);
    (places.paths, places.listed, places.offered)
}

#[test]
fn a_name_leads_through_paths_or_below_the_base_folder() {
    let settings = r#"{"compilerOptions":{"baseUrl":"./src","paths":{
        "@/*":["./*","../generated/*"],
        "@/lib/*":["./libs/*.ts"],
        "@shop/*":["../packages/*/src/index.ts"],
        "db":["./data/client"],
        "up":["../../../outside","/root","C:/disk"],
        "none":[]
    }}}"#;
    let projects = projects(&[("app/tsconfig.json", settings)]);
    for (name, paths, listed, offered) in [
        (
            "@/a/b",
            vec!["app/src/a/b", "app/generated/a/b"],
            true,
            false,
        ),
        ("@/lib/x", vec!["app/src/libs/x.ts"], true, false),
        (
            "@shop/price",
            vec!["app/packages/price/src/index.ts"],
            true,
            true,
        ),
        ("db", vec!["app/src/data/client"], true, true),
        ("up", vec![], true, true),
        ("none", vec![], true, true),
        ("a/b", vec!["app/src/a/b"], false, false),
        ("db/x", vec!["app/src/db/x"], false, false),
        ("node:fs", vec![], false, false),
    ] {
        let paths: Vec<_> = paths.into_iter().map(str::to_owned).collect();
        let found = led(&projects, "app/src/main.ts", name);
        assert_eq!(found, (paths, listed, offered), "{name}");
    }
    let none = (vec![], false, false);
    assert_eq!(led(&projects, "other/main.ts", "@/a"), none);
}

#[test]
fn a_name_stays_open_if_nobody_looks_at_all_of_its_targets() {
    let list = |n: usize| {
        let all = (0..n).map(|n| format!("./{n}.ts"));
        format!("{:?}", all.collect::<Vec<_>>())
    };
    let (some, many) = (list(16), list(17));
    let paths = format!(r#"{{"some":{some},"many":{many},"out":["./a","../b"],"none":[]}}"#);
    let settings = format!(r#"{{"compilerOptions":{{"baseUrl":".","paths":{paths}}}}}"#);
    let projects = projects(&[("tsconfig.json", &settings)]);
    for (name, paths, open) in [
        ("some", 16, false),
        ("many", 16, true),
        ("out", 1, true),
        ("none", 0, false),
        ("other", 1, false),
    ] {
        let places = projects.places("main.ts", name);
        assert_eq!((places.paths.len(), places.open), (paths, open), "{name}");
    }
}

#[test]
fn a_project_takes_each_setting_from_the_last_base_that_has_it() {
    let projects = projects(&[
        (
            "tsconfig.base.json",
            r#"{"compilerOptions":{"baseUrl":"./src","paths":{"@/*":["./*"]}}}"#,
        ),
        (
            "tsconfig.own.json",
            r##"{"compilerOptions":{"paths":{"#t/*":["${configDir}/types/*"]}}}"##,
        ),
        ("tsconfig.1.json", r#"{"extends":"./tsconfig.2.json"}"#),
        ("tsconfig.2.json", r#"{"extends":"./tsconfig.3.json"}"#),
        ("tsconfig.3.json", r#"{"extends":"./tsconfig.base.json"}"#),
        ("far/tsconfig.json", r#"{"extends":"../tsconfig.1.json"}"#),
        (
            "web/tsconfig.json",
            r#"{"extends":"../tsconfig.base.json"}"#,
        ),
        (
            "web/jsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["./other/*"]}}}"#,
        ),
        (
            "api/tsconfig.json",
            r#"{"extends":["../tsconfig.base","../tsconfig.own.json"]}"#,
        ),
        (
            "loop/tsconfig.json",
            r#"{"extends":["./tsconfig.json","../tsconfig.own.json"]}"#,
        ),
        (
            "preset/tsconfig.json",
            r#"{"extends":"@tsconfig/node24/tsconfig.json","compilerOptions":{"paths":{"~/*":["./app/*"]}}}"#,
        ),
        (
            "lost/tsconfig.json",
            r#"{"extends":["./none.json","../../tsconfig.base.json"]}"#,
        ),
        ("web/broken/tsconfig.json", r#"{"extends":3}"#),
        // Without a dot at its start this is a package.
        ("named/tsconfig.json", r#"{"extends":"tsconfig.more.json"}"#),
        (
            "named/tsconfig.more.json",
            r#"{"compilerOptions":{"paths":{"@/*":["./*"]}}}"#,
        ),
        (
            "script/jsconfig.json",
            r#"{"compilerOptions":{"paths":{"$x":["./x.js"]}}}"#,
        ),
    ]);
    for (file, name, paths, listed) in [
        ("web/a.ts", "@/x", vec!["src/x"], true),
        ("web/deep/er/a.ts", "@/x", vec!["src/x"], true),
        ("api/a.ts", "#t/x", vec!["api/types/x"], true),
        ("api/a.ts", "@/x", vec!["src/@/x"], false),
        ("loop/a.ts", "#t/x", vec!["loop/types/x"], true),
        ("preset/a.ts", "~/x", vec!["preset/app/x"], true),
        ("lost/a.ts", "@/x", vec![], false),
        ("far/a.ts", "@/x", vec!["src/x"], true),
        // This is a project as well, so no other one counts for its files.
        ("web/broken/a.ts", "@/x", vec![], false),
        ("named/a.ts", "@/x", vec![], false),
        ("script/a.js", "$x", vec!["script/x.js"], true),
        // Only a file with the right name is the project of its folder.
        ("a.ts", "@/x", vec![], false),
    ] {
        let paths: Vec<_> = paths.into_iter().map(str::to_owned).collect();
        let found = led(&projects, file, name);
        assert_eq!((found.0, found.1), (paths, listed), "{name} in {file}");
    }
}

#[test]
fn a_referenced_project_counts_for_the_files_that_it_has() {
    let app = |include: &str, folder: &str| {
        format!(
            r#"{{"include":["{include}"],"compilerOptions":{{"paths":{{"@/*":["./{folder}/*"]}}}}}}"#
        )
    };
    let files = [
        (
            "tsconfig.json",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"tsconfig.node.json"},{"path":"./lib"},{"path":"./none"},{"path":"./more"}]}"#.to_owned(),
        ),
        (
            "more/tsconfig.json",
            r#"{"files":[],"references":[{"path":"../tsconfig.far.json"}]}"#.into(),
        ),
        ("tsconfig.far.json", app("far", "far")),
        ("tsconfig.app.json", app("src", "src")),
        ("tsconfig.node.json", app("*.config.ts", "node")),
        (
            "lib/tsconfig.json",
            r#"{"include":["*.ts"],"references":[{"path":"./tests"},{"path":".."}]}"#.into(),
        ),
        ("lib/tests/tsconfig.json", app("../spec", "../spec")),
        ("src/a.ts", String::new()),
        ("src/deep/a.ts", String::new()),
        ("vite.config.ts", String::new()),
        ("other.ts", String::new()),
        ("lib/spec/a.ts", String::new()),
        ("lib/a.ts", String::new()),
        ("far/a.ts", String::new()),
    ];
    let files: Vec<_> = files
        .iter()
        .map(|(path, text)| (*path, text.as_str()))
        .collect();
    let projects = projects(&files);
    for (file, path) in [
        ("src/a.ts", Some("src/x")),
        ("src/deep/a.ts", Some("src/x")),
        ("vite.config.ts", Some("node/x")),
        ("other.ts", None),
        ("lib/spec/a.ts", Some("lib/spec/x")),
        ("lib/a.ts", None),
        ("far/a.ts", Some("far/x")),
        // Nobody knows this one, so only its folder counts.
        ("src/new.ts", None),
    ] {
        let found = led(&projects, file, "@/x").0;
        let path: Vec<_> = path.into_iter().map(str::to_owned).collect();
        assert_eq!(found, path, "{file}");
    }
}

#[test]
fn the_search_for_a_project_of_a_file_has_an_end() {
    let settings = [
        (
            "tsconfig.json",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"}]}"#,
        ),
        ("tsconfig.app.json", r#"{"include":["src"]}"#),
        ("src/a.ts", ""),
        ("src/b.ts", ""),
    ];
    let mut projects = projects(&settings);
    assert_eq!(projects.files.len(), 2);
    let sources = settings.map(|(path, text)| (path.to_owned(), text.to_owned()));
    let mut found = |budget| {
        projects.files.clear();
        projects.assign(&sources.clone().into(), budget);
        projects.files.len()
    };
    let enough = (0..1000).find(|&budget| found(budget) == 2).unwrap();
    let one = (0..1000).find(|&budget| found(budget) == 1).unwrap();
    // Each file takes its own share.
    assert!(enough > one + one / 2, "{one} {enough}");
    assert_eq!(found(0), 0);
}

#[test]
fn a_pattern_covers_the_same_files_as_in_typescript() {
    for (pattern, file, included, excluded) in [
        ("src", "src/a.ts", true, true),
        ("src/", "src/deep/a.ts", true, true),
        ("src", "srcs/a.ts", false, false),
        ("src/*", "src/a.ts", true, true),
        ("src/*", "src/deep/a.ts", false, true),
        ("src/**/*", "src/a.ts", true, true),
        ("src/**/*", "src/.hidden/a.ts", false, true),
        ("src/.hidden", "src/.hidden/a.ts", false, true),
        ("src/.hidden/*", "src/.hidden/a.ts", true, true),
        ("**/*", "node_modules/a/b.ts", false, true),
        ("node_modules/a", "node_modules/a/b.ts", true, true),
        ("**/*.test.ts", "a.test.ts", true, true),
        ("**/*.test.ts", "src/deep/a.test.ts", true, true),
        ("**/*.test.ts", "src/deep/a.ts", false, false),
        ("**/test/**/*", "src/test/deep/a.ts", true, true),
        ("src/?.ts", "src/a.ts", true, true),
        ("src/?.ts", "src/ab.ts", false, false),
        ("s*c/a*.ts", "src/abc.ts", true, true),
        ("src/a.ts", "src/a.ts", true, true),
        ("src/a.ts", "src/a.tsx", false, false),
        ("src/**", "src/a.ts", false, true),
        // Only a name that starts with a dot is hidden, and no star shows it.
        ("src/*", "src/.a.ts", false, true),
        ("src/*.ts", "src/.ts", true, true),
        ("src/?a.ts", "src/.a.ts", false, true),
        ("src/?.a.ts", "src/b.a.ts", true, true),
        ("", "src/a.ts", true, true),
    ] {
        let covers = |exclude| covers(pattern, file, exclude, &mut { STEPS });
        assert_eq!(covers(false), included, "{pattern} includes {file}");
        assert_eq!(covers(true), excluded, "{pattern} excludes {file}");
    }
}

#[test]
fn a_costly_pattern_covers_nothing() {
    let file = format!("{}b.ts", "a/".repeat(500));
    let mut steps = STEPS;
    let pattern = format!("**/{}c.ts", "a/".repeat(200));
    assert!(!covers(&pattern, &file, false, &mut steps));
    assert_eq!(steps, 0);
    let pattern = format!("*{}c", "a".repeat(500));
    let mut steps = STEPS;
    assert!(!covers(&pattern, &"a".repeat(1000), false, &mut steps));
    assert_eq!(steps, 0);

    // The budget is for all patterns of a project together. A file that they
    // could still leave out is no part of it.
    let pattern = format!("\"src/{pattern}\",").repeat(200);
    let long = format!("src/{}.ts", "a".repeat(1000));
    let files = known(&[&long, "src/b.ts"]);
    let output = long.replace("src/", "dist/").replace(".ts", ".js");
    for lists in [
        format!(r#""include":[{pattern}"src"]"#),
        format!(r#""include":["src"],"exclude":[{pattern}"lib"]"#),
    ] {
        let settings = building("\"jsx\":\"react\"").replacen('{', &format!("{{{lists},"), 1);
        let projects = projects(&[("tsconfig.json", &settings)]);
        assert_eq!(projects.source(&output, &files), None);
        let short = projects.source("dist/b.js", &files);
        assert_eq!(short.as_deref(), Some("src/b.ts"));
    }
}

#[test]
fn a_build_can_only_have_so_many_places_for_one_output() {
    let build = |n: usize| format!(r#"{{"compilerOptions":{{"rootDir":"s{n}","outDir":"dist"}}}}"#);
    let settings: Vec<_> = (0..9)
        .map(|n| (format!("tsconfig.{n}.json"), build(n)))
        .collect();
    let settings: Vec<_> = settings
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let projects = projects(&settings);
    let source = |file: &str| projects.source("dist/a.js", &known(&[file]));
    assert_eq!(source("s7/a.ts").as_deref(), Some("s7/a.ts"));
    assert_eq!(source("s8/a.ts"), None);
    let several = known(&["s1/a.ts", "s2/a.ts"]);
    assert_eq!(projects.source("dist/a.js", &several), None);
}

#[test]
fn a_build_can_only_have_so_many_sources_for_one_output() {
    let none = r#"{"compilerOptions":{"rootDir":"src","outDir":"dist"},"include":["none"]}"#;
    let names: Vec<_> = (0..5).map(|n| format!("tsconfig.{n}.json")).collect();
    let mut settings: Vec<_> = names.iter().map(|name| (name.as_str(), none)).collect();
    settings.push((
        "tsconfig.json",
        r#"{"extends":"./tsconfig.1.json","include":["src"]}"#,
    ));
    let projects = projects(&settings);
    // Five projects have none of them, and only the last one has the first.
    let sources = known(&["src/a.ts", "src/a.js", "src/a.jsx"]);
    assert_eq!(projects.source("dist/a.js", &sources), None);
    let sources = known(&["src/a.ts", "src/a.js"]);
    let source = projects.source("dist/a.js", &sources);
    assert_eq!(source.as_deref(), Some("src/a.ts"));
}
