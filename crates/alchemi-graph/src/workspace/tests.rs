use super::*;
use serde_json::json;

fn texts(files: &[(&str, Value)]) -> Files {
    let files = files.iter().map(|(path, data)| {
        let text = data
            .as_str()
            .map_or_else(|| data.to_string(), str::to_owned);
        ((*path).to_owned(), text)
    });
    files.collect()
}

fn read(files: &[(&str, Value)]) -> Workspace {
    Workspace::read(&texts(files))
}

/// What a name leads to, without a guess at which of several files counts.
fn found(workspace: &Workspace, file: &str, name: &str) -> String {
    match workspace.find(file, name) {
        None => "nothing".into(),
        Some(Found::Files { open: true, .. }) => "unclear".into(),
        Some(Found::Files { paths, .. }) if paths.is_empty() => "closed".into(),
        Some(Found::Files { mut paths, .. }) => {
            paths.sort();
            paths.join(" ")
        }
        Some(Found::Entry { folder, files }) => format!("{folder} as {}", files.join(" ")),
        Some(Found::Inside(path)) => format!("in {path}"),
    }
}

#[test]
fn only_what_a_package_exports_is_there() {
    let exports = json!({
        ".": "./index.js",
        "./tax": "./tax.ts",
        "./types": "./index.d.ts",
        "./unsafe": "./../x.js",
        "./external": "./node_modules/x.js",
        "./registry": "price/x.js",
        "./switch": {"node": {"import": "./a.mjs", "require": "./a.cjs"}, "default": ["./a.js", "./a.mjs"]},
        "./off": null,
        "./*": "./src/*.ts",
        "./internal/*": null,
        "./*.css": "./styles/*.css",
        "./both/*": "./*/*.ts",
    });
    let workspace = read(&[
        (
            "package.json",
            json!({"workspaces":["./lib/*"],"dependencies":{"@shop/price":"workspace:~"}}),
        ),
        (
            "lib/a/package.json",
            json!({"name":"@shop/price","main":"old.js","exports":exports}),
        ),
    ]);
    for (path, target) in [
        ("", "lib/a/index.js"),
        ("/tax", "lib/a/tax.ts"),
        ("/types", "lib/a/index.d.ts"),
        ("/switch", "lib/a/a.cjs lib/a/a.js lib/a/a.mjs"),
        ("/other", "lib/a/src/other.ts"),
        ("/deep/er", "lib/a/src/deep/er.ts"),
        ("/main.css", "lib/a/styles/main.css"),
        ("/both/x", "lib/a/x/x.ts"),
        ("/unsafe", "closed"),
        ("/external", "closed"),
        ("/off", "closed"),
        ("/internal/x", "closed"),
        ("/tax?raw", "lib/a/src/tax?raw.ts"),
        ("/", "closed"),
        ("/../a", "closed"),
        ("//tax", "closed"),
        ("/registry", "unclear"),
    ] {
        let name = format!("@shop/price{path}");
        assert_eq!(found(&workspace, "src/main.ts", &name), target, "{name}");
    }
    for name in [
        "@shop",
        "@shop/",
        "price",
        "@shop/prices",
        "",
        "@/price",
        ".",
    ] {
        assert_eq!(found(&workspace, "src/main.ts", name), "nothing", "{name}");
    }
}

#[test]
fn a_package_that_lists_no_exports_is_open_to_paths() {
    let takes = json!({"plain":"workspace:*","esm":"workspace:*","single":"workspace:*","old":"workspace:*"});
    let workspace = read(&[
        (
            "package.json",
            json!({"workspaces":["*"],"dependencies":takes}),
        ),
        (
            "plain/package.json",
            json!({"name":"plain","main":"./lib/a.js","types":"lib/a.d.ts","module":"../up.js"}),
        ),
        (
            "esm/package.json",
            json!({"name":"esm","module":"./lib/a.js","typings":"a.d.ts"}),
        ),
        (
            "single/package.json",
            json!({"name":"single","exports":{"import":"./a.mjs","default":"./a.js"}}),
        ),
        (
            "old/package.json",
            json!({"name":"old","exports":{".":"./a.js","./lib/":"./lib/"}}),
        ),
    ]);
    for (name, target) in [
        ("plain", "plain/ as lib/a.js lib/a.d.ts"),
        ("esm", "esm/ as lib/a.js a.d.ts"),
        ("plain/lib/b", "in plain/lib/b"),
        ("plain/node_modules/b", "unclear"),
        ("single", "single/a.js single/a.mjs"),
        ("single/a", "closed"),
        ("old/lib/b.js", "unclear"),
    ] {
        assert_eq!(found(&workspace, "a.ts", name), target, "{name}");
    }
}

#[test]
fn never_guess_from_a_directory_name_or_registry_version() {
    let lib = json!({"name":"lib","exports":"./index.js"});
    for (manifest, main, nested) in [
        (json!({"workspaces":["lib"]}), "nothing", "nothing"),
        (
            json!({"workspaces":["lib"],"dependencies":{"lib":"*"}}),
            "nothing",
            "nothing",
        ),
        (
            json!({"workspaces":["lib"],"dependencies":{"lib":"workspace:*"},"optionalDependencies":{"lib":"1.0.0"}}),
            "nothing",
            "nothing",
        ),
        (
            json!({"workspaces":["lib"],"dependencies":{"lib":"workspace:other@*"}}),
            "nothing",
            "nothing",
        ),
        (
            json!({"workspaces":["*","!lib"],"dependencies":{"lib":"workspace:*"}}),
            "closed",
            "nothing",
        ),
        (
            json!({"workspaces":["other/*"],"dependencies":{"lib":"workspace:*"}}),
            "closed",
            "nothing",
        ),
        // npm and Yarn don't agree on what this means.
        (
            json!({"workspaces":["!lib","lib"],"dependencies":{"lib":"workspace:*"}}),
            "unclear",
            "nothing",
        ),
        (
            json!({"workspaces":["@(a|b)"],"dependencies":{"lib":"workspace:*"}}),
            "unclear",
            "nothing",
        ),
        (
            json!({"dependencies":{"lib":"workspace:*"}}),
            "unclear",
            "nothing",
        ),
        (
            json!({"workspaces":["lib"],"dependencies":{"lib":"workspace:*"}}),
            "lib/index.js",
            "nothing",
        ),
    ] {
        let workspace = read(&[
            ("lib/package.json", lib.clone()),
            // Nobody knows what this one takes.
            ("lib/nested/package.json", json!("{")),
            ("package.json", manifest.clone()),
        ]);
        assert_eq!(found(&workspace, "main.ts", "lib"), main, "{manifest}");
        let test = found(&workspace, "lib/nested/test.ts", "lib");
        assert_eq!(test, nested, "{manifest}");
    }
}

#[test]
fn two_packages_with_one_name_stay_unclear() {
    let workspace = read(&[
        (
            "package.json",
            json!({"workspaces":["lib/*"],"dependencies":{"a":"workspace:*"}}),
        ),
        ("lib/a/package.json", json!({"name":"a"})),
        ("lib/b/package.json", json!({"name":"a"})),
    ]);
    assert_eq!(found(&workspace, "x.ts", "a"), "unclear");
    assert!(workspace.offers("a"));
}

#[test]
fn a_workspace_has_the_folders_that_its_files_list() {
    let packages = |list: &str| json!(format!("packages:\n{list}"));
    let one = packages("  - lib/*\n  - '!lib/not'\n  - \"apps/**\"\n  - .hidden/*\n");
    let member = |name: &str| json!({"name":name,"exports":"./x.ts"});
    let mut files = vec![
        ("pnpm-workspace.yaml", one),
        ("package.json", json!({"workspaces":{"packages":["more"]}})),
    ];
    let folders = [
        ("lib/a", true),
        ("lib/not", false),
        ("lib/a/deep", false),
        ("apps/web/deep/er", true),
        ("apps/.b", false),
        ("apps/node_modules/c", false),
        (".hidden/d", true),
        ("more", true),
        ("other", false),
    ];
    let names: Vec<_> = folders
        .iter()
        .map(|(folder, _)| {
            let name = folder.replace(['/', '.'], "-");
            (format!("{folder}/package.json"), format!("x{name}"))
        })
        .collect();
    let takes: serde_json::Map<_, _> = names
        .iter()
        .map(|(_, name)| (name.clone(), json!("workspace:^")))
        .collect();
    files.push(("lib/user/package.json", json!({"dependencies":takes})));
    files.extend(
        names
            .iter()
            .map(|(path, name)| (path.as_str(), member(name))),
    );
    let workspace = read(&files);
    for ((folder, listed), (_, name)) in folders.iter().zip(&names) {
        let target = match listed {
            true => format!("{folder}/x.ts"),
            false => "closed".into(),
        };
        let target_found = found(&workspace, "lib/user/a.ts", name);
        assert_eq!(target_found, target, "{folder}");
    }
}

#[test]
fn a_list_that_nobody_can_read_leaves_every_name_unclear() {
    let member = |name: &str| json!({"name":name,"exports":"./x.ts"});
    for (yaml, own, other) in [
        ("packages: ['lib/*']", "lib/a/x.ts", "closed"),
        ("packages: ['lib/*', '(']", "lib/a/x.ts", "unclear"),
        ("packages: ['lib/*', '../*']", "lib/a/x.ts", "unclear"),
        // This one could have left the package out.
        ("packages: ['lib/*', '!(b)']", "unclear", "unclear"),
        ("packages: [", "unclear", "unclear"),
        ("onlyBuiltDependencies: []", "closed", "closed"),
    ] {
        let workspace = read(&[
            ("pnpm-workspace.yaml", json!(yaml)),
            (
                "package.json",
                json!({"dependencies":{"a":"workspace:*","b":"workspace:*"}}),
            ),
            ("lib/a/package.json", member("a")),
        ]);
        assert_eq!(found(&workspace, "x.ts", "a"), own, "{yaml}");
        assert_eq!(found(&workspace, "x.ts", "b"), other, "{yaml}");
    }
    // The nearest workspace counts, even if nobody knows what it has.
    for (yaml, target) in [("packages: ['*']", "closed"), ("packages: [", "unclear")] {
        let workspace = read(&[
            ("pnpm-workspace.yaml", json!("packages: ['**']")),
            ("in/pnpm-workspace.yaml", json!(yaml)),
            (
                "in/a/package.json",
                json!({"dependencies":{"b":"workspace:*"}}),
            ),
        ]);
        assert_eq!(found(&workspace, "in/a/x.ts", "b"), target, "{yaml}");
    }
    // Compiling patterns costs a lot.
    let list = vec!["a*b*c*/*"; 4_000];
    let workspace = read(&[
        (
            "package.json",
            json!({"workspaces":list,"dependencies":{"a":"workspace:*"}}),
        ),
        ("lib/package.json", member("a")),
    ]);
    assert_eq!(found(&workspace, "x.ts", "a"), "unclear");
    // All lists of a project share one limit.
    let list = |n: usize| json!(vec!["a".repeat(1_000); n]);
    for (n, target) in [(50, "closed"), (60, "unclear")] {
        let own = json!({"workspaces":list(10),"dependencies":{"x":"workspace:*"}});
        let workspace = read(&[
            ("a/package.json", json!({"workspaces":list(n)})),
            ("b/package.json", own),
        ]);
        assert_eq!(found(&workspace, "b/x.ts", "x"), target, "{n}");
    }
    // A search through the lists of many folders is costly too.
    let files = texts(&[
        ("pnpm-workspace.yaml", json!("packages: ['*']")),
        ("package.json", json!({"dependencies":{"a":"workspace:*"}})),
        ("b/package.json", member("b")),
    ]);
    for (budget, target) in [(2, "closed"), (1, "unclear")] {
        let mut workspace = Workspace::default();
        let lists = workspace.manifests(&files);
        workspace.join(&lists, budget);
        assert_eq!(found(&workspace, "x.ts", "a"), target, "{budget}");
    }
}

#[test]
fn the_nearest_manifest_with_a_name_decides() {
    let takes = |kind: &str, range: &str| json!({kind:{"a":range}});
    let mut files = vec![
        (
            "package.json",
            json!({"workspaces":["lib/*"],"devDependencies":{"a":"workspace:*"}}),
        ),
        ("lib/a/package.json", json!({"name":"a","exports":"./x.ts"})),
        ("lib/silent/package.json", json!({"name":"silent"})),
        ("lib/peer/package.json", takes("peerDependencies", "^1")),
        ("lib/npm/package.json", takes("dependencies", "^1")),
        (
            "lib/own/package.json",
            takes("optionalDependencies", "link:../../else"),
        ),
        (
            "lib/near/package.json",
            takes("dependencies", "file:../../else"),
        ),
        ("lib/far/package.json", takes("dependencies", "file:/a")),
        (
            "lib/both/package.json",
            json!({"devDependencies":{"a":"workspace:*"},"peerDependencies":{"a":"^1"}}),
        ),
        (
            "lib/none/package.json",
            takes("dependencies", "portal:./gone"),
        ),
        ("else/package.json", json!({"main":"b.js"})),
    ];
    let workspace = read(&files);
    for (file, target, elsewhere) in [
        ("lib/silent/src/x.ts", "lib/a/x.ts", false),
        ("lib/peer/x.ts", "lib/a/x.ts", true),
        ("lib/npm/x.ts", "nothing", true),
        ("lib/own/x.ts", "else/ as b.js", false),
        ("lib/near/x.ts", "else/ as b.js", false),
        ("lib/both/x.ts", "lib/a/x.ts", false),
        ("lib/far/x.ts", "nothing", true),
        ("lib/none/x.ts", "unclear", false),
        ("tools/x.ts", "lib/a/x.ts", false),
        // Its own exports come before what any manifest takes.
        ("lib/a/test/x.ts", "lib/a/x.ts", false),
    ] {
        assert_eq!(found(&workspace, file, "a"), target, "{file}");
        assert_eq!(workspace.elsewhere(file, "a/b"), elsewhere, "{file}");
    }
    // Only a package with exports can use its own name.
    let own = found(&workspace, "lib/silent/x.ts", "silent");
    assert_eq!(own, "nothing");
    files[0].1 = json!({"workspaces":["lib/*"]});
    let workspace = read(&files);
    assert_eq!(found(&workspace, "lib/peer/x.ts", "a"), "nothing");
    assert_eq!(found(&workspace, "lib/both/x.ts", "a"), "lib/a/x.ts");
    assert_eq!(found(&workspace, "lib/a/x.ts", "a"), "lib/a/x.ts");
}

#[test]
fn a_package_maps_its_own_private_names() {
    let imports = json!({
        "#db": "./src/db.ts",
        "#lib/*": {"types": "./types/*.d.ts", "default": "./src/*.ts"},
        "#dep": "react",
        "#gone": null,
    });
    let workspace = read(&[
        ("package.json", json!({"imports":imports})),
        ("inner/package.json", json!({})),
    ]);
    for (file, name, target) in [
        ("src/a.ts", "#db", "src/db.ts"),
        ("src/a.ts", "#lib/x", "src/x.ts types/x.d.ts"),
        ("src/a.ts", "#dep", "unclear"),
        ("src/a.ts", "#gone", "closed"),
        ("src/a.ts", "#other", "nothing"),
        ("src/a.ts", "db", "nothing"),
        ("inner/a.ts", "#db", "nothing"),
    ] {
        assert_eq!(found(&workspace, file, name), target, "{name} in {file}");
    }
}

#[test]
fn a_package_offers_what_it_names_and_not_each_of_its_files() {
    let exports =
        json!({".":"./a.ts","./each/*":"./each/*/index.ts","./*":"./src/*.ts","./no":null});
    let workspace = read(&[
        ("lib/a/package.json", json!({"name":"a","exports":exports})),
        ("lib/b/package.json", json!({"name":"@b/b"})),
        ("lib/c/package.json", json!("{")),
        // Old exports can offer a whole folder.
        (
            "lib/d/package.json",
            json!({"name":"d","exports":{"./src/":"./src/"}}),
        ),
    ]);
    for (name, offered) in [
        ("d/src/x", true),
        ("a", true),
        ("a/each/x", true),
        ("a/x", false),
        ("a/no", false),
        ("@b/b", true),
        ("@b/b/src/x", false),
        ("@b/c", false),
        ("c", false),
        ("#a", false),
    ] {
        assert_eq!(workspace.offers(name), offered, "{name}");
    }
}
