//! Names in scripts that are no path. The settings of a project say where one
//! leads, and so do the manifests of its packages.
mod parts;

use parts::{Repo, change, changed, place};
use serde_json::{Value, json};

const LOST: &str = "change.missing-module";
const EXPORT: &str = "change.removed-export";

/// Every finding, but not that a module has no test.
fn found(report: &Value) -> Vec<(&str, &str, u64)> {
    let list = report["findings"].as_array().unwrap().iter();
    list.map(place)
        .filter(|(rule, ..)| *rule != "testing.no-import")
        .collect()
}

const SETTINGS: &str = r#"{
    // Shared by all projects.
    "compilerOptions": {"baseUrl": ".", "paths": {
        "@/*": ["./src/*"],
        "db": ["./src/data/client.ts"],
    }},
}"#;

/// One project that names its files by `paths` and by `baseUrl`.
fn aliases() -> Repo {
    Repo::new(&[
        ("tsconfig.base.json", SETTINGS),
        ("tsconfig.json", r#"{"extends":"./tsconfig.base.json"}"#),
        ("package.json", r#"{"dependencies":{"react":"^19.0.0"}}"#),
        ("src/price.ts", "export const price = 1;\n"),
        (
            "src/cart.tsx",
            "import { price } from '@/price';\nexport const cart = () => price;\n",
        ),
        ("src/data/client.ts", "export const client = 1;\n"),
        ("src/cart.test.ts", "import { cart } from 'src/cart';\n"),
        (
            "src/price.test.ts",
            "import React from 'react';\nimport type { price } from '@/price.js';\n",
        ),
        (
            "test/db.test.ts",
            "import 'db';\nconst typo = require('@/typo');\n",
        ),
    ])
}

#[test]
fn a_change_reaches_whoever_uses_it_under_another_name() {
    let repo = aliases();
    let report = change(&repo, &[("src/price.ts", "export const price = 2;\n")]);
    assert_eq!(found(&report), []);
    assert_eq!(report["impact"]["dependents"], json!(["src/cart.tsx"]));
    let tests = json!(["src/cart.test.ts", "src/price.test.ts"]);
    assert_eq!(report["impact"]["tests"], tests);
    let report = change(
        &repo,
        &[("src/data/client.ts", "export const client = 2;\n")],
    );
    assert_eq!(found(&report), []);
    assert_eq!(report["impact"]["tests"], json!(["test/db.test.ts"]));
}

#[test]
fn a_module_that_is_gone_is_missing_under_each_of_its_names() {
    let repo = aliases();
    let report = change(&repo, &[("src/price.ts", ""), ("src/data/client.ts", "")]);
    assert_eq!(
        found(&report),
        [
            (LOST, "src/cart.tsx", 1),
            (LOST, "src/price.test.ts", 2),
            (LOST, "test/db.test.ts", 1),
            (EXPORT, "src/data/client.ts", 1),
            (EXPORT, "src/price.ts", 1),
        ]
    );
    // Only a name without an extension leads to the index of a folder.
    let report = change(
        &repo,
        &[
            ("src/price/index.ts", "export const price = 1;\n"),
            ("src/data/client.ts", "export const client = 1;\n"),
        ],
    );
    assert_eq!(found(&report), []);
    let tests = json!(["src/cart.test.ts", "test/db.test.ts"]);
    assert_eq!(report["impact"]["tests"], tests);
}

#[test]
fn a_name_that_leads_nowhere_yet_is_no_finding() {
    let repo = aliases();
    let report = change(
        &repo,
        &[(
            "src/cart.tsx",
            "import '@/typo';\nimport 'db/gone';\nimport 'src/gone';\nimport '~/gone';\nimport '#gone';\nimport 'gone';\nimport '@/price';\nexport const cart = 1;\n",
        )],
    );
    assert_eq!(found(&report), []);
}

#[test]
fn settings_alone_can_lead_a_name_to_another_file() {
    let repo = aliases();
    repo.commit(&[
        ("lib/price.ts", "export const price = 3;\n"),
        ("lib/price.test.ts", "import './price';\n"),
    ]);
    let moved = SETTINGS.replace("./src/*", "./lib/*");
    let report = change(&repo, &[("tsconfig.base.json", &moved)]);
    assert_eq!(found(&report), []);
    let impact = &report["impact"];
    assert_eq!(impact["changed"], json!(["tsconfig.base.json"]));
    assert_eq!(impact["dependents"], json!(["src/cart.tsx"]));
    let tests = json!(["src/cart.test.ts", "src/price.test.ts"]);
    assert_eq!(impact["tests"], tests);
    let report = change(&repo, &[("lib/price.ts", "export const price = 4;\n")]);
    let tests = json!(["lib/price.test.ts", "src/cart.test.ts", "src/price.test.ts"]);
    assert_eq!(report["impact"]["tests"], tests);
    // A build can write anything into another folder, but no TypeScript.
    let moved = SETTINGS.replace("./src/*", "./gen/*");
    let report = change(&repo, &[("tsconfig.base.json", &moved)]);
    assert_eq!(found(&report), []);
    let moved = moved.replace("client.ts", "gone.ts");
    let report = change(&repo, &[("tsconfig.base.json", &moved)]);
    assert_eq!(found(&report), [(LOST, "test/db.test.ts", 1)]);
}

#[test]
fn each_file_follows_the_project_that_has_it() {
    let paths = |folder: &str| {
        format!(
            r#"{{"compilerOptions":{{"paths":{{"@/*":["./{folder}/*"]}}}},"include":["{folder}"]}}"#
        )
    };
    let references = r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.node.json"}]}"#;
    let repo = Repo::new(&[
        ("tsconfig.json", references),
        ("tsconfig.app.json", &paths("app")),
        ("tsconfig.node.json", &paths("node")),
        ("app/env.ts", "export const env = 1;\n"),
        ("app/a.test.ts", "import '@/env';\n"),
        ("node/env.ts", "export const env = 1;\n"),
        ("node/b.test.ts", "import '@/env';\n"),
    ]);
    let report = change(&repo, &[("app/env.ts", "export const env = 2;\n")]);
    assert_eq!(report["impact"]["tests"], json!(["app/a.test.ts"]));
    let report = change(&repo, &[("node/env.ts", "export const env = 2;\n")]);
    assert_eq!(report["impact"]["tests"], json!(["node/b.test.ts"]));
}

const PRICE: &str = r#"{
    "name": "@shop/price",
    "exports": {
        ".": {"types": "./dist/index.d.ts", "default": "./dist/index.js"},
        "./*": "./src/*.ts",
        "./secret": null
    }
}"#;
const APP: &str = r##"{
    "name": "app",
    "imports": {"#lib/*": "./src/lib/*.ts"},
    "dependencies": {"@shop/price": "workspace:^", "react": "^19.0.0"}
}"##;

/// A workspace whose packages use each other by name.
fn workspace() -> Repo {
    Repo::new(&[
        ("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n"),
        ("package.json", r#"{"private":true}"#),
        ("packages/price/package.json", PRICE),
        (
            "packages/price/tsconfig.json",
            r#"{"compilerOptions":{"rootDir":"src","outDir":"dist","declaration":true}}"#,
        ),
        (
            "packages/price/src/index.ts",
            "export { tax } from './tax';\n",
        ),
        ("packages/price/src/tax.ts", "export const tax = 1;\n"),
        ("packages/price/src/secret.ts", "export const secret = 1;\n"),
        (
            "packages/price/test/self.test.ts",
            "import '@shop/price';\nimport '@shop/price/secret';\n",
        ),
        ("packages/app/package.json", APP),
        (
            "packages/app/main.test.ts",
            "import { tax } from '@shop/price';\n",
        ),
        (
            "packages/app/tax.test.ts",
            "import { tax } from '@shop/price/tax';\n",
        ),
        (
            "packages/app/type.test.ts",
            "import type { tax } from '@shop/price';\n",
        ),
        ("packages/app/own.test.ts", "import '#lib/x';\n"),
        ("packages/app/src/lib/x.ts", "export const x = 1;\n"),
        ("other/a.test.ts", "import '@shop/price';\n"),
    ])
}

#[test]
fn a_package_is_what_its_manifest_offers() {
    let repo = workspace();
    let report = change(
        &repo,
        &[("packages/price/src/tax.ts", "export const tax = 2;\n")],
    );
    assert_eq!(found(&report), []);
    let tests = json!([
        "packages/app/main.test.ts",
        "packages/app/tax.test.ts",
        "packages/price/test/self.test.ts"
    ]);
    assert_eq!(report["impact"]["tests"], tests);
    let report = change(
        &repo,
        &[("packages/app/src/lib/x.ts", "export const x = 2;\n")],
    );
    assert_eq!(
        report["impact"]["tests"],
        json!(["packages/app/own.test.ts"])
    );
    let report = change(
        &repo,
        &[("packages/price/src/secret.ts", "export const secret = 2;\n")],
    );
    assert_eq!(report["impact"]["tests"], json!([]));
    // Types are part of a package as well.
    let report = change(
        &repo,
        &[
            ("packages/price/src/index.ts", ""),
            ("packages/app/src/lib/x.ts", ""),
        ],
    );
    assert_eq!(
        found(&report),
        [
            (LOST, "packages/app/main.test.ts", 1),
            (LOST, "packages/app/own.test.ts", 1),
            (LOST, "packages/app/type.test.ts", 1),
            (LOST, "packages/price/test/self.test.ts", 1),
            (EXPORT, "packages/app/src/lib/x.ts", 1),
            (EXPORT, "packages/price/src/index.ts", 1),
        ]
    );
}

#[test]
fn a_file_that_depends_on_who_runs_it_is_not_missing() {
    let repo = workspace();
    let both = r#"{"node":"./src/tax.node.ts","default":"./src/tax.web.ts"}"#;
    let report = change(
        &repo,
        &[
            (
                "packages/price/package.json",
                &PRICE.replace("null", &format!("null, \"./tax\": {both}")),
            ),
            ("packages/price/src/index.ts", "export const tax = 1;\n"),
            ("packages/price/src/tax.ts", ""),
            ("packages/price/src/tax.node.ts", "export const tax = 1;\n"),
            ("packages/price/src/tax.web.ts", "export const tax = 1;\n"),
        ],
    );
    assert_eq!(found(&report), []);
}

/// The lines of the names that a file has lost.
fn lost(report: &Value, file: &str) -> Vec<u64> {
    let list = found(report).into_iter();
    list.map(|(rule, path, line)| {
        assert_eq!((rule, path), (EXPORT, file), "{report:#}");
        line
    })
    .collect()
}

/// The same as `change`, but always on top of the first commit.
fn instead(repo: &Repo, files: &[(&str, &str)]) -> Value {
    let first = repo.git(&["rev-list", "--max-parents=0", "HEAD"]);
    repo.git(&["reset", "-q", "--hard", &first]);
    change(repo, files)
}

const CART: &str = "import { tax } from './tax';\nexport const total = (n) => n + tax(n);\nexport function empty() {\n  return [];\n}\nexport default total;\n";

#[test]
fn a_split_module_keeps_the_names_that_an_import_still_finds() {
    let repo = Repo::new(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
        ),
        ("src/tax.ts", "export const tax = (n) => 1;\n"),
        ("src/cart.ts", CART),
        (
            "src/use.ts",
            "import cart, { empty, total } from './cart';\n",
        ),
    ]);
    let total = "import { tax } from '../tax';\nexport const total = (n) => n + tax(n);\n";
    let empty = "export const { empty } = { empty: () => [] };\nexport default empty;\n";
    let split = |index: &str| {
        instead(
            &repo,
            &[
                ("src/cart.ts", ""),
                ("src/cart/total.ts", total),
                ("src/cart/empty.ts", empty),
                ("src/cart/index.ts", index),
            ],
        )
    };
    let names = "export { total, total as default } from './total';\n";
    for (index, lines) in [
        ("export { empty } from './empty';", vec![]),
        ("export * from './empty.js';", vec![]),
        ("export * from '@/cart/empty';", vec![]),
        ("export * from './index';\nexport * from './empty';", vec![]),
        ("import { empty } from './empty';", vec![3]),
        (
            "export * from './total';\nexport * from './index';",
            vec![3],
        ),
    ] {
        let report = split(&format!("{names}{index}\n"));
        assert_eq!(lost(&report, "src/cart.ts"), lines, "{index}");
    }
    // A star hands on every name but the default.
    let report = split("export * from './total';\nexport * from './empty';\n");
    assert_eq!(lost(&report, "src/cart.ts"), [6]);
    // The other way round, and with another ending.
    let text = CART.replace("./tax", "../tax");
    let repo = Repo::new(&[("src/cart/index.js", &text)]);
    let rest = "export const total = 1;\nexport default total;\n";
    for place in ["src/cart.tsx", "src/cart/index.ts"] {
        let report = instead(&repo, &[("src/cart/index.js", ""), (place, rest)]);
        assert_eq!(lost(&report, "src/cart/index.js"), [3], "{place}");
    }
    let types = "export interface Side { long: number }\nexport interface Area { wide: number }\n";
    let repo = Repo::new(&[("src/shape.d.ts", types)]);
    let side = ("src/shape.ts", "export interface Side { short: number }\n");
    let report = instead(&repo, &[("src/shape.d.ts", ""), side]);
    assert_eq!(lost(&report, "src/shape.d.ts"), [2]);
}

#[test]
fn a_name_that_left_its_file_is_lost_wherever_it_went() {
    let ui = "export const size = 1;\nexport const wide = size > 1;\n";
    let more = format!("{ui}export const tall = 2;\n");
    let repo = Repo::new(&[
        ("src/ui.ts", ui),
        ("src/theme.ts", "export const dark = true;\n"),
    ]);
    // No import of the old path finds the new one.
    let moved = ("src/style.ts", more.as_str());
    let own = ("src/ui.ts", "export const light = false;\n");
    let report = instead(&repo, &[own, moved]);
    assert_eq!(lost(&report, "src/ui.ts"), [1, 2]);
    // The same if the old path is a link to something else.
    #[cfg(unix)]
    {
        let first = repo.git(&["rev-list", "--max-parents=0", "HEAD"]);
        repo.git(&["reset", "-q", "--hard", &first]);
        let path = repo.path().join("src/ui.ts");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("theme.ts", &path).unwrap();
        let report = change(&repo, &[moved]);
        assert_eq!(lost(&report, "src/ui.ts"), [1, 2]);
    }
}

#[test]
fn a_name_counts_as_lost_if_nobody_can_see_it() {
    let repo = Repo::new(&[
        ("src/ui.ts", "export const size = 1;\n"),
        ("shop/ui.py", "def size(): pass\n"),
    ]);
    for (file, text) in [
        ("src/ui.ts", "export * from 'react';\n"),
        ("src/ui.ts", "export * from './gone';\n"),
        ("src/ui.ts", "export = { size: 1 };\n"),
        ("src/ui.ts", "module.exports = { size: 1 };\n"),
        ("shop/ui.py", "from tkinter import *\n"),
        ("shop/ui.py", "def __getattr__(name): return 1\n"),
    ] {
        let report = instead(&repo, &[(file, text)]);
        let list = found(&report);
        assert!(list.contains(&(EXPORT, file, 1)), "{text} {list:?}");
    }
}

#[test]
fn a_file_can_move_over_another_one_or_into_a_test_folder() {
    let page = "import { size } from '../src/ui';\nexport const wide = size > 1;\nexport default () => wide;\n";
    let repo = Repo::new(&[
        ("src/ui.ts", "export const size = 1;\n"),
        ("docs/a_new.py", "def a(b: int | None): pass\n"),
        ("docs/a.py", "def a(b: Optional[int]): pass\n"),
        ("e2e/page.ts", page),
    ]);
    // The other file had the same name before, but not the same text.
    let new = "def a(b: int | None): pass\n";
    let report = instead(&repo, &[("docs/a_new.py", ""), ("docs/a.py", new)]);
    assert_eq!(found(&report), []);
    let other = "def a(b: str | None): pass\n";
    let report = instead(&repo, &[("docs/a_new.py", ""), ("docs/a.py", other)]);
    assert_eq!(found(&report), [(EXPORT, "docs/a_new.py", 1)]);
    let inside = page.replace("../src", "../../src");
    let report = instead(&repo, &[("e2e/page.ts", ""), ("test/e2e/page.ts", &inside)]);
    let list = found(&report);
    assert!(list.iter().all(|(rule, ..)| *rule != EXPORT), "{list:?}");
}

#[test]
fn a_python_module_keeps_a_name_that_it_only_imports() {
    let store = "import os\n\ndef load(path): return os.read(path)\n\ndef save(path): pass\n";
    let repo = Repo::new(&[
        ("shop/__init__.py", "# Shop.\n"),
        ("shop/store.py", store),
        ("shop/use.py", "from shop.store import load, save\n"),
    ]);
    // Both are written again, so neither file is the old one in a new place.
    let load = "def load(path): return path.read_text()\n";
    let save = "def save(path): path.touch()\n\ndef _save(path): pass\n";
    for (module, lines) in [
        ("from .load import load\nfrom .save import save\n", vec![]),
        ("from shop.load import *\nfrom .save import *\n", vec![]),
        ("from .load import load\nsave = load\n", vec![]),
        (
            "from .load import load as _load\nfrom .save import _save as save\n",
            vec![3],
        ),
        ("from . import load as loader, save\n", vec![3]),
    ] {
        let parts = [("shop/load.py", load), ("shop/save.py", save)];
        let kept = [&[("shop/store.py", module)], &parts[..]].concat();
        let report = instead(&repo, &kept);
        assert_eq!(lost(&report, "shop/store.py"), lines, "{module}");
        // A package takes the place of the module in the same way.
        let inside = module.replace("from .", "from ..");
        let package = ("shop/store/__init__.py", inside.as_str());
        let report = instead(
            &repo,
            &[&[("shop/store.py", ""), package], &parts[..]].concat(),
        );
        assert_eq!(lost(&report, "shop/store.py"), lines, "{inside}");
    }
    let repo = Repo::new(&[
        ("shop/__init__.py", "# Shop.\n"),
        ("shop/store/__init__.py", store),
    ]);
    let module = [("shop/store/__init__.py", ""), ("shop/store.py", load)];
    let report = instead(&repo, &module);
    assert_eq!(lost(&report, "shop/store/__init__.py"), [5]);
}

#[test]
fn a_package_leaves_the_workspace_with_its_folder() {
    let repo = workspace();
    let list = "packages:\n  - packages/app\n";
    let report = change(&repo, &[("pnpm-workspace.yaml", list)]);
    let impact = &report["impact"];
    assert_eq!(impact["changed"], json!(["pnpm-workspace.yaml"]));
    // Its own name still counts inside.
    let tests = json!(["packages/app/main.test.ts", "packages/app/tax.test.ts"]);
    assert_eq!(impact["tests"], tests);
    let lost = [
        (LOST, "packages/app/main.test.ts", 1),
        (LOST, "packages/app/tax.test.ts", 1),
        (LOST, "packages/app/type.test.ts", 1),
    ];
    assert_eq!(found(&report), lost);
    // Nobody can tell what this list means, so it is no finding.
    repo.commit(&[("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n")]);
    let list = "packages: *folders\n";
    let report = change(&repo, &[("pnpm-workspace.yaml", list)]);
    assert_eq!(found(&report), []);
    assert_eq!(report["impact"]["tests"], tests);
}

#[test]
fn a_package_from_a_registry_is_not_the_one_next_door() {
    let repo = workspace();
    let report = change(
        &repo,
        &[(
            "packages/app/package.json",
            &APP.replace("workspace:^", "^1.0.0"),
        )],
    );
    assert_eq!(found(&report), []);
    let tests = json!(["packages/app/main.test.ts", "packages/app/tax.test.ts"]);
    assert_eq!(report["impact"]["tests"], tests);
    let report = change(
        &repo,
        &[("packages/price/src/tax.ts", "export const tax = 2;\n")],
    );
    let own = json!(["packages/price/test/self.test.ts"]);
    assert_eq!(report["impact"]["tests"], own);
}

#[test]
fn a_file_that_only_exists_is_not_missing() {
    let repo = aliases();
    let two = SETTINGS.replace(r#"["./src/*"]"#, r#"["./src/*", "./vendor/*"]"#);
    repo.commit(&[("tsconfig.base.json", &two)]);
    let vendor = ("vendor/price.ts", "export const price = ;\n");
    let report = changed(
        &repo,
        &[("src/price.ts", ""), vendor],
        &["--exclude", "vendor"],
    );
    assert_eq!(found(&report), [(EXPORT, "src/price.ts", 1)]);
}
