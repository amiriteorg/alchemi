//! Names in scripts that are no path. The settings of a project say where one
//! leads, and so do the manifests of its packages.
mod parts;

use parts::{Repo, command, finish};
use serde_json::{Value, json};

const LOST: &str = "change.missing-module";
const EXPORT: &str = "change.removed-export";

/// Commit a change and review it. The working tree, the commit, the gate and
/// a server have to agree about it.
fn change(repo: &Repo, files: &[(&str, &str)]) -> Value {
    changed(repo, files, &[])
}

fn changed(repo: &Repo, files: &[(&str, &str)], flags: &[&str]) -> Value {
    repo.commit(files);
    let review = |revisions: &[&str]| {
        let mut command = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["review", ".", "--format", "json"]);
        let (code, out, err) = finish(
            {
                command.args(revisions).args(flags);
                command
            },
            None,
        );
        let report: Value =
            serde_json::from_str(&out).unwrap_or_else(|_| panic!("exit {code}: {err}"));
        assert_eq!(code, i32::from(report["findings"] != json!([])));
        report
    };
    let working = review(&["--base", "HEAD~1"]);
    let committed = review(&["--base", "HEAD~1", "--head", "HEAD"]);
    for key in ["findings", "existing", "resolved", "impact"] {
        assert_eq!(working[key], committed[key], "{key}");
    }
    let gate = repo.gate(&[&["--base", "HEAD~1"], flags].concat());
    let tasks = gate["tasks"].as_array().unwrap().iter();
    let tasks: Vec<_> = tasks.map(place).collect();
    let list = committed["findings"].as_array().unwrap().iter();
    assert_eq!(list.map(place).collect::<Vec<_>>(), tasks, "{gate:#}");
    committed
}

fn place(issue: &Value) -> (&str, &str, u64) {
    let text = |key: &str| issue[key].as_str().unwrap();
    (text("rule"), text("file"), issue["line"].as_u64().unwrap())
}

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
    assert_eq!(found(&report), [(EXPORT, "packages/price/src/tax.ts", 1)]);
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
