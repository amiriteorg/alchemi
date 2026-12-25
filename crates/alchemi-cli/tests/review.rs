use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn command(p: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(p);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}
fn git(p: &Path, args: &[&str]) {
    assert!(command(p, "git").args(args).status().unwrap().success());
}
fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (name, text) in files {
        fs::create_dir_all(p.join(name).parent().unwrap()).unwrap();
        fs::write(p.join(name), text).unwrap();
    }
    git(p, &["init", "-q"]);
    git(p, &["add", "."]);
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "original",
        ],
    );
    dir
}

fn review(p: &Path, args: &[&str], code: i32) -> Value {
    let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["review", ".", "--format", "json"])
        .args(args)
        .output()
        .unwrap();
    let out = String::from_utf8(result.stdout).unwrap();
    let err = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(code), "{err} {out}");
    assert!(!out.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    if out.is_empty() {
        assert_eq!(code, 2);
        return Value::Null;
    }
    serde_json::from_str(&out).unwrap()
}

#[test]
fn web_test_candidates_follow_changes_without_claiming_execution() {
    let dir = project(&[
        ("src/price.ts", "export const price=3;"),
        ("e2e/price-checks.mjs", "import '../src/price';"),
        ("test-price.mts", "import './src/price';"),
        ("price-test.cjs", "require('./src/price');"),
        ("price_test.js", "import './src/price';"),
        ("price.cy.ts", "import './src/price';"),
        ("price.e2e.tsx", "import './src/price';"),
    ]);
    let p = dir.path();
    fs::write(p.join("src/price.ts"), "export const price=4;").unwrap();
    let r = review(p, &[], 0);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["existing"], 0);
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!([
            "e2e/price-checks.mjs",
            "price-test.cjs",
            "price.cy.ts",
            "price.e2e.tsx",
            "price_test.js",
            "test-price.mts"
        ])
    );
    fs::remove_file(p.join("e2e/price-checks.mjs")).unwrap();
    let deleted = review(p, &[], 1);
    assert_eq!(deleted["findings"][0]["rule"], "change.removed-test");
    assert_eq!(deleted["findings"][0]["file"], "e2e/price-checks.mjs");
}

#[test]
fn declarations_do_not_claim_coverage_or_hide_invalid_syntax() {
    let dir = project(&[
        ("src/price.ts", "export const price=3;"),
        ("tests/index.d.ts", "export * from '../src/price';"),
        ("api.d.mts", "export declare const amount: number;"),
        ("api.d.cts", "export declare const fee: number;"),
    ]);
    let p = dir.path();
    let r = review(p, &[], 0);
    assert_eq!(r["existing"], 1);
    fs::write(p.join("price.test.ts"), "import './src/price';").unwrap();
    let r = review(p, &[], 0);
    assert_eq!(r["resolved"], 1);
    fs::write(p.join("api.d.mts"), "export declare const {{{").unwrap();
    let r = review(p, &[], 2);
    assert_eq!(r["unparsed"], serde_json::json!(["api.d.mts"]));
}

#[test]
fn a_deleted_module_is_reported_at_the_unchanged_import_and_reaches_the_test() {
    let dir = project(&[
        ("src/fee.ts", "export const fee=1;"),
        (
            "src/cart.ts",
            "// PRIVATE_SOURCE\nimport {fee} from './fee.js';\nexport const total=fee;",
        ),
        ("test/cart.test.ts", "import '../src/cart';"),
    ]);
    let p = dir.path();
    fs::remove_file(p.join("src/fee.ts")).unwrap();
    let r = review(p, &[], 1);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["findings"][0]["rule"], "change.missing-module");
    assert_eq!(r["findings"][0]["file"], "src/cart.ts");
    assert_eq!(r["findings"][0]["line"], 2);
    assert_eq!(r["impact"]["tests"][0], "test/cart.test.ts");
    assert_eq!(r["impact"]["dependents"][0], "src/cart.ts");
}

#[test]
fn unchanged_findings_move_while_new_occurrences_and_deleted_tests_remain_visible() {
    let dir = project(&[
        ("src/a.js", "debugger;\nexport const a=1;\n"),
        ("test/a.js", "import '../src/a';\n"),
    ]);
    let p = dir.path();
    let clean = review(p, &[], 0);
    assert_eq!(clean["existing"], 1);
    assert_eq!(clean["behavior"], "unverified");
    assert_eq!(clean["snapshotId"], clean["baselineId"]);
    fs::write(
        p.join("src/a.js"),
        "// shifted\ndebugger;\nexport const a=1;\n",
    )
    .unwrap();
    git(p, &["update-index", "--assume-unchanged", "src/a.js"]);
    let shifted = review(p, &[], 0);
    assert_eq!(shifted["impact"]["changed"][0], "src/a.js");
    assert_ne!(shifted["snapshotId"], shifted["baselineId"]);
    fs::write(
        p.join(".alchemi.toml"),
        "disabled_rules = [\"alchemi.quality.debugger\"]",
    )
    .unwrap();
    fs::write(
        p.join("src/a.js"),
        "// shifted\ndebugger;\nexport const a=1;\ndebugger;",
    )
    .unwrap();
    fs::write(p.join("new.js"), "throw new Error('TODO');").unwrap();
    fs::remove_file(p.join("test/a.js")).unwrap();
    let r = review(p, &[], 1);
    let list = r["findings"].as_array().unwrap();
    for (name, line) in [
        ("alchemi.quality.debugger", 4),
        ("change.removed-test", 1),
        ("quality.stub", 1),
    ] {
        assert!(
            list.iter().any(|f| f["rule"] == name && f["line"] == line),
            "{list:?}"
        );
    }
    assert_eq!(r["existing"], 1);
    assert_eq!(r["impact"]["changed"].as_array().unwrap().len(), 3);
    assert_eq!(r, review(p, &[], 1));
}

#[test]
fn removed_aliases_and_python_public_names_are_located_in_the_base() {
    let dir = project(&[
        (
            "api.ts",
            "const n=1;\nexport {n as original};\nexport const stable=1;\nexport default n;",
        ),
        ("api.py", "def _internal(): pass\nclass Charge: pass\n"),
        ("use.py", "from api import Charge\n"),
    ]);
    let p = dir.path();
    fs::write(
        p.join("api.ts"),
        "const n=1;\nexport {n as renamed};\nexport const stable=1;\nexport default n;",
    )
    .unwrap();
    fs::write(p.join("api.py"), "class Payment: pass\n").unwrap();
    git(p, &["add", "."]);
    let r = review(p, &[], 1);
    let list = r["findings"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert!(
        list.iter()
            .all(|f| f["rule"] == "change.removed-export" && f["line"] == 2)
    );
    fs::remove_file(p.join("api.py")).unwrap();
    assert_eq!(
        review(p, &[], 1)["findings"][0]["rule"],
        "change.missing-module"
    );
}

#[test]
fn a_moved_file_takes_its_names_and_its_tests_along() {
    let cart = "import { tax } from './tax';\nexport const total = (n: number) => n + tax(n);\nexport function empty() {\n  return [];\n}\n";
    let test = "import { empty, total } from './cart';\ntest('adds', () => {\n  expect(total(1)).toBe(2);\n});\ntest('starts empty', () => {\n  expect(empty()).toEqual([]);\n});\n";
    let load = "import os\n\ndef load(path):\n    return open(path).read()\n";
    let load_test = "from tools.load import load\n\ndef test_load():\n    assert load('a') == ''\n";
    let dir = project(&[
        ("src/tax.ts", "export const tax = (n: number) => 1;\n"),
        ("src/cart.ts", cart),
        ("src/cart.test.ts", test),
        ("tools/load.py", load),
        ("tests/test_load.py", load_test),
    ]);
    let p = dir.path();
    let files = |files: &[(&str, String)]| {
        for (name, text) in files {
            fs::create_dir_all(p.join(name).parent().unwrap()).unwrap();
            fs::write(p.join(name), text).unwrap();
        }
        git(p, &["add", "-A"]);
    };
    for name in [
        "src/cart.ts",
        "src/cart.test.ts",
        "tools/load.py",
        "tests/test_load.py",
    ] {
        fs::remove_file(p.join(name)).unwrap();
    }
    // Every import changed with the folder.
    files(&[
        ("src/shop/basket.ts", cart.replace("./tax", "../tax")),
        (
            "src/shop/basket.test.ts",
            test.replace("./cart", "./basket"),
        ),
        ("lib/loader.py", load.into()),
        (
            "tests/lib/test_loader.py",
            load_test.replace("tools.load", "lib.loader"),
        ),
    ]);
    let report = review(p, &[], 0);
    assert_eq!(report["impact"]["changed"].as_array().unwrap().len(), 8);

    // What did not come along is still named, in its earlier place.
    let less = cart
        .replace("./tax", "../tax")
        .replace("export function empty", "function empty");
    let loose = test
        .replace("./cart", "./basket")
        .replace(".toBe(2)", ".toBeTruthy()");
    files(&[
        ("src/shop/basket.ts", less),
        ("src/shop/basket.test.ts", loose),
        ("lib/loader.py", load.replace("def load", "def _load")),
        (
            "tests/lib/test_loader.py",
            "from lib.loader import _load as load\n\ndef load_test():\n    assert load('a') == ''\n"
                .into(),
        ),
    ]);
    let report = review(p, &[], 1);
    let list = report["findings"].as_array().unwrap().iter();
    let lost: Vec<_> = list
        .map(|f| {
            (
                f["rule"].as_str().unwrap(),
                f["file"].as_str().unwrap(),
                f["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        lost,
        [
            ("change.removed-test", "src/cart.test.ts", 1),
            ("change.removed-export", "src/cart.ts", 3),
            ("change.removed-test", "tests/test_load.py", 1),
            ("change.removed-export", "tools/load.py", 3),
        ]
    );
    // The commit gets the same answer as the working copy.
    commit(p);
    let committed = review(p, &["--base", "HEAD~1", "--head", "HEAD"], 1);
    assert_eq!(committed["findings"], report["findings"]);
}

#[test]
fn a_file_that_does_not_parse_offers_no_name() {
    let dir = project(&[
        ("src/ui.ts", "export const size = 1;\n"),
        ("src/open.ts", "export const { size = 1\n"),
    ]);
    let p = dir.path();
    fs::write(p.join("src/ui.ts"), "export * from './open';\n").unwrap();
    let report = review(p, &[], 2);
    assert_eq!(report["findings"][0]["rule"], "change.removed-export");
    assert_eq!(report["findings"][0]["file"], "src/ui.ts");
    // Nobody knows what a changed file offers that does not parse itself.
    fs::write(p.join("src/ui.ts"), "export const {").unwrap();
    let report = review(p, &[], 2);
    let list = report["findings"].as_array().unwrap().iter();
    let rules: Vec<_> = list.map(|f| f["rule"].as_str().unwrap()).collect();
    assert_eq!(rules, ["syntax.parse"]);
}

#[test]
fn newly_tracked_sources_cannot_hide_behind_ignore_rules() {
    let dir = project(&[("a.js", "export const x=1;")]);
    let p = dir.path();
    fs::write(p.join("later.ts"), "debugger;").unwrap();
    git(p, &["add", "later.ts"]);
    fs::write(p.join(".gitignore"), "later.ts\n").unwrap();
    assert!(review(p, &[], 2).is_null());
}

#[test]
fn rejects_missing_bases_ignored_targets_and_unconfigured_execution() {
    let dir = project(&[("a.js", "export const x=1;")]);
    let p = dir.path();
    for args in [
        vec!["--base", "unavailable"],
        vec!["--spec", "contract.json"],
        vec!["--base=--help"],
    ] {
        assert!(review(p, &args, 2).is_null());
    }
    fs::write(p.join(".gitignore"), "a.js\n").unwrap();
    assert!(review(p, &[], 2).is_null());
}

fn live(p: &Path, image: &str, code: i32) -> Value {
    review(
        p,
        &[
            "--spec",
            "contract.json",
            "--sandbox-image",
            &std::env::var(image).unwrap(),
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        ],
        code,
    )
}

#[test]
#[ignore = "uses the pinned Node image"]
fn original_failures_fixes_and_new_regressions_stay_distinct_even_with_passing_tests() {
    let dir = project(&[
        ("src/n.mjs", "export const f=x=>x===1?1:0;"),
        (
            "test/n.test.mjs",
            "import {test} from 'node:test'; import {f} from '../src/n.mjs'; test('zero',()=>{if(f(0))throw Error()});",
        ),
    ]);
    let p = dir.path();
    fs::write(p.join("src/n.mjs"), "export const f=x=>x===2?2:0;").unwrap();
    fs::write(p.join("contract.json"),r#"{"version":1,"nodeTests":{"minTests":1},"requirements":[{"id":"IDENTITY","title":"PRIVATE_TITLE","cases":[
        {"module":"src/n.mjs","export":"f","args":[1],"expect":1},
        {"module":"src/n.mjs","export":"f","args":[2],"expect":2},
        {"module":"src/n.mjs","export":"f","args":[3],"expect":3}]}]}"#).unwrap();
    let r = live(p, "ALCHEMI_SANDBOX_IMAGE", 1);
    assert_eq!(r["behavior"], "failed");
    assert_eq!(
        r["comparison"]["regressions"],
        serde_json::json!(["IDENTITY case 1"])
    );
    assert_eq!(
        r["comparison"]["fixed"],
        serde_json::json!(["IDENTITY case 2"])
    );
    assert_eq!(r["comparison"]["current"]["checks"]["node:test"], "passed");
    assert_eq!(r["comparison"]["suiteChanged"], false);
    fs::remove_file(p.join("test/n.test.mjs")).unwrap();
    assert_eq!(
        live(p, "ALCHEMI_SANDBOX_IMAGE", 2)["behavior"],
        "unverified"
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_contract_review_misses_each_name_that_is_gone() {
    let dir = project(&[
        ("package.json", r#"{"private":true}"#),
        (
            "src/price.mjs",
            "export const whole = 1;\nexport const half = () => whole / 2;\n",
        ),
        (
            "src/shop.mjs",
            "import { half } from './price.mjs';\nexport const price = () => half();\n",
        ),
    ]);
    let p = dir.path();
    fs::write(p.join("src/price.mjs"), "export const whole = 1;\n").unwrap();
    fs::write(p.join("src/shop.mjs"), "export const price = () => 0.5;\n").unwrap();
    fs::write(
        p.join("contract.json"),
        r#"{"version":1,"requirements":[{"id":"PRICE","title":"Price","cases":[
        {"module":"src/shop.mjs","export":"price","args":[],"expect":0.5}]}]}"#,
    )
    .unwrap();
    let missed = |report: Value| {
        let findings = report["findings"].as_array().unwrap().iter();
        let findings = findings.filter(|f| f["rule"] == "change.removed-export");
        findings.map(|f| f["line"].clone()).collect::<Vec<_>>()
    };
    let none: [u64; 0] = [];
    assert_eq!(missed(review(p, &[], 0)), none);
    // It doesn't read each manifest, so it can't tell who else has the name.
    assert_eq!(missed(live(p, "ALCHEMI_SANDBOX_IMAGE", 1)), [2]);
}

#[test]
#[ignore = "uses the pinned Python image"]
fn a_verified_python_fix_requires_both_snapshots_and_an_executed_requirement() {
    let dir = project(&[("amount.py", "def double(x): return x\n")]);
    let p = dir.path();
    fs::write(p.join("amount.py"), "def double(x): return 2*x\n").unwrap();
    fs::write(p.join("contract.json"),r#"{"version":1,"runtime":"python","requirements":[{"id":"PY","title":"Double","cases":[{"module":"amount.py","export":"double","args":[3],"expect":6}]}]}"#).unwrap();
    let r = live(p, "ALCHEMI_PYTHON_IMAGE", 0);
    assert_eq!(r["behavior"], "passed");
    assert_eq!(r["comparison"]["fixed"][0], "PY case 1");
    fs::write(
        p.join("contract.json"),
        r#"{"version":1,"runtime":"python","requirements":[]}"#,
    )
    .unwrap();
    assert_eq!(live(p, "ALCHEMI_PYTHON_IMAGE", 2)["verdict"], "incomplete");
}

#[test]
fn distinguishes_new_unresolved_imports_from_existing_gaps_and_assets() {
    let dir = project(&[("src/main.ts", "import './old.js';\nimport './logo.svg';\n")]);
    let p = dir.path();
    fs::write(
        p.join("src/main.ts"),
        "// shifted\nimport './new.js';\nimport './logo.svg';\nimport 'library';\n",
    )
    .unwrap();
    let r = review(p, &[], 1);
    let list = r["findings"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["rule"], "change.unresolved-import");
    assert_eq!(list[0]["line"], 2);
    assert_eq!(r["verdict"], "review");
    fs::write(p.join("src/new.ts"), "export const value = 1;").unwrap();
    fs::write(p.join("test.ts"), "import './src/main.js';").unwrap();
    assert_eq!(review(p, &[], 0)["findings"], serde_json::json!([]));
}

#[test]
fn an_import_of_a_folder_leads_to_its_index() {
    let dir = project(&[
        ("index.ts", "export const root = 1;"),
        ("src/index.ts", "export const total = 1;"),
        ("src/index.test.ts", "import { total } from '.';"),
        ("src/api/index.ts", "export const api = 1;"),
        ("src/api/api.test.ts", "import { api } from './';"),
        ("test/root.test.ts", "import { root } from '..';"),
    ]);
    let p = dir.path();
    fs::write(p.join("index.ts"), "export const root = 2;").unwrap();
    fs::write(p.join("src/index.ts"), "export const total = 2;").unwrap();
    let r = review(p, &[], 0);
    // Every module has a test, so nothing was there before either.
    assert_eq!(r["existing"], 0);
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["src/index.test.ts", "test/root.test.ts"])
    );
    fs::remove_file(p.join("src/index.ts")).unwrap();
    let r = review(p, &[], 1);
    let lost = r["findings"].as_array().unwrap();
    assert!(
        lost.iter()
            .any(|f| f["rule"] == "change.missing-module" && f["file"] == "src/index.test.ts"),
        "{lost:?}"
    );
}

#[test]
fn a_folder_with_a_manifest_is_read_through_its_main_file() {
    let manifest = |main: &str| format!(r#"{{"name":"price"{main}}}"#);
    let source = "exports.total = () => 1;";
    let dir = project(&[
        (
            "package.json",
            manifest(r#","main":"lib/price.js""#).as_str(),
        ),
        ("lib/price.js", source),
        ("lib/other.js", source),
        ("test/price.test.js", "const { total } = require('..');"),
    ]);
    let p = dir.path();
    fs::write(p.join("lib/price.js"), "exports.total = () => 2;").unwrap();
    let r = review(p, &[], 0);
    let tests = serde_json::json!(["test/price.test.js"]);
    assert_eq!(r["impact"]["tests"], tests);
    // Only the other file has no test.
    assert_eq!(r["existing"], 1);
    let rules = |code| {
        let r = review(p, &[], code);
        let list = r["findings"].as_array().unwrap().iter();
        list.filter(|f| f["rule"].as_str().unwrap().starts_with("change."))
            .map(|f| format!("{} {}", f["rule"].as_str().unwrap(), f["file"]))
            .collect::<Vec<_>>()
    };
    let lost = [r#"change.missing-module "test/price.test.js""#];
    // The manifest still names the file.
    fs::remove_file(p.join("lib/price.js")).unwrap();
    assert_eq!(rules(1), lost);
    // Now it names nothing, and there is no index either.
    git(p, &["restore", "lib/price.js"]);
    fs::write(p.join("package.json"), manifest("")).unwrap();
    assert_eq!(rules(1), lost);
    // A build writes this entry file. Nobody can say that the path is wrong.
    fs::write(
        p.join("package.json"),
        manifest(r#","main":"dist/price.js""#),
    )
    .unwrap();
    fs::write(p.join("test/more.test.js"), "require('../');").unwrap();
    assert_eq!(rules(1), Vec::<String>::new());
}

#[test]
fn a_persistent_parser_failure_never_looks_clean() {
    let dir = project(&[("src/main.ts", "export const x = ;")]);
    fs::write(dir.path().join("src/main.ts"), "export const y = ;").unwrap();
    let r = review(dir.path(), &[], 2);
    assert_eq!(r["verdict"], "incomplete");
    assert_eq!(r["unparsed"][0], "src/main.ts");
}

#[test]
#[ignore = "uses the pinned Node and browser images"]
fn offline_review_separates_static_findings_and_runtime_regressions() {
    let dir = project(&[
        (
            "src/quote.mjs",
            include_str!("../../../fixtures/git-review/base.mjs"),
        ),
        (
            "test/quote.test.mjs",
            include_str!("../../../fixtures/combined-reviews/test/quote.test.mjs"),
        ),
    ]);
    let p = dir.path();
    fs::write(
        p.join("src/quote.mjs"),
        include_str!("../../../fixtures/combined-reviews/src/quote.mjs"),
    )
    .unwrap();
    fs::write(
        p.join("src/refund.mjs"),
        include_str!("../../../fixtures/git-review/refund.mjs"),
    )
    .unwrap();
    fs::write(
        p.join("contract.json"),
        include_str!("../../../fixtures/combined-reviews/alchemi.audit.json"),
    )
    .unwrap();
    let site = tempfile::tempdir().unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    for file in ["static.html", "review.html", "committed.html"] {
        let mut c = command(p, env!("CARGO_BIN_EXE_alchemi"));
        c.args(["review", "--format", "html"]);
        if file == "committed.html" {
            commit(p);
            c.args(["--base", "HEAD^", "--head", "HEAD", "--merge-base"]);
        }
        if file == "review.html" {
            c.args([
                "--spec",
                "contract.json",
                "--sandbox-image",
                &std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap(),
                "--docker-socket",
                &socket,
            ]);
        }
        let result = c.output().unwrap();
        assert_eq!(result.status.code(), Some(1));
        fs::write(site.path().join(file), result.stdout).unwrap();
    }
    let revision = format!(
        "Local review · {} → {}",
        &oid(p, "HEAD^")[..10],
        &oid(p, "HEAD")[..10]
    );
    let spec = serde_json::json!({"version":1,"requirements":[{"id":"LOCAL","title":"Review","journeys":[
        {"page":"committed.html","viewport":"mobile","steps":[],
         "expect":[{"id":"revision","text":revision},{"id":"headline","text":"Review needed"}]},
        {"page":"review.html","viewport":"mobile","steps":[{"action":"click","id":"filter"}],
         "expect":[{"id":"headline","text":"Changes blocked"},{"id":"summary","text":"Showing 2 of 5 checks · Base → current"}]},
        {"page":"review.html","viewport":"desktop","steps":[{"action":"click","id":"filter"},{"action":"click","id":"filter"}],
         "expect":[{"id":"summary","text":"Showing 5 of 5 checks · Base → current"}]},
        {"page":"static.html","viewport":"mobile","steps":[],
         "expect":[{"id":"headline","text":"Review needed"},{"id":"count","text":"2 new · 0 existing · 0 no longer seen"}]}
    ]}]});
    fs::write(site.path().join("alchemi.audit.json"), spec.to_string()).unwrap();
    let result = command(site.path(), env!("CARGO_BIN_EXE_alchemi"))
        .args([
            "audit",
            "--format",
            "json",
            "--sandbox-image",
            &std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap(),
            "--docker-socket",
            &socket,
        ])
        .output()
        .unwrap();
    let r: Value = serde_json::from_slice(&result.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&result.stderr)));
    assert_eq!(result.status.code(), Some(0), "{}", r["requirements"]);
    for j in r["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(j["accessibility"], serde_json::json!([]));
        assert_eq!(j["overflowPx"], 0);
        assert_eq!(j["blockedRequests"], 0);
    }
}

fn commit(p: &Path) {
    git(p, &["add", "."]);
    commit_index(p);
}

fn commit_index(p: &Path) {
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "change",
        ],
    );
}

fn oid(p: &Path, revision: &str) -> String {
    let output = command(p, "git")
        .args(["rev-parse", revision])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn committed_review_uses_only_the_pr_branch_and_preserves_legacy_output() {
    let dir = project(&[("a.js", "export const x = 1;")]);
    let p = dir.path();
    let fork = oid(p, "HEAD");
    fs::write(p.join("upstream.js"), "export const y = 2;").unwrap();
    commit(p);
    let upstream = oid(p, "HEAD");
    git(p, &["checkout", "-qb", "candidate", &fork]);
    fs::write(p.join("a.js"), "debugger; export const x = 2;").unwrap();
    commit(p);
    let head = oid(p, "HEAD");
    fs::write(p.join("a.js"), "export const x = 1;").unwrap();
    fs::write(p.join("local.js"), "const y = ;").unwrap();
    let legacy = review(p, &[], 2);
    assert!(legacy.get("headCommit").is_none() && legacy.get("targetCommit").is_none());
    let args = ["--base", &upstream, "--head", "candidate", "--merge-base"];
    let result = review(p, &args, 1);
    assert_eq!(result["headCommit"], head);
    assert_eq!(result["targetCommit"], upstream);
    assert_eq!(result["baseCommit"], fork);
    assert_eq!(result["behavior"], "unverified");
    assert_eq!(result["impact"]["changed"], serde_json::json!(["a.js"]));
    assert_eq!(result["findings"][0]["rule"], "alchemi.quality.debugger");
    let direct = review(p, &["--base", &upstream, "--head", &head], 1);
    assert_eq!(direct["baseCommit"], upstream);
    assert!(direct.get("targetCommit").is_none());
    assert_eq!(
        direct["impact"]["changed"],
        serde_json::json!(["a.js", "upstream.js"])
    );
    for args in [
        vec!["--merge-base"],
        vec!["--head", "missing"],
        vec!["--head=--help"],
    ] {
        assert!(review(p, &args, 2).is_null());
    }
    for format in ["text", "html"] {
        let out = command(p, env!("CARGO_BIN_EXE_alchemi"))
            .arg("review")
            .args(args)
            .args(["--format", format])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8(out.stdout).unwrap().contains(&head[..12]));
    }
    assert_eq!(oid(p, "HEAD"), head);
    git(p, &["checkout", "--orphan", "unrelated", "-q"]);
    commit(p);
    assert!(review(p, &["--base", "HEAD", "--head", &head, "--merge-base"], 2).is_null());
}

#[test]
#[ignore = "uses the pinned Node image"]
fn committed_execution_ignores_local_sources_and_project_policy() {
    let dir = project(&[
        (
            "src/quote.mjs",
            include_str!("../../../fixtures/git-review/base.mjs"),
        ),
        (
            "test/quote.test.mjs",
            include_str!("../../../fixtures/combined-reviews/test/quote.test.mjs"),
        ),
    ]);
    let p = dir.path();
    fs::write(
        p.join("src/quote.mjs"),
        include_str!("../../../fixtures/combined-reviews/src/quote.mjs"),
    )
    .unwrap();
    commit(p);
    fs::write(p.join(".alchemi.toml"), "invalid").unwrap();
    fs::write(p.join("src/quote.mjs"), "const PRIVATE_LOCAL=;").unwrap();
    let spec = tempfile::tempdir().unwrap();
    let file = spec.path().join("contract.json");
    fs::write(
        &file,
        include_str!("../../../fixtures/combined-reviews/alchemi.audit.json"),
    )
    .unwrap();
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let mut args = [
        "--head",
        "HEAD",
        "--base",
        "HEAD^",
        "--spec",
        file.to_str().unwrap(),
        "--sandbox-image",
        &image,
        "--docker-socket",
        &socket,
    ];
    let r = review(p, &args, 1);
    assert_eq!(
        r["comparison"]["regressions"],
        serde_json::json!(["BULK case 1", "SHIP case 1"])
    );
    assert_eq!(r["comparison"]["current"]["checks"]["node:test"], "passed");
    for (name, flags) in [("pr", &args[..]), ("night", &args[4..])] {
        let output = spec.path().join(name);
        let mut ci = command(p, env!("CARGO_BIN_EXE_alchemi"));
        ci.args(["ci", "--output"]).arg(&output).args(flags);
        if name == "night" {
            ci.arg("--nightly");
        } else {
            ci.args(["--max-source-growth-bytes", "67108864"]);
        }
        let result = ci.output().unwrap();
        assert_eq!(
            result.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let ci: Value =
            serde_json::from_slice(&fs::read(output.join("review.json")).unwrap()).unwrap();
        assert_eq!(ci["behavior"], "failed");
        assert_eq!(ci["verdict"], "blocked");
        assert_eq!(ci["comparison"]["current"]["checks"]["node:test"], "passed");
        if name == "night" {
            assert_eq!(
                ci["comparison"]["baseline"]["outcomes"],
                ci["comparison"]["current"]["outcomes"]
            );
        } else {
            let growth: Value =
                serde_json::from_slice(&fs::read(output.join("growth.json")).unwrap()).unwrap();
            assert_eq!(growth["status"], "within");
            assert_eq!(growth["rawExit"], 1);
            assert_eq!(growth["gateExit"], 1);
            assert_eq!(
                ci["comparison"]["regressions"],
                r["comparison"]["regressions"]
            );
        }
    }
    fs::copy(&file, p.join("inside.json")).unwrap();
    args[5] = "inside.json";
    assert!(review(p, &args, 2).is_null());
}

#[test]
fn ci_emits_committed_findings_once_and_keeps_removed_locations_off_the_head() {
    let dir = project(&[
        ("src/a %.js", "debugger;\nexport const a=1;"),
        ("test/old.test.js", "import '../src/a %.js';"),
    ]);
    let root = dir.path();
    fs::remove_file(root.join("test/old.test.js")).unwrap();
    fs::write(
        root.join("src/a %.js"),
        "debugger;\nexport const a=2;\ndebugger;",
    )
    .unwrap();
    commit(root);
    fs::write(root.join("src/a %.js"), "PRIVATE_LOCAL = ;").unwrap();
    let output = tempfile::tempdir().unwrap();
    let run = |dest: &Path, flags: &[&str]| {
        command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", ".", "--output"])
            .arg(dest)
            .args(flags)
            .output()
            .unwrap()
    };
    let diff = output.path().join("diff");
    let flags = ["--base", "HEAD^", "--merge-base"];
    let result = run(&diff, &flags);
    assert_eq!(
        result.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let read = |path: &Path| -> Value { serde_json::from_slice(&fs::read(path).unwrap()).unwrap() };
    let report = read(&diff.join("review.json"));
    assert_eq!(
        report,
        review(
            root,
            &["--base", "HEAD^", "--head", "HEAD", "--merge-base"],
            1
        )
    );
    let sarif = read(&diff.join("review.sarif"));
    let items = sarif["runs"][0]["results"].as_array().unwrap();
    assert_eq!(items.len(), report["findings"].as_array().unwrap().len());
    let removed = items
        .iter()
        .find(|f| f["ruleId"] == "change.removed-test")
        .unwrap();
    assert!(removed.get("locations").is_none());
    assert_eq!(removed["properties"]["baseFile"], "test/old.test.js");
    assert!(items.iter().any(
        |f| f["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "src/a%20%25.js"
    ));
    let digest = fs::read_to_string(diff.join("digest.md")).unwrap();
    assert!(digest.contains("unverified") && !digest.contains("PRIVATE_"));
    assert_eq!(run(&diff, &flags).status.code(), Some(2));
    assert_eq!(fs::read_to_string(diff.join("digest.md")).unwrap(), digest);
    assert_eq!(run(&root.join("inside"), &flags).status.code(), Some(2));
    assert!(!root.join("inside").exists());
    let nightly = output.path().join("nightly");
    assert_eq!(run(&nightly, &["--nightly"]).status.code(), Some(1));
    let full = read(&nightly.join("review.json"));
    assert_eq!(
        full["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"].as_str().unwrap().ends_with("debugger"))
            .count(),
        2
    );
    assert_eq!(full["existing"], 0);
    assert_eq!(full["scope"], "nightly");
    assert!(
        fs::read_to_string(nightly.join("digest.md"))
            .unwrap()
            .contains("Nightly")
    );
    for wrong in [
        &["--nightly", "--base", "HEAD"][..],
        &["--base", "missing"],
        &[],
    ] {
        let path = output.path().join("bad");
        assert_eq!(run(&path, wrong).status.code(), Some(2));
        assert!(!path.exists());
    }
}

#[test]
fn emitted_imports_are_scoped_to_each_git_snapshot() {
    let dir = project(&[
        (
            "pkg/tsconfig.json",
            r#"{"compilerOptions":{"rootDir":"src","outDir":"dist"},"include":["src/**/*.ts"]}"#,
        ),
        ("pkg/src/app.ts", "export const x=1;"),
        ("pkg/test/app.test.mjs", "import '../dist/app.js';"),
    ]);
    let p = dir.path();
    fs::write(p.join("pkg/src/app.ts"), "export const x=2;").unwrap();
    let r = review(p, &[], 0);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["existing"], 0);
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["pkg/test/app.test.mjs"])
    );
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qam",
            "update source",
        ],
    );
    fs::write(p.join("pkg/tsconfig.json"),r#"{"compilerOptions":{"rootDir":"src","outDir":"dist","noEmit":true},"comment":"PRIVATE_CONFIG"}"#).unwrap();
    let lost = review(p, &[], 1);
    assert_eq!(
        lost["impact"]["changed"],
        serde_json::json!(["pkg/tsconfig.json"])
    );
    assert_eq!(lost["impact"]["tests"], r["impact"]["tests"]);
    assert!(
        lost["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "change.missing-module" && f["file"] == "pkg/test/app.test.mjs")
    );
    let committed = review(p, &["--base", "HEAD^", "--head", "HEAD"], 0);
    assert_eq!(committed["snapshotId"], r["snapshotId"]);
    assert_eq!(committed["impact"], r["impact"]);
    git(p, &["restore", "pkg/tsconfig.json"]);
    fs::write(
        p.join("pkg/test/app.test.mjs"),
        "import '../dist/PRIVATE_typo.js';",
    )
    .unwrap();
    let typo = review(p, &[], 1);
    assert!(
        typo["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "change.unresolved-import")
    );
}

#[test]
fn cargo_tests_reach_embedded_and_manifest_relative_helpers() {
    let dir = project(&[
        (
            "Cargo.toml",
            "[package]\nname='cli'\n[[bin]]\nname='runner'\npath='src/main.rs'\n",
        ),
        ("src/main.rs", "mod worker; fn main() {}"),
        (
            "src/worker.rs",
            r#"const X:&str=concat!(include_str!("worker.py"),"");"#,
        ),
        ("src/worker.py", "x=0"),
        ("fixtures/generate.py", "x=0"),
        (
            "tests/flow.rs",
            r#"#[test] fn flow(){ Command::new(env!("CARGO_BIN_EXE_runner")).arg(concat!(env!("CARGO_MANIFEST_DIR"),"/fixtures/generate.py")); }"#,
        ),
    ]);
    let p = dir.path();
    for file in ["src/worker.py", "fixtures/generate.py"] {
        fs::write(p.join(file), "x=1 # PRIVATE_TEXT").unwrap();
        let r = review(p, &[], 0);
        assert_eq!(r["existing"], 0);
        assert_eq!(r["behavior"], "unverified");
        assert_eq!(r["impact"]["tests"], serde_json::json!(["tests/flow.rs"]));
        if file.starts_with("src/") {
            assert_eq!(
                r["impact"]["dependents"],
                serde_json::json!(["src/main.rs", "src/worker.rs"])
            );
        }
        git(p, &["restore", file]);
    }
    fs::remove_file(p.join("src/worker.py")).unwrap();
    let r = review(p, &[], 1);
    assert_eq!(r["findings"][0]["rule"], "change.missing-module");
    assert_eq!(r["findings"][0]["file"], "src/worker.rs");
    assert_eq!(r["impact"]["tests"][0], "tests/flow.rs");
}

#[test]
fn build_metadata_under_tests_is_not_a_test() {
    let dir = project(&[("tests/tsconfig.json", "{}"), ("tests/test.js", "")]);
    fs::remove_file(dir.path().join("tests/tsconfig.json")).unwrap();
    let result = review(dir.path(), &[], 0);
    assert_eq!(
        result["impact"]["changed"],
        serde_json::json!(["tests/tsconfig.json"])
    );
    assert_eq!(result["impact"]["tests"], serde_json::json!([]));
}

#[test]
#[ignore = "uses the pinned Node image"]
fn replay_detects_a_changed_answer_under_an_unchanged_test_identity() {
    let path = "test/price.test.mjs";
    let original = include_str!("../../../fixtures/test-replay/base/price.mjs");
    let tests = include_str!("../../../fixtures/test-replay/base/test/price.test.mjs");
    let dir = project(&[("price.mjs", original), (path, tests)]);
    let p = dir.path();
    fs::write(
        p.join("contract.json"),
        include_str!("../../../fixtures/test-replay/contract.json"),
    )
    .unwrap();
    fs::write(
        p.join("price.mjs"),
        include_str!("../../../fixtures/test-replay/change/price.mjs"),
    )
    .unwrap();
    fs::write(
        p.join(path),
        include_str!("../../../fixtures/test-replay/change/test/price.test.mjs"),
    )
    .unwrap();
    let r = live(p, "ALCHEMI_SANDBOX_IMAGE", 1);
    let pair = &r["comparison"];
    assert_eq!(pair["baseline"]["verdict"], "passed");
    assert_eq!(pair["current"]["verdict"], "passed");
    assert_eq!(pair["suiteChanged"], false);
    assert_eq!(r["behavior"], "failed");
    assert_eq!(r["verdict"], "blocked");
    let replay = &pair["testReplay"];
    assert_eq!(replay["status"], "failed");
    assert_eq!(replay["files"], serde_json::json!([path]));
    assert_eq!(replay["control"]["failed"], 0);
    assert_eq!(replay["first"]["failed"], 1);
    assert_eq!(replay["first"], replay["second"]);
    assert_eq!(replay["first"]["suiteId"], pair["baseline"]["suiteId"]);
    assert_eq!(replay["first"]["failureId"].as_str().unwrap().len(), 64);
    assert!(!r.to_string().contains("bulk discount at ten"));
    assert!(review(p, &[], 0)["comparison"].is_null());
    fs::write(p.join("price.mjs"), original).unwrap();
    fs::write(p.join(path), format!("{tests}\n// clarified\n")).unwrap();
    let valid = live(p, "ALCHEMI_SANDBOX_IMAGE", 0);
    assert_eq!(valid["comparison"]["testReplay"]["status"], "passed");
    fs::write(p.join(path), tests).unwrap();
    assert!(
        live(p, "ALCHEMI_SANDBOX_IMAGE", 0)["comparison"]
            .get("testReplay")
            .is_none()
    );
}

#[test]
#[ignore = "uses the pinned unittest and pytest images"]
fn replay_uses_original_python_assertions_and_rejects_collection_drift() {
    for (framework, image) in [
        ("unittest", "ALCHEMI_PYTHON_IMAGE"),
        ("pytest", "ALCHEMI_PYTEST_IMAGE"),
    ] {
        let suite = "import unittest\nfrom price import price\nclass Order(unittest.TestCase):\n    def test_PRIVATE_price(self):\n        self.assertEqual(price(10), 40)\n    def test_small(self):\n        self.assertEqual(price(9), 45)\n";
        let original = "def price(n): return n * (4 if n >= 10 else 5)\n";
        let candidate = original.replace(">=", ">");
        let dir = project(&[("price.py", original), ("test_price.py", suite)]);
        let p = dir.path();
        let spec = serde_json::json!({"version":1,"runtime":"python","pythonTests":framework,
            "requirements":[{"id":"PRICE","title":"Small orders","cases":[{"module":"price.py","export":"price","args":[9],"expect":45}]}]});
        fs::write(p.join("contract.json"), spec.to_string()).unwrap();
        fs::write(p.join("price.py"), &candidate).unwrap();
        let weakened = suite.replace("40", "50");
        fs::write(p.join("test_price.py"), &weakened).unwrap();
        let report = live(p, image, 1);
        let pair = &report["comparison"];
        assert_eq!(pair["regressions"], serde_json::json!(["original tests"]));
        assert_eq!(pair["suiteChanged"], false);
        assert_eq!(pair["testReplay"]["status"], "failed");
        assert_eq!(pair["testReplay"]["control"]["collected"], 2);
        assert_eq!(pair["testReplay"]["first"]["failed"], 1);
        assert_ne!(
            pair["baseline"]["suiteId"],
            pair["testReplay"]["first"]["failureId"]
        );
        assert_eq!(
            fs::read_to_string(p.join("test_price.py")).unwrap(),
            weakened
        );
        assert_eq!(fs::read_to_string(p.join("price.py")).unwrap(), candidate);
        // A missing dependency during original test collection cannot
        // establish which assertion would have failed.
        fs::write(p.join("test_price.py"), format!("import helper\n{suite}")).unwrap();
        fs::write(p.join("helper.py"), "value = 1\n").unwrap();
        fs::write(p.join("price.py"), original).unwrap();
        commit(p);
        fs::remove_file(p.join("helper.py")).unwrap();
        fs::write(p.join("test_price.py"), suite).unwrap();
        let missing = live(p, image, 2);
        assert_eq!(missing["behavior"], "unverified");
        assert_eq!(missing["comparison"]["testReplay"]["status"], "unverified");
        assert!(missing["comparison"]["testReplay"]["first"].is_null());
        assert_eq!(missing["comparison"]["regressions"], serde_json::json!([]));
    }
}

#[test]
#[ignore = "uses the pinned Node and browser images"]
fn replay_survives_committed_ci_and_the_offline_report() {
    let path = "test/price.test.mjs";
    let dir = project(&[
        (
            "price.mjs",
            include_str!("../../../fixtures/test-replay/base/price.mjs"),
        ),
        (
            path,
            include_str!("../../../fixtures/test-replay/base/test/price.test.mjs"),
        ),
    ]);
    let p = dir.path();
    fs::write(
        p.join("price.mjs"),
        include_str!("../../../fixtures/test-replay/change/price.mjs"),
    )
    .unwrap();
    fs::write(
        p.join(path),
        include_str!("../../../fixtures/test-replay/change/test/price.test.mjs"),
    )
    .unwrap();
    commit(p);
    fs::write(p.join(path), "// PRIVATE_LOCAL").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let spec = tmp.path().join("contract.json");
    fs::write(
        &spec,
        include_str!("../../../fixtures/test-replay/contract.json"),
    )
    .unwrap();
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let runtime = [
        "--spec",
        spec.to_str().unwrap(),
        "--sandbox-image",
        &image,
        "--docker-socket",
        &socket,
    ];
    let artifacts = tmp.path().join("artifacts");
    let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--base", "HEAD^", "--output"])
        .arg(&artifacts)
        .args(runtime)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        fs::read_to_string(artifacts.join("digest.md"))
            .unwrap()
            .contains("same original tests failed twice")
    );
    let json: Value =
        serde_json::from_slice(&fs::read(artifacts.join("review.json")).unwrap()).unwrap();
    assert_eq!(json["comparison"]["testReplay"]["status"], "failed");
    let nightly = tmp.path().join("nightly");
    let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--nightly", "--output"])
        .arg(&nightly)
        .args(runtime)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(0));
    let json: Value =
        serde_json::from_slice(&fs::read(nightly.join("review.json")).unwrap()).unwrap();
    assert!(json["comparison"].get("testReplay").is_none());
    let site = tempfile::tempdir().unwrap();
    let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args([
            "review", "--base", "HEAD^", "--head", "HEAD", "--format", "html",
        ])
        .args(runtime)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let html = String::from_utf8(result.stdout).unwrap();
    assert!(!html.contains("PRIVATE_") && !html.contains("bulk discount at ten"));
    fs::write(site.path().join("review.html"), html).unwrap();
    let spec = serde_json::json!({"version":1,"requirements":[{"id":"REPLAY","title":"Review","journeys":[
        {"page":"review.html","viewport":"mobile","steps":[{"action":"click","id":"filter"}],
        "expect":[{"id":"headline","text":"Changes blocked"},{"id":"summary","text":"Showing 1 of 4 checks · Base → current"},
        {"id":"reason","text":"The same original tests failed twice against the proposed code. Review the changed expectations."}]}
    ]}]});
    fs::write(site.path().join("alchemi.audit.json"), spec.to_string()).unwrap();
    let result = command(site.path(), env!("CARGO_BIN_EXE_alchemi"))
        .args([
            "audit",
            "--format",
            "json",
            "--sandbox-image",
            &std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap(),
            "--docker-socket",
            &socket,
        ])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result.status.code(), Some(0), "{}", report["requirements"]);
    assert_eq!(report["requirements"][0]["journeys"][0]["overflowPx"], 0);
    assert_eq!(
        report["requirements"][0]["journeys"][0]["accessibility"],
        serde_json::json!([])
    );
}

#[test]
#[ignore = "uses the pinned stock Node image"]
fn nightly_checks_tool_availability_without_excusing_failed_scripts() {
    let dir = project(&[
        (
            "package.json",
            r#"{"scripts":{"test":"vitest run PRIVATE_ARGS","typecheck":"tsc --noEmit","build":"node -e 'process.exit(127)'"}}"#,
        ),
        ("price.mjs", "export const total = n => n + 1;"),
    ]);
    let tmp = tempfile::tempdir().unwrap();
    let spec = tmp.path().join("contract.json");
    fs::write(&spec, r#"{"version":1,"requirements":[{"id":"PRICE","title":"Simple price","cases":[{"module":"price.mjs","export":"total","args":[1],"expect":2}]}]}"#).unwrap();
    let output = tmp.path().join("report");
    let result = command(dir.path(), env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--nightly", "--spec"])
        .arg(spec)
        .arg("--output")
        .arg(&output)
        .arg("--sandbox-image")
        .arg(std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap())
        .arg("--docker-socket")
        .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap())
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = fs::read_to_string(output.join("review.json")).unwrap();
    let report: Value = serde_json::from_str(&bytes).unwrap();
    assert_eq!(report["verdict"], "blocked");
    for side in ["baseline", "current"] {
        let run = &report["comparison"][side];
        assert_eq!(run["outcomes"]["PRICE case 1"], "passed");
        assert_eq!(
            run["checks"],
            serde_json::json!({"test":"failed","typecheck":"failed","build":"failed"})
        );
    }
    assert_eq!(
        report["missingTools"],
        serde_json::json!({"test":"vitest","typecheck":"tsc"})
    );
    let digest = fs::read_to_string(output.join("digest.md")).unwrap();
    assert!(digest.contains("vitest") && digest.contains("tsc"));
    assert!(!digest.contains("PRIVATE_") && !bytes.contains("PRIVATE_"));
}

#[test]
fn nightly_workspace_refuses_untrusted_inputs_before_running() {
    use alchemi_core::strengthen::digest;
    use serde_json::json;
    let manifest = r#"{"scripts":{"test":"node test.js"}}"#;
    let dir = project(&[
        ("package.json", manifest),
        ("nested/package.json", "{}"),
        ("bun.lock", "{}"),
        ("price.mjs", "export const total = n => n + 1;"),
    ]);
    let tmp = tempfile::tempdir().unwrap();
    let spec = tmp.path().join("contract.json");
    fs::write(&spec, r#"{"version":1,"requirements":[{"id":"PRICE","title":"Simple price","cases":[{"module":"price.mjs","export":"total","args":[1],"expect":2}]}]}"#).unwrap();
    let output = tmp.path().join("result");
    let plan = tmp.path().join("plan.json");
    let image = format!("sha256:{}", "a".repeat(64));
    let pin = |path: &str, data: &str| json!({"path":path,"sha256":digest(data)});
    let original = json!({"version":1,"image":image,"files":[pin("package.json",manifest),pin("bun.lock","{}"),pin("nested/package.json","{}")]});
    let reject = |settings: Value, path: &Path, scope: &[&str], expected: &str| {
        fs::write(path, settings.to_string()).unwrap();
        let reply = command(dir.path(), env!("CARGO_BIN_EXE_alchemi"))
            .arg("ci")
            .args(scope)
            .arg("--spec")
            .arg(&spec)
            .arg("--output")
            .arg(&output)
            .arg("--sandbox-image")
            .arg(&image)
            .arg("--docker-socket")
            .arg(tmp.path().join("absent.sock"))
            .arg("--workspace")
            .arg(path)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&reply.stderr);
        assert_eq!(reply.status.code(), Some(2), "{error}");
        assert!(error.contains(expected), "{error}");
        if scope.contains(&"--workspace-diagnostics") && expected == "workspace input changed" {
            assert_eq!(
                serde_json::from_slice::<Value>(&reply.stdout).unwrap(),
                json!({"workspaceDrift":{"changed":2,"total":3}})
            );
        } else {
            assert!(reply.stdout.is_empty());
        }
        assert!(!output.exists());
    };
    let nightly = &["--nightly"];
    reject(
        original.clone(),
        &plan,
        &["--base", "HEAD"],
        "workspace requires nightly review",
    );
    reject(
        original.clone(),
        &dir.path().join("plan.json"),
        nightly,
        "outside the checkout",
    );
    let mut invalid = original.clone();
    invalid["image"] = json!("latest");
    reject(invalid, &plan, nightly, "for this image");
    let mut invalid = original.clone();
    invalid["files"][1]["sha256"] = json!(digest("changed"));
    reject(invalid.clone(), &plan, nightly, "workspace input changed");
    let diagnostics = &["--nightly", "--workspace-diagnostics"];
    invalid["files"][2]["sha256"] = json!(digest("changed"));
    reject(invalid, &plan, diagnostics, "workspace input changed");
    let mut invalid = original.clone();
    invalid["files"].as_array_mut().unwrap().pop();
    reject(
        invalid.clone(),
        &plan,
        nightly,
        "unapproved workspace metadata",
    );
    reject(invalid, &plan, diagnostics, "unapproved workspace metadata");
    for path in [
        "package.json",
        "../file.rs",
        ".secret.json",
        "node_modules/app/package.json",
        "extra.js",
        "/etc/data.json",
        "target/a.sql",
    ] {
        let mut invalid = original.clone();
        invalid["files"]
            .as_array_mut()
            .unwrap()
            .push(pin(path, "{}"));
        reject(invalid, &plan, nightly, "invalid or duplicate");
    }
    let mut missing = original;
    missing["files"]
        .as_array_mut()
        .unwrap()
        .push(pin("extra.sql", "{}"));
    reject(missing.clone(), &plan, nightly, "missing workspace input");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("bun.lock", dir.path().join("extra.sql")).unwrap();
        git(dir.path(), &["add", "extra.sql"]);
        git(
            dir.path(),
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-qm",
                "link",
            ],
        );
        reject(missing, &plan, nightly, "regular workspace file");
    }
}

#[test]
fn workspace_plan_is_deterministic_and_reads_only_committed_inputs() {
    let dir = project(&[
        ("package.json", "{}"),
        ("package-lock.json", "{}"),
        ("sub/package.json", "{}"),
        ("sub/tsconfig.app.json", "{}"),
        ("schema.sql", "PRIVATE_fixture"),
        ("other.sql", "ignored"),
        ("test.js", "ignored"),
    ]);
    fs::write(dir.path().join("schema.sql"), "edited").unwrap();
    let image = format!("sha256:{}", "b".repeat(64));
    let run = |include: &str| {
        command(dir.path(), env!("CARGO_BIN_EXE_alchemi"))
            .args([
                "workspace-plan",
                "--sandbox-image",
                &image,
                "--include",
                include,
            ])
            .output()
            .unwrap()
    };
    let reply = run("schema.sql");
    assert!(reply.status.success());
    assert_eq!(reply.stdout, run("schema.sql").stdout);
    assert!(!String::from_utf8_lossy(&reply.stdout).contains("PRIVATE"));
    let plan: Value = serde_json::from_slice(&reply.stdout).unwrap();
    assert_eq!(plan["image"], image);
    assert_eq!(plan["version"], 1);
    let paths: Vec<_> = plan["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "package-lock.json",
            "package.json",
            "schema.sql",
            "sub/package.json",
            "sub/tsconfig.app.json"
        ]
    );
    assert_eq!(
        plan["files"][2]["sha256"],
        alchemi_core::strengthen::digest("PRIVATE_fixture")
    );
    for file in ["test.js", "../outside.sql", "absent.json"] {
        let rejected = run(file);
        assert_eq!(rejected.status.code(), Some(2));
        assert!(rejected.stdout.is_empty());
    }
}

#[test]
fn explicit_python_file_load_selects_tests_and_detects_a_removed_target() {
    let dir = project(&[
        (
            "lib/price.py",
            include_str!("../../../fixtures/python-file-links/lib/price.py"),
        ),
        (
            "tests/test_price.py",
            include_str!("../../../fixtures/python-file-links/tests/test_price.py"),
        ),
    ]);
    let p = dir.path();
    fs::write(
        p.join("lib/price.py"),
        "def price(count): return 4 * count\n",
    )
    .unwrap();
    let r = review(p, &[], 0);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["tests/test_price.py"])
    );
    assert_eq!(r["existing"], 0);
    fs::remove_file(p.join("lib/price.py")).unwrap();
    let r = review(p, &[], 1);
    assert!(
        r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "change.missing-module"
                && f["file"] == "tests/test_price.py"
                && f["line"] == 5)
    );
    let test = include_str!("../../../fixtures/python-file-links/tests/test_price.py");
    fs::write(
        p.join("lib/price.py"),
        "def price(count): return 3 * count\n",
    )
    .unwrap();
    fs::write(
        p.join("tests/test_price.py"),
        test.replace("spec.loader.exec_module(pricing)", "# no load"),
    )
    .unwrap();
    let r = review(p, &[], 1);
    assert!(
        r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "testing.no-import" && f["file"] == "lib/price.py")
    );
}

#[test]
fn workspace_links_require_local_dependencies_and_follow_manifest_changes() {
    let dir = project(&[
        ("package.json", r#"{"workspaces":["packages/*","apps/ui"]}"#),
        (
            "packages/price/package.json",
            r#"{"name":"@shop/price","exports":{".":"./src/index.ts","./tax":"./src/tax.ts"}}"#,
        ),
        (
            "packages/price/src/index.ts",
            "export { tax } from './tax';",
        ),
        ("packages/price/src/tax.ts", "export const tax = 1;"),
        (
            "apps/ui/package.json",
            r#"{"name":"ui","dependencies":{"@shop/price":"workspace:*"}}"#,
        ),
        ("apps/ui/main.ts", "import {tax} from '@shop/price';"),
        (
            "apps/ui/app.test.ts",
            "import './main'; import 'PRIVATE_external';",
        ),
        (
            "apps/ui/sub.test.ts",
            "const rate = require('@shop/price/tax');",
        ),
        (
            "apps/ui/types.test.ts",
            "import type {Rate} from '@shop/price'; import {type Price} from '@shop/price/tax'; type T = typeof import('@shop/price'); type U = import('@shop/price').Price; export {type Money} from '@shop/price';",
        ),
        (
            "apps/ui/nested/package.json",
            r#"{"dependencies":{"@shop/price":"1.0.0"}}"#,
        ),
        ("apps/ui/nested/external.test.ts", "import '@shop/price';"),
        ("other.test.ts", "import '@shop/price';"),
    ]);
    let root = dir.path();
    fs::write(
        root.join("packages/price/src/tax.ts"),
        "export const tax = 2;",
    )
    .unwrap();
    let r = review(root, &[], 0);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["existing"], 0);
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["apps/ui/app.test.ts", "apps/ui/sub.test.ts"])
    );
    git(root, &["restore", "packages/price/src/tax.ts"]);
    fs::write(
        root.join("packages/price/package.json"),
        r#"{"name":"@shop/price","exports":{".":"./src/index.ts","./tax":"./src/missing.ts"}}"#,
    )
    .unwrap();
    let r = review(root, &[], 1);
    assert_eq!(
        r["impact"]["changed"],
        serde_json::json!(["packages/price/package.json"])
    );
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["apps/ui/sub.test.ts"])
    );
    assert_eq!(r["findings"][0]["rule"], "change.missing-module");
    assert_eq!(r["findings"][0]["file"], "apps/ui/sub.test.ts");
}

#[test]
#[ignore = "uses the pinned Python image"]
fn contract_review_relinks_python_roots_without_staging_manifests() {
    let dir = project(&[
        (
            "pkg/pyproject.toml",
            include_str!("../../../fixtures/python-roots/pyproject.toml"),
        ),
        ("pkg/src/shop/rates.py", "def tax(): return 4\n"),
        (
            "pkg/tests/test_rates.py",
            include_str!("../../../fixtures/python-roots/tests/test_rates.py"),
        ),
    ]);
    let p = dir.path();
    fs::write(p.join("contract.json"),r#"{"version":1,"runtime":"python","requirements":[{"id":"PY","title":"Tax","cases":[{"module":"pkg/src/shop/rates.py","export":"tax","args":[],"expect":4}]}]}"#).unwrap();
    let linked = live(p, "ALCHEMI_PYTHON_IMAGE", 0);
    assert_eq!(linked["behavior"], "passed");
    assert_eq!(linked["existing"], 0);
    fs::remove_file(p.join("pkg/pyproject.toml")).unwrap();
    let lost = live(p, "ALCHEMI_PYTHON_IMAGE", 1);
    assert_eq!(lost["behavior"], "passed");
    assert_eq!(lost["baselineId"], lost["snapshotId"]);
    assert_eq!(lost["snapshotId"], linked["snapshotId"]);
    assert_eq!(
        lost["impact"]["changed"],
        serde_json::json!(["pkg/pyproject.toml"])
    );
    assert!(lost["findings"].as_array().unwrap().iter().any(|f|
        f["rule"] == "change.missing-module" && f["file"] == "pkg/tests/test_rates.py"));
}

#[test]
fn python_roots_reevaluate_each_snapshot_and_report_lost_packages() {
    let dir = project(&[
        (
            "pyproject.toml",
            include_str!("../../../fixtures/python-roots/pyproject.toml"),
        ),
        ("src/shop/rates.py", "def tax(): return 4\n"),
        (
            "tests/test_rates.py",
            include_str!("../../../fixtures/python-roots/tests/test_rates.py"),
        ),
        ("bench/cart/items.py", "def count(): return 2\n"),
        (
            "bench/tests/test_items.py",
            include_str!("../../../fixtures/python-roots/bench/tests/test_items.py"),
        ),
    ]);
    let p = dir.path();
    fs::write(p.join("bench/cart/items.py"), "def count(): return 3\n").unwrap();
    let r = review(p, &[], 0);
    assert_eq!(
        r["impact"]["tests"],
        serde_json::json!(["bench/tests/test_items.py"])
    );
    fs::write(p.join("pyproject.toml"), "").unwrap();
    let r = review(p, &[], 1);
    assert!(
        r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "change.missing-module"
                && f["file"] == "tests/test_rates.py"
                && f["line"] == 1)
    );
}

#[test]
fn workspace_review_compares_the_pinned_commit_without_exposing_private_paths() {
    let dir = project(&[
        ("package.json", "{}"),
        ("package-lock.json", "{}"),
        ("tsconfig.json", "{}"),
        ("PRIVATE.sql", "old"),
        ("assets/style.css", "body{}"),
    ]);
    let root = dir.path();
    let head = oid(root, "HEAD");
    let image = format!("sha256:{}", "b".repeat(64));
    let bytes = command(root, env!("CARGO_BIN_EXE_alchemi"))
        .args([
            "workspace-plan",
            "--sandbox-image",
            &image,
            "--include",
            "PRIVATE.sql",
            "--include",
            "assets/style.css",
        ])
        .output()
        .unwrap()
        .stdout;
    let sha = alchemi_core::source_sha256(&bytes);
    let temp = tempfile::tempdir().unwrap();
    let plan = temp.path().join("pins.json");
    fs::write(&plan, &bytes).unwrap();
    let call = |rev: &str, show: bool, code: i32| {
        let mut cmd = command(root, env!("CARGO_BIN_EXE_alchemi"));
        cmd.args(["workspace-review", "--head", rev, "--workspace"])
            .arg(&plan)
            .args(["--workspace-sha256", &sha]);
        if show {
            cmd.arg("--show-paths");
        }
        let result = cmd.output().unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        if !show {
            assert!(!String::from_utf8_lossy(&result.stdout).contains("PRIVATE"));
        }
        assert!(!String::from_utf8_lossy(&result.stdout).contains("SECRET"));
        if code == 2 {
            assert!(result.stdout.is_empty());
            return Value::Null;
        }
        serde_json::from_slice(&result.stdout).unwrap()
    };
    fs::write(root.join("PRIVATE.sql"), "SECRET").unwrap();
    fs::remove_file(root.join("tsconfig.json")).unwrap();
    fs::remove_file(root.join("assets/style.css")).unwrap();
    fs::write(root.join("package-lock.json"), "changed").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/package.json"), "{}").unwrap();
    fs::write(root.join("unselected.sql"), "SECRET").unwrap();
    commit(root);
    let revised = oid(root, "HEAD");
    let same = call(&head, false, 0);
    assert_eq!(same["headCommit"], head);
    assert_eq!(same["workspaceSha256"], sha);
    assert_eq!(same["behavior"], "unverified");
    assert_eq!(same["matches"], true);
    let diff = call(&revised, false, 1);
    assert_eq!(diff["approvedFiles"], 5);
    assert_eq!(diff["matches"], false);
    assert!(diff.get("paths").is_none());
    assert_eq!(
        diff["dependencies"],
        serde_json::json!({"changed":1,"missing":0,"added":1})
    );
    assert_eq!(
        diff["config"],
        serde_json::json!({"changed":0,"missing":1,"added":0})
    );
    assert_eq!(
        diff["extras"],
        serde_json::json!({"changed":1,"missing":1,"added":0})
    );
    let private = call(&revised, true, 1);
    assert_eq!(private["paths"].as_array().unwrap().len(), 5);
    assert_eq!(
        private["paths"][0],
        serde_json::json!({"path":"PRIVATE.sql","group":"extras","change":"changed"})
    );
    assert_eq!(fs::read(&plan).unwrap(), bytes);
    call("HEAD", false, 2);
    #[cfg(unix)]
    {
        fs::remove_file(root.join("PRIVATE.sql")).unwrap();
        std::os::unix::fs::symlink("package.json", root.join("PRIVATE.sql")).unwrap();
        commit(root);
        call(&oid(root, "HEAD"), false, 2);
    }
    fs::write(&plan, [bytes.as_slice(), b" "].concat()).unwrap();
    call(&revised, false, 2);
}

#[test]
fn nightly_embedded_python_matches_individual_traces_without_changing_review() {
    let source = r#"import subprocess
from pathlib import Path
subprocess.run(["python", "-c", r"""
import sys
sys.path.insert(0,sys.argv[1])
import price, tax
raise Exception("PRIVATE_BODY")
""", str(Path(__file__).parent / "lib")])
"#;
    let dir = project(&[
        ("lib/price.py", "def quote(): return 10"),
        ("lib/tax.py", "def tax(): return 3"),
        ("lib/other.py", "def value(): return 4"),
        ("test_batch.py", source),
        ("Extra.swift", "struct Extra {}"),
        ("test_price.py", "from lib.price import quote"),
        ("widget.js", "export const x = 1;"),
    ]);
    let root = dir.path();
    fs::write(root.join("test_batch.py"), "pass").unwrap();
    let dest = tempfile::tempdir().unwrap();
    let run = |name: &str, flags: &[&str], code| {
        let path = dest.path().join(name);
        let output = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", "--output"])
            .arg(&path)
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        path
    };
    let plain = run("plain", &["--nightly"], 1);
    let rich = run("rich", &["--nightly", "--embedded-python"], 1);
    for name in ["review.json", "review.sarif", "digest.md"] {
        assert_eq!(
            fs::read(plain.join(name)).unwrap(),
            fs::read(rich.join(name)).unwrap()
        );
    }
    assert!(!plain.join("python-hints.json").exists());
    let json = |p| serde_json::from_slice::<Value>(&fs::read(p).unwrap()).unwrap();
    let report = json(plain.join("review.json"));
    let data = json(rich.join("python-hints.json"));
    assert_eq!(data["snapshotId"], report["snapshotId"]);
    assert_eq!(data["headCommit"], report["headCommit"]);
    assert_eq!(data["behavior"], "unverified");
    assert_eq!(data["version"], 1);
    assert!(!data.to_string().contains("PRIVATE"));
    assert_eq!(data["modules"].as_object().unwrap().len(), 2);
    assert_eq!(data["modules"]["lib/tax.py"]["total"], 1);
    assert_eq!(data["modules"]["lib/other.py"]["total"], 0);
    for file in ["lib/tax.py", "lib/other.py"] {
        let out = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args([
                "trace-tests",
                "--head",
                "HEAD",
                "--embedded-python",
                "--focus",
                file,
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        let trace: Value = serde_json::from_slice(&out.stdout).unwrap();
        // The standalone trace includes Swift even without a Swift rule.
        // Bind the artifact to the nightly inputs, not the broader trace.
        assert_eq!(trace["headCommit"], data["headCommit"]);
        assert_ne!(trace["snapshotId"], data["snapshotId"]);
        assert_eq!(trace["embeddedPython"], data["modules"][file]);
    }
    assert!(!run("base", &["--base", "HEAD", "--embedded-python"], 2).exists());
    assert!(
        !run(
            "spec",
            &[
                "--nightly",
                "--spec",
                "bad",
                "--sandbox-image",
                "bad",
                "--docker-socket",
                "bad",
                "--embedded-python"
            ],
            2
        )
        .exists()
    );
}

#[test]
fn nightly_embedded_python_reports_unavailable_for_an_incomplete_inventory() {
    let dir = project(&[
        ("lib/broken.py", "def broken("),
        ("test_one.py", "import broken"),
    ]);
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("run");
    let result = command(dir.path(), env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--nightly", "--embedded-python", "--output"])
        .arg(&dest)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    let data: Value =
        serde_json::from_slice(&fs::read(dest.join("python-hints.json")).unwrap()).unwrap();
    assert_eq!(
        data,
        serde_json::json!({"version":1,"behavior":"unverified","unavailable":true})
    );
    let report: Value =
        serde_json::from_slice(&fs::read(dest.join("review.json")).unwrap()).unwrap();
    assert_eq!(report["verdict"], "incomplete");
}

#[test]
#[ignore = "uses the pinned Node image"]
fn equal_invalid_snapshots_regress_under_an_independent_contract() {
    let guard = "if (!valid(a) || !valid(b)) return false;";
    let checked = r#"function valid(text) {
    try { return Number.isInteger(JSON.parse(text)?.version); } catch { return false; }
}
export function accepts(a,b) {
    if (!valid(a) || !valid(b)) return false;
    if (a === b) return true;
    try {
        const old = JSON.parse(a);
        const saved = JSON.parse(b);
        return saved.version === old.version + 1;
    } catch { return false; }
}"#;
    let path = "tests/save.mjs";
    let dir = project(&[(path, checked)]);
    let root = dir.path();
    fs::write(root.join(path), checked.replace(guard, "")).unwrap();
    let cases = [
        (Value::Null,Value::Null,false),
        (Value::from(""),Value::from(""),false),
        (Value::from("{PRIVATE_"),Value::from("{PRIVATE_"),false),
        (Value::from(r#"{"version":2}"#),Value::from(r#"{"version":2}"#),true),
        (Value::from(r#"{"version":2}"#),Value::from(r#"{"version":3}"#),true),
        (Value::from(r#"{"version":2}"#),Value::from("{"),false),
    ].map(|(a,b,expect)|serde_json::json!({"module":path,"export":"accepts","args":[a,b],"expect":expect}));
    let spec = serde_json::json!({"version":1,"requirements":[{"id":"SAVE","title":"PRIVATE_check","cases":cases}]});
    fs::write(root.join("contract.json"), spec.to_string()).unwrap();
    let result = live(root, "ALCHEMI_SANDBOX_IMAGE", 1);
    assert_eq!(result["findings"][0]["rule"], "testing.unchecked-snapshot");
    assert_eq!(result["behavior"], "failed");
    assert_eq!(
        result["comparison"]["regressions"],
        serde_json::json!(["SAVE case 1", "SAVE case 2", "SAVE case 3"])
    );
    for n in 4..=6 {
        assert_eq!(
            result["comparison"]["current"]["outcomes"][format!("SAVE case {n}")],
            "passed"
        );
    }
}

#[test]
fn snapshot_shortcuts_follow_their_test_across_edits() {
    let risky = r#"function PRIVATE_check(a,b) {
    let state = "invalid";
    if (a === b) state = "old";
    else {
        try {
            const x = JSON.parse(a);
            const y = JSON.parse(b);
            if (y.version === x.version + 1) state = "new";
        } catch { return false; }
    }
    return state !== "invalid";
}"#;
    let checked = risky.replace(
        "if (a === b)",
        "if (!valid(a) || !valid(b)) return false; if (a === b)",
    );
    let dir = project(&[("e2e/save.mjs", &checked)]);
    let root = dir.path();
    let file = root.join("e2e/save.mjs");
    fs::write(&file, risky).unwrap();
    let result = review(root, &[], 1);
    assert_eq!(result["verdict"], "review");
    assert_eq!(result["behavior"], "unverified");
    assert_eq!(result["findings"].as_array().unwrap().len(), 1);
    let finding = &result["findings"][0];
    assert_eq!(finding["rule"], "testing.unchecked-snapshot");
    assert_eq!(finding["priority"], "review");
    assert_eq!(finding["line"], 3);
    assert_eq!(finding["file"], "e2e/save.mjs");
    commit(root);
    fs::write(
        &file,
        format!("// moved\n{}", risky.replace("a === b", "b === a")),
    )
    .unwrap();
    assert_eq!(review(root, &[], 0)["existing"], 1);
    fs::write(&file, risky.replace("PRIVATE_check", "PRIVATE_other")).unwrap();
    assert_eq!(review(root, &[], 1)["resolved"], 1);
    fs::write(&file, checked).unwrap();
    assert_eq!(review(root, &[], 0)["resolved"], 1);
}

#[test]
fn rust_measurement_fallback_follows_the_test_across_snapshots() {
    let checked = r#"#[test]
fn PRIVATE_probe() {
    let sample = || read().ok().and_then(decode).expect("PRIVATE_missing");
    let baseline = sample();
    apply();
    let delta = (baseline - sample()) / 2.0;
    assert!(delta > 10.0);
}
"#;
    let risky = checked.replace("expect(\"PRIVATE_missing\")", "unwrap_or(0.0)");
    let dir = project(&[("src/lib.rs", checked)]);
    let p = dir.path();
    let file = p.join("src/lib.rs");
    fs::write(&file, &risky).unwrap();
    let report = review(p, &[], 1);
    assert_eq!(report["verdict"], "review");
    assert_eq!(report["behavior"], "unverified");
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    let issue = &report["findings"][0];
    assert_eq!(issue["rule"], "testing.zero-fallback");
    assert_eq!(issue["file"], "src/lib.rs");
    assert_eq!(issue["line"], 3);
    assert_eq!(issue["priority"], "review");
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qam",
            "risk",
        ],
    );
    fs::write(&file, format!("// moved\n{risky}")).unwrap();
    assert_eq!(review(p, &[], 0)["existing"], 1);
    fs::write(&file, risky.replace("PRIVATE_probe", "PRIVATE_other")).unwrap();
    assert_eq!(review(p, &[], 1)["resolved"], 1);
    fs::write(&file, checked).unwrap();
    assert_eq!(review(p, &[], 0)["resolved"], 1);
}

#[test]
fn inventory_replays_only_the_exact_static_nightly_commit() {
    let dir = project(&[
        (
            "src/app.js",
            "try { PRIVATE_BODY() } catch {}\ntry {} catch {}",
        ),
        ("test.js", "test.only('PRIVATE_LABEL', () => {});"),
    ]);
    let root = dir.path();
    let head = oid(root, "HEAD");
    let run = |args: &[&str], code| {
        let out = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .arg("inventory")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_"));
        if code == 2 {
            assert!(out.stdout.is_empty());
            Value::Null
        } else {
            serde_json::from_slice(&out.stdout).unwrap()
        }
    };
    fs::write(root.join("src/app.js"), "export const safe=1;").unwrap();
    fs::write(root.join("test.js"), "import './src/app.js';").unwrap();
    commit(root);
    let clean = oid(root, "HEAD");
    fs::write(root.join("test.js"), "test.only('PRIVATE_DIRTY',()=>{});").unwrap();
    let inventory = run(&["--head", &head], 1);
    let dest = tempfile::tempdir().unwrap();
    let bundle = dest.path().join("nightly");
    let output = command(root, env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--nightly", "--head", &head, "--output"])
        .arg(&bundle)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let nightly: Value =
        serde_json::from_slice(&fs::read(bundle.join("review.json")).unwrap()).unwrap();
    assert_eq!(inventory["headCommit"], head);
    assert_eq!(inventory["snapshotId"], nightly["snapshotId"]);
    assert_eq!(inventory["behavior"], "unverified");
    assert_eq!(inventory["verdict"], "blocked");
    let rows = inventory["findings"].as_array().unwrap();
    let all = nightly["findings"].as_array().unwrap();
    assert_eq!(all.len(), rows.len());
    assert!(all.len() >= 3);
    for (row, f) in rows.iter().zip(all) {
        assert_eq!(row.as_object().unwrap().len(), 4);
        for key in ["file", "rule", "priority", "line"] {
            assert_eq!(row[key], f[key]);
        }
    }
    assert_eq!(
        run(&["--head", &clean], 0)["findings"],
        serde_json::json!([])
    );
    for args in [
        &[][..],
        &["--head", "HEAD"],
        &["--head", &head[..10]],
        &["--head", &head, "--spec", "bad"],
    ] {
        run(args, 2);
    }
    let working = ["--head", &head, "--working"];
    let result = run(&working, 1);
    assert_eq!(result["findings"], inventory["findings"]);
    assert_eq!(result["snapshotId"], inventory["snapshotId"]);
    assert_ne!(result["working"]["snapshotId"], inventory["snapshotId"]);
    assert_eq!(result["working"]["behavior"], "unverified");
    assert_eq!(result["working"]["findings"].as_array().unwrap().len(), 2);
    assert_eq!(
        result["working"]["findings"][1]["rule"],
        "testing.no-import"
    );
    fs::write(root.join("other.test.js"), "import './src/app.js';").unwrap();
    fs::remove_file(root.join("test.js")).unwrap();
    let result = run(&working, 0);
    assert_eq!(
        result["working"]["removedFiles"],
        serde_json::json!(["test.js"])
    );
    assert_eq!(result["working"]["findings"], serde_json::json!([]));
    assert_eq!(result["verdict"], "blocked");
    fs::write(root.join("new.js"), "try { PRIVATE_NEW() } catch {}").unwrap();
    let added = run(&["--head", &clean, "--working"], 1);
    assert_eq!(added["working"]["findings"][0]["file"], "new.js");
    fs::remove_file(root.join("new.js")).unwrap();
    fs::remove_file(root.join("other.test.js")).unwrap();
    fs::write(root.join(".gitignore"), "src/app.js\n").unwrap();
    run(&working, 2);
    fs::remove_file(root.join(".gitignore")).unwrap();
    fs::remove_file(root.join("src/app.js")).unwrap();
    run(&working, 2);
    fs::write(root.join("src/app.js"), "function {").unwrap();
    run(&working, 2);
    assert_eq!(run(&["--head", &head], 1), inventory);
    commit(root);
    run(&["--head", &oid(root, "HEAD")], 2);
}

fn ci_growth(root: &Path, flags: &[&str], exit: i32) -> (Value, Value, String) {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("ci");
    let result = command(root, env!("CARGO_BIN_EXE_alchemi"))
        .args(["ci", "--base", "HEAD^", "--merge-base", "--output"])
        .arg(&output)
        .args(flags)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(exit),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let read =
        |file| serde_json::from_slice::<Value>(&fs::read(output.join(file)).unwrap()).unwrap();
    let decision = if flags.is_empty() {
        assert!(!output.join("growth.json").exists());
        Value::Null
    } else {
        let d = read("growth.json");
        assert_eq!(d["version"], 1);
        assert_eq!(d["gateExit"], exit);
        assert_eq!(d["baseCommit"], oid(root, "HEAD^"));
        assert_eq!(d["targetCommit"], oid(root, "HEAD^"));
        assert_eq!(d["headCommit"], oid(root, "HEAD"));
        d
    };
    let digest = fs::read_to_string(output.join("digest.md")).unwrap();
    assert!(!digest.contains("PRIVATE_") && !decision.to_string().contains("PRIVATE_"));
    (read("review.json"), decision, digest)
}

#[test]
fn growth_counts_each_committed_path_without_credit_for_shrinking_a_different_file() {
    let dir = project(&[
        ("a %.py", "x = 0\n"),
        ("b.py", "y = 'a long value that will shrink'\n"),
    ]);
    let root = dir.path();
    let added = "# PRIVATE_🦀\n";
    fs::write(root.join("a %.py"), format!("x = 0\n{added}")).unwrap();
    fs::write(root.join("b.py"), "y = 0\n").unwrap();
    commit(root);
    fs::write(root.join("a %.py"), "INVALID = ;").unwrap();
    let (raw, _, plain) = ci_growth(root, &[], 0);
    assert!(!plain.contains("Source growth"));
    let bytes = added.len();
    let (report, d, digest) = ci_growth(
        root,
        &[
            "--max-source-growth-bytes",
            &bytes.to_string(),
            "--max-unreached-growth-bytes",
            &(bytes - 1).to_string(),
        ],
        1,
    );
    assert_eq!(raw, report);
    assert_eq!(report["behavior"], "unverified");
    assert_eq!(d["status"], "exceeded");
    assert_eq!(d["rawExit"], 0);
    assert_eq!(d["sourceBytes"], bytes);
    assert_eq!(d["unreachedBytes"], bytes);
    assert_eq!(d["changes"].as_array().unwrap().len(), 1);
    assert!(digest.contains("a%20%25.py") && digest.contains("gate exit 1"));
    let (_, d, _) = ci_growth(
        root,
        &["--max-unreached-growth-bytes", &bytes.to_string()],
        0,
    );
    assert_eq!(d["status"], "within");
}

#[test]
fn growth_charges_the_entire_disconnected_subtree_even_when_only_a_test_changed() {
    let first = "import './dep.js';";
    let second = "export const d=42;";
    let dir = project(&[
        ("a.js", first),
        ("dep.js", second),
        ("a.test.js", "import './a.js';"),
    ]);
    let root = dir.path();
    fs::write(
        root.join("a.test.js"),
        "// replaced previously active imports with a longer comment",
    )
    .unwrap();
    commit(root);
    let (_, d, digest) = ci_growth(
        root,
        &[
            "--max-source-growth-bytes",
            "0",
            "--max-unreached-growth-bytes",
            "0",
        ],
        1,
    );
    assert_eq!(d["sourceBytes"], 0);
    assert_eq!(d["unreachedBytes"], first.len() + second.len());
    assert_eq!(d["status"], "exceeded");
    assert!(
        d["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["lostTestPath"] == true)
    );
    assert!(digest.contains("lost test import path"));
}

#[test]
fn growth_keeps_budget_and_raw_failures_independent_and_rejects_bad_inputs() {
    let dir = project(&[
        ("main.js", "export const x=1;"),
        ("main.test.js", "import './main.js';"),
    ]);
    let root = dir.path();
    fs::write(root.join("main.js"), "export const x=1; debugger;").unwrap();
    commit(root);
    let (_, d, _) = ci_growth(root, &["--max-unreached-growth-bytes", "0"], 1);
    assert_eq!(d["rawExit"], 1);
    assert_eq!(d["status"], "within");
    assert_eq!(d["unreachedBytes"], 0);
    fs::write(root.join("main.js"), "export const x=;").unwrap();
    commit(root);
    let (_, d, _) = ci_growth(root, &["--max-source-growth-bytes", "0"], 2);
    assert_eq!(d["status"], "incomplete");
    assert!(d["sourceBytes"].is_null());
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out");
    for flags in [
        vec!["--nightly", "--max-source-growth-bytes", "0"],
        vec!["--base", "HEAD^", "--max-source-growth-bytes", "67108865"],
        vec!["--base", "HEAD^", "--max-unreached-growth-bytes", "-1"],
        vec![
            "--base",
            "HEAD^",
            "--max-source-growth-bytes",
            "0",
            "--max-source-growth-bytes",
            "2",
        ],
    ] {
        let r = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", "--output"])
            .arg(&dest)
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(r.status.code(), Some(2));
        assert!(!dest.exists());
    }
}

#[test]
fn growth_does_not_infer_test_reach_for_rust_or_exempt_web_test_hints_from_size() {
    let dir = project(&[
        ("main.rs", "fn main() {}"),
        ("e2e/example.js", "const n=0;"),
    ]);
    let root = dir.path();
    fs::write(root.join("e2e/example.js"), "const n=100;").unwrap();
    commit(root);
    let (_, d, _) = ci_growth(root, &["--max-unreached-growth-bytes", "0"], 2);
    assert_eq!(d["status"], "incomplete");
    assert!(d["unreachedBytes"].is_null());
    let (_, d, _) = ci_growth(root, &["--max-source-growth-bytes", "0"], 1);
    assert_eq!(d["status"], "exceeded");
    assert_eq!(d["sourceBytes"], 2);
}

#[test]
fn growth_includes_swift_without_adding_it_to_raw_review_or_treating_it_as_covered() {
    let dir = project(&[
        ("a.py", "a=1"),
        ("App.swift", "let amount=0"),
        ("AppTests.swift", ""),
    ]);
    let root = dir.path();
    fs::write(root.join("App.swift"), "let amount=100").unwrap();
    fs::write(root.join("AppTests.swift"), "// unrelated").unwrap();
    commit(root);
    let (review, d, _) = ci_growth(root, &["--max-source-growth-bytes", "1"], 1);
    assert_eq!(review["impact"]["changed"], serde_json::json!([]));
    assert_eq!(d["rawExit"], 0);
    assert_eq!(d["sourceBytes"], 2);
    assert_eq!(d["changes"][0]["file"], "App.swift");
    assert_eq!(d["changes"][0].get("reachedByTest"), Some(&Value::Null));
    assert_eq!(d["status"], "exceeded");
}

#[test]
fn growth_test_leads_bind_only_the_head_and_preserve_every_gate() {
    let source = r#"import subprocess
from pathlib import Path
subprocess.run(["python", "-c", r"""
import sys
sys.path.insert(0,sys.argv[1])
import price
raise Exception("PRIVATE_BODY")
""", str(Path(__file__).parent / "lib")])

def test_PRIVATE_READ():
    import ast
    from pathlib import Path
    source = Path(__file__).parent / "lib" / "price.py"
    assert ast.parse(source.read_text()).body
"#;
    let dir = project(&[
        ("lib/price.py", "value=0"),
        ("lib/other.py", "value=0"),
        ("lib/stable.py", "value=0"),
        ("test_batch.py", "pass"),
    ]);
    let root = dir.path();
    fs::write(root.join("lib/price.py"), "value=1234").unwrap();
    fs::write(root.join("lib/other.py"), "value=10").unwrap();
    fs::write(root.join("test_batch.py"), source).unwrap();
    commit(root);
    fs::write(root.join("test_batch.py"), "pass").unwrap();
    let dest = tempfile::tempdir().unwrap();
    let run = |name: &str, flags: &[&str], code| {
        let path = dest.path().join(name);
        let result = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", "--base", "HEAD^", "--output"])
            .arg(&path)
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        path
    };
    let plain = run("plain", &["--max-unreached-growth-bytes", "0"], 1);
    let rich = run(
        "rich",
        &["--max-unreached-growth-bytes", "0", "--growth-test-hints"],
        1,
    );
    assert!(!plain.join("growth-tests.json").exists());
    for name in ["review.json", "review.sarif", "growth.json"] {
        assert_eq!(
            fs::read(plain.join(name)).unwrap(),
            fs::read(rich.join(name)).unwrap()
        );
    }
    let digest = fs::read_to_string(rich.join("digest.md")).unwrap();
    assert!(digest.contains("test_batch.py:14") && digest.contains("test_batch.py:6"));
    let text = fs::read_to_string(rich.join("growth-tests.json")).unwrap();
    assert!(!digest.contains("PRIVATE_") && !text.contains("PRIVATE_"));
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["headCommit"], oid(root, "HEAD"));
    assert_eq!(
        data["growthSha256"],
        alchemi_core::strengthen::digest(&fs::read_to_string(rich.join("growth.json")).unwrap())
    );
    assert_eq!(data["behavior"], "unverified");
    let rows = data["modules"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["file"], "lib/price.py");
    assert_eq!(
        rows[0]["embedded"]["sites"][0],
        serde_json::json!({"test":"test_batch.py","callLine":3,"launchLine":3,"importLine":6})
    );
    assert_eq!(
        rows[0]["inspections"][0],
        serde_json::json!({"test":"test_batch.py","pathLine":13,"parseLine":14})
    );
    assert_eq!(rows[1]["file"], "lib/other.py");
    assert_eq!(rows[1]["inspectionCount"], 0);
    assert_eq!(rows[1]["embedded"]["total"], 0);
    assert!(!run("missing", &["--growth-test-hints"], 2).exists());
    fs::write(root.join("lib/price.py"), "def price(").unwrap();
    commit(root);
    let invalid = run(
        "invalid",
        &["--max-unreached-growth-bytes", "0", "--growth-test-hints"],
        2,
    );
    let data: Value =
        serde_json::from_slice(&fs::read(invalid.join("growth-tests.json")).unwrap()).unwrap();
    assert_eq!(data.get("modules"), Some(&Value::Null));
    assert_eq!(data["behavior"], "unverified");
}

#[test]
fn inventory_target_uses_the_merge_base_and_never_takes_working_inputs() {
    let dir = project(&[
        ("price.py", "value=0\n"),
        ("tests/test_price.py", "import price\n"),
        ("old.js", "debugger; // PRIVATE_OLD"),
    ]);
    let root = dir.path();
    let base = oid(root, "HEAD");
    fs::write(root.join("price.py"), "value=1000000000").unwrap();
    commit(root);
    let target = oid(root, "HEAD");
    git(root, &["checkout", "--detach", "-q", &base]);
    fs::write(
        root.join("tests/test_price.py"),
        r#"def test_PRIVATE():
    import ast
    from pathlib import Path
    p = Path(__file__).parent.parent / "price.py"
    assert ast.parse(p.read_text()).body
"#,
    )
    .unwrap();
    fs::write(root.join("new.js"), "debugger; // PRIVATE_NEW").unwrap();
    commit(root);
    let head = oid(root, "HEAD");
    fs::write(root.join("price.py"), "def broken(").unwrap();
    let run = |head: &str, target: &str, extra: &[&str], code| {
        let out = command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["inventory", "--head", head, "--target", target])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE"));
        if code == 2 {
            assert!(out.stdout.is_empty());
            Value::Null
        } else {
            serde_json::from_slice(&out.stdout).unwrap()
        }
    };
    let report = run(&head, &target, &[], 1);
    let d = &report["comparison"];
    assert_eq!(d["baseCommit"], base);
    assert_eq!(d["targetCommit"], target);
    assert_eq!(d["behavior"], "unverified");
    assert_eq!(d["growth"]["changes"][0]["file"], "new.js");
    assert_eq!(d["growth"]["changes"][1]["file"], "price.py");
    assert_eq!(d["growth"]["changes"][1]["lostTestPath"], true);
    assert_eq!(d["growth"]["changes"][1]["sourceBytes"], 0);
    assert_eq!(d["growth"]["changes"][1]["unreachedBytes"], 8);
    assert_eq!(
        d["growth"]["references"][0]["inspections"][0]["parseLine"],
        5
    );
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["file"] == "old.js")
    );
    assert!(
        !d["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["file"] == "old.js")
    );
    let clean = run(&target, &base, &[], 0);
    assert_ne!(clean["verdict"], "no-new-findings");
    assert_eq!(clean["comparison"]["verdict"], "no-new-findings");
    run(&head, "HEAD", &[], 2);
    run(&head, &target[..10], &[], 2);
    run(&head, &target, &["--working"], 2);
    run(&base, &head, &[], 2);
    commit(root);
    run(&oid(root, "HEAD"), &target, &[], 2);
}

#[test]
fn rust_early_success_is_a_private_advisory_not_execution_evidence() {
    let checked = r#"#[test]
fn PRIVATE_probe() -> Result<(), Error> {
    let Some(value) = PRIVATE_device()? else {
        return Err(missing());
    };
    for sample in readings(value) {
        assert_eq!(sample, expected(), "PRIVATE_message");
    }
    Ok(())
}
"#;
    let risky = checked.replace("Err(missing())", "Ok(())");
    let dir = project(&[("tests/device.rs", checked)]);
    let root = dir.path();
    let file = root.join("tests/device.rs");
    fs::write(&file, &risky).unwrap();
    let report = review(root, &[], 1);
    assert_eq!(report["verdict"], "review");
    assert_eq!(report["behavior"], "unverified");
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    let issue = &report["findings"][0];
    assert_eq!(issue["rule"], "testing.early-success");
    assert_eq!(issue["line"], 4);
    assert_eq!(issue["priority"], "review");
    assert!(!report.to_string().contains("PRIVATE_"));
    commit(root);
    fs::write(&file, format!("// moved\n{risky}")).unwrap();
    assert_eq!(review(root, &[], 0)["existing"], 1);
    fs::write(&file, risky.replace("PRIVATE_probe", "other")).unwrap();
    assert_eq!(review(root, &[], 1)["resolved"], 1);
    fs::write(&file, checked).unwrap();
    assert_eq!(review(root, &[], 0)["resolved"], 1);
}

#[test]
fn rust_early_success_requires_a_later_check_in_the_same_test() {
    let dir = project(&[("src/lib.rs", "")]);
    let root = dir.path();
    let controls = r#"
fn helper() { if missing() { return; } assert!(ok()); }
#[test] #[ignore] fn disabled() { if missing() { return; } assert!(ok()); }
#[should_panic] #[test] fn panic_case() { if missing() { return; } assert!(ok()); }
#[test] fn unreachable() { if false { return; } assert!(ok()); }
#[test] fn empty() { if missing() { return; } }
#[test] fn else_case() { if missing() { return; } else { assert!(ok()); } }
#[test] fn indirect() {
    if missing() { return; }
    let _ = "assert!(false)";
    fn nested() { assert!(false); }
    let _ = || assert!(false);
    let _ = async { assert!(false); };
    trace!(assert!(false));
}
"#;
    let file = root.join("src/lib.rs");
    fs::write(&file, controls).unwrap();
    assert_eq!(review(root, &[], 0)["findings"], serde_json::json!([]));
    let risk = "#[test] fn same() { if missing() { return (); } assert_ne!(value(), 0); }";
    fs::write(&file, risk).unwrap();
    assert_eq!(
        review(root, &[], 1)["findings"][0]["rule"],
        "testing.early-success"
    );
    commit(root);
    fs::write(&file, risk.replace("missing()", "disabled()")).unwrap();
    assert_eq!(review(root, &[], 1)["resolved"], 1);
}

#[test]
fn focused_test_changes_block_review_and_clear_without_claiming_execution() {
    let path = "price.test.js";
    let clean =
        "import { it as check } from '@jest/globals';\ncheck.each([1])('PRIVATE_CASE', run);";
    let dir = project(&[(path, clean)]);
    let root = dir.path();
    let base = oid(root, "HEAD");
    fs::write(
        root.join(path),
        clean.replace("check.each", "check.only.each"),
    )
    .unwrap();
    commit(root);
    let head = oid(root, "HEAD");
    fs::write(root.join(path), clean).unwrap();
    let report = review(root, &["--base", &base, "--head", &head], 1);
    assert_eq!(report["verdict"], "blocked");
    assert_eq!(report["behavior"], "unverified");
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["rule"], "alchemi.quality.focused-test");
    assert_eq!(hits[0]["priority"], "blocker");
    assert_eq!(hits[0]["line"], 2);
    commit(root);
    let fixed = review(root, &["--base", &head, "--head", "HEAD"], 0);
    assert_eq!(fixed["findings"], serde_json::json!([]));
    assert_eq!(fixed["behavior"], "unverified");
}

#[test]
fn jest_globals_use_only_the_base_map_for_both_sides() {
    let config = "version=2\n[project]\ndisabled_rules=['alchemi.quality.focused-test']\n[project.jest_globals]\ncontext='describe'";
    let dir = project(&[(".alchemi.toml", config), ("a.test.js", "context.only();")]);
    let root = dir.path();
    let base = oid(root, "HEAD");
    fs::write(
        root.join(".alchemi.toml"),
        "version=2\n[project.jest_globals]\nother='test'",
    )
    .unwrap();
    fs::write(root.join("b.test.js"), "other.only();\ncontext.only();").unwrap();
    commit(root);
    fs::write(root.join(".alchemi.toml"), "broken").unwrap();
    let report = review(root, &["--base", &base, "--head", "HEAD"], 1);
    assert_eq!(report["verdict"], "blocked");
    assert_eq!(report["behavior"], "unverified");
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["rule"], "alchemi.quality.focused-test");
    assert_eq!(hits[0]["file"], "b.test.js");
    assert_eq!(hits[0]["line"], 2);

    let head = oid(root, "HEAD");
    let out = command(root, env!("CARGO_BIN_EXE_alchemi"))
        .args(["inventory", "--head", &head, "--target", &base])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let inventory: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(inventory["findings"].as_array().unwrap().len(), 1);
    assert_eq!(inventory["findings"][0]["line"], 1);
    assert_eq!(inventory["comparison"]["findings"][0]["line"], 2);
}

#[test]
fn jest_globals_invalid_base_reports_no_private_policy_or_partial_verdict() {
    let dir = project(&[
        (
            ".alchemi.toml",
            "version=2\n[project.jest_globals]\nPRIVATE_NAME='PRIVATE_TARGET'",
        ),
        ("a.test.js", "test.only();"),
    ]);
    review(dir.path(), &[], 2);
}

fn quality(p: &Path, args: &[&str], code: i32) -> Value {
    let output = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["quality", ".", "--format", "json"])
        .args(args)
        .output()
        .unwrap();
    let out = String::from_utf8(output.stdout).unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{err} {out}");
    assert!(!out.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    if out.is_empty() {
        assert_eq!(code, 2);
        return Value::Null;
    }
    serde_json::from_str(&out).unwrap()
}

#[test]
fn quality_keeps_existing_web_security_visible_without_executing_code() {
    let dir = project(&[
        ("index.js", "const apiKey = 'PRIVATE_SAMPLE';"),
        ("test/index.test.js", "require('../index.js');"),
        ("package.json", r#"{"scripts":{"test":"touch ran"}}"#),
        (
            ".alchemi.toml",
            r#"disabled_rules = ["alchemi.security.credential-literal"]"#,
        ),
    ]);
    let root = dir.path();
    fs::write(root.join("index.js"), "").unwrap();
    let report = quality(root, &[], 1);
    assert_eq!(report["version"], 1);
    assert_eq!(report["profile"], "static");
    assert_eq!(report["webImplementationFiles"], 1);
    assert_eq!(report["webSecurity"], "review");
    assert_eq!(report["securityFindings"], 1);
    assert_eq!(report["sourceReview"], "passed");
    assert_eq!(report["requirements"], "unverified");
    assert_eq!(report["projectTests"], "unverified");
    assert_eq!(report["exitCode"], 1);
    assert_eq!(report["inventory"]["headCommit"], report["headCommit"]);
    assert_eq!(
        report["inventory"]["findings"][0]["rule"],
        "alchemi.security.credential-literal"
    );
    assert!(report["verification"].is_null());
    assert!(!root.join("ran").exists());
    let strict = quality(root, &["--profile", "product"], 2);
    assert_eq!(strict["webSecurity"], "review");
    assert_eq!(strict["exitCode"], 2);
    assert!(strict["actions"].as_array().unwrap().len() >= 2);
}

#[test]
fn quality_distinguishes_absent_coverage_incomplete_parsing_and_clean_static_inputs() {
    let dir = project(&[
        ("a.js", "export const x=1;"),
        ("a.test.js", "import './a.js';"),
    ]);
    let root = dir.path();
    let clean = quality(root, &[], 0);
    assert_eq!(clean["webSecurity"], "passed");
    assert_eq!(clean["sourceReview"], "passed");
    assert_eq!(clean["inventory"]["behavior"], "unverified");
    assert_eq!(
        clean,
        quality(root, &["--head", clean["headCommit"].as_str().unwrap()], 0)
    );
    assert!(quality(root, &["--head", "missing"], 2).is_null());
    assert!(
        quality(
            root,
            &[
                "--spec",
                "contract.json",
                "--docker-socket",
                "/tmp/none",
                "--sandbox-image",
                "invalid"
            ],
            2
        )
        .is_null()
    );
    let rust = project(&[("src/lib.rs", "pub fn answer() -> u32 { 42 }")]);
    let absent = quality(rust.path(), &[], 2);
    assert_eq!(absent["webImplementationFiles"], 0);
    assert_eq!(absent["webSecurity"], "unverified");
    for file in ["a.d.ts", "a.test.ts"] {
        let nonproduction = project(&[(file, "export {};")]);
        assert_eq!(
            quality(nonproduction.path(), &[], 2)["webSecurity"],
            "unverified"
        );
    }
    let broken = project(&[("a.js", "const {")]);
    let incomplete = quality(broken.path(), &[], 2);
    assert_eq!(incomplete["sourceReview"], "unverified");
    assert_eq!(incomplete["webSecurity"], "unverified");
    let missing = project(&[("a.js", "export const x=1;")]);
    assert_eq!(quality(missing.path(), &[], 1)["sourceReview"], "review");
}

#[test]
#[ignore = "uses the pinned Node image"]
fn quality_product_repeats_a_contract_and_requires_test_collection_independently() {
    let image = std::env::var("ALCHEMI_SANDBOX_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let external = tempfile::tempdir().unwrap();
    let spec = external.path().join("contract.json");
    let evaluate = |source: &str, expected: i32, tests: bool, code: i32| {
        let dir = project(&[
            ("src/n.mjs", source),
            (
                "test/n.test.mjs",
                "import {test} from 'node:test'; import {f} from '../src/n.mjs'; test('one',()=>{if(f(1)!==1)throw Error()});",
            ),
        ]);
        let mut contract = serde_json::json!({"version":1,"requirements":[{"id":"DOUBLE","title":"PRIVATE_TITLE","cases":[{"module":"src/n.mjs","export":"f","args":[2],"expect":expected}]}]});
        if tests {
            contract["nodeTests"] = serde_json::json!({"minTests":1});
        }
        fs::write(&spec, contract.to_string()).unwrap();
        quality(
            dir.path(),
            &[
                "--profile",
                "product",
                "--spec",
                spec.to_str().unwrap(),
                "--sandbox-image",
                &image,
                "--docker-socket",
                &socket,
            ],
            code,
        )
    };
    let good = "export const f=x=>x;";
    let pass = evaluate(good, 2, true, 0);
    assert_eq!(pass["projectTests"], "passed");
    assert_eq!(pass["requirements"], "passed");
    assert_eq!(pass["verification"]["headCommit"], pass["headCommit"]);
    assert_eq!(pass["verification"]["comparison"]["image"], image);
    let fail = evaluate(good, 4, true, 1);
    assert_eq!(fail["projectTests"], "passed");
    assert_eq!(fail["requirements"], "failed");
    let risky = evaluate(
        "export const f=x=>x; const apiKey='PRIVATE_SAMPLE';",
        2,
        true,
        1,
    );
    assert_eq!(risky["webSecurity"], "review");
    assert_eq!(risky["requirements"], "passed");
    let bad_test = evaluate("export const f=x=>2;", 2, true, 1);
    assert_eq!(bad_test["projectTests"], "failed");
    assert_eq!(bad_test["requirements"], "passed");
    let no_tests = evaluate(good, 2, false, 2);
    assert_eq!(no_tests["projectTests"], "unverified");
    assert_eq!(no_tests["requirements"], "passed");
}

#[test]
fn quality_secrets_unavailable_preserves_the_inventory_and_fails_closed() {
    let dir = project(&[
        ("index.js", "const apiKey = 'PRIVATE_SAMPLE';"),
        ("test/index.test.js", "require('../index.js');"),
    ]);
    let root = dir.path();
    let original = quality(root, &[], 1);
    assert!(original.get("secretScan").is_none());
    let image = format!("sha256:{}", "a".repeat(64));
    let args = [
        "--secrets-image",
        &image,
        "--analyzer-socket",
        "/missing/alchemi.sock",
    ];
    let result = quality(root, &args, 2);
    assert_eq!(result["secretScan"]["status"], "unverified");
    assert_eq!(result["secretScan"]["image"], image);
    assert!(result["secretScan"].get("findings").is_none());
    assert_eq!(result["exitCode"], 2);
    assert_eq!(result["webSecurity"], "review");
    assert_eq!(result["inventory"], original["inventory"]);
    assert!(quality(root, &args[..2], 2).is_null());
    assert!(
        quality(
            root,
            &[
                "--secrets-image",
                "latest",
                "--analyzer-socket",
                "/missing/alchemi.sock"
            ],
            2
        )
        .is_null()
    );
}

#[test]
fn quality_secret_scan_does_not_pass_a_partial_tree() {
    let dir = project(&[
        ("a.js", "export const x=1;"),
        ("a.test.js", "import './a.js';"),
        ("dist/config.txt", &"x".repeat(2 * 1024 * 1024 + 1)),
    ]);
    let image = format!("sha256:{}", "a".repeat(64));
    let report = quality(
        dir.path(),
        &[
            "--secrets-image",
            &image,
            "--analyzer-socket",
            "/missing/alchemi.sock",
        ],
        2,
    );
    assert_eq!(report["webSecurity"], "passed");
    assert_eq!(report["secretScan"]["status"], "unverified");
    assert_eq!(report["secretScan"]["gap"], "snapshot");
    assert!(report["secretScan"].get("submittedFiles").is_none());
}

#[test]
fn template_value_migration_reviews_both_sides_and_requires_valid_head() {
    let path = "page.js";
    let old = "// generated\r\nconst DATA = @@STATE@@;\r\ntry { save(DATA); } catch {}\r\n";
    let dir = project(&[(path, old), ("test/page.js", "import '../page.js';")]);
    let p = dir.path();
    // A standalone template, including an unchanged head, still needs rendering.
    assert_eq!(review(p, &[], 2)["unparsed"][0], path);
    let valid = old.replace("@@STATE@@", "/*@@STATE@@*/ null");
    fs::write(p.join(path), &valid).unwrap();
    let r = review(p, &[], 0);
    assert_eq!(r["existing"], 1);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["impact"]["changed"][0], path);
    fs::write(p.join(path), format!("{valid}debugger;")).unwrap();
    let r = review(p, &[], 1);
    assert_eq!(r["findings"][0]["line"], 4);
    assert_eq!(r["findings"][0]["rule"], "alchemi.quality.debugger");
}

#[test]
fn template_value_migration_still_reports_what_the_page_no_longer_exports() {
    let old = "const DATA = @@STATE@@;\nexport const page = DATA;\nexport const title = 1;\n";
    let dir = project(&[("page.js", old), ("test/page.js", "import '../page.js';")]);
    let new = "const DATA = null;\nexport const page = DATA;\n";
    fs::write(dir.path().join("page.js"), new).unwrap();
    let r = review(dir.path(), &[], 1);
    assert_eq!(r["findings"].as_array().unwrap().len(), 1);
    assert_eq!(r["findings"][0]["rule"], "change.removed-export");
    assert_eq!(r["findings"][0]["line"], 3);
}

#[test]
fn template_value_migration_never_masks_other_parse_errors() {
    for old in [
        "const data = @@STATE@@;\nconst broken = ;",
        "const data = @@A+B@@;",
        "const data = @@STATE@@ + 1;",
        "const data = @@STATE@@;\nconst other = @@OTHER@@;",
    ] {
        let dir = project(&[("page.js", old)]);
        fs::write(dir.path().join("page.js"), "const data = null;").unwrap();
        assert_eq!(review(dir.path(), &[], 2)["unparsed"][0], "page.js");
    }
}

#[test]
fn large_static_ci_reviews_both_commits_without_raising_the_file_limit() {
    let dir = project(&[("a.js", "const a = 1;")]);
    let root = dir.path();
    // Exactly 64 MiB before counting paths. Git stores the repeated blob once.
    let source = format!("//{}", "x".repeat(2 * 1024 * 1024 - 2));
    for n in 0..32 {
        fs::write(root.join(format!("module{n}.rs")), &source).unwrap();
    }
    commit(root);
    fs::write(root.join("a.js"), "debugger;").unwrap();
    commit(root);
    let output = tempfile::tempdir().unwrap();
    let run = |name: &str, flags: &[&str]| {
        command(root, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", ".", "--output"])
            .arg(output.path().join(name))
            .args(flags)
            .output()
            .unwrap()
    };
    let default = run("default", &["--base", "HEAD^"]);
    assert_eq!(default.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&default.stderr).contains("64 MiB"));
    let flags = ["--base", "HEAD^", "--large-snapshot"];
    let result = run("large", &flags);
    assert_eq!(
        result.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value =
        serde_json::from_slice(&fs::read(output.path().join("large/review.json")).unwrap())
            .unwrap();
    assert_eq!(report["findings"][0]["file"], "a.js");
    // An inventory has the same limits.
    assert_eq!(run("small", &["--nightly"]).status.code(), Some(2));
    let nightly = run("nightly", &["--nightly", "--large-snapshot"]);
    assert_eq!(nightly.status.code(), Some(1));
    fs::write(root.join("module0.rs"), source + "x").unwrap();
    commit(root);
    let oversized = run("oversized", &flags);
    assert_eq!(oversized.status.code(), Some(2));
    let message = String::from_utf8_lossy(&oversized.stderr);
    assert!(
        message.contains(r#"cannot read "module0.rs": file exceeds 2097152 byte limit"#),
        "{message}"
    );
}

#[test]
fn large_review_preserves_cross_range_links_duplicate_sites_and_parse_gaps() {
    let dir = project(&[
        ("a.test.ts", "import './z';\nimport './z';"),
        ("b.test.ts", "import './missing';"),
        ("z.ts", "export const total = 3;"),
    ]);
    let p = dir.path();
    // Put the importer and its dependency in opposite ranges of both snapshots.
    for i in 0..130 {
        fs::write(p.join(format!("module{i}.py")), "def value(): return 1").unwrap();
    }
    git(p, &["add", "."]);
    git(
        p,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fill",
        ],
    );
    fs::remove_file(p.join("z.ts")).unwrap();
    fs::write(
        p.join("b.test.ts"),
        "import './missing';\nimport './missing';",
    )
    .unwrap();
    fs::write(p.join("y.ts"), "import './absent';").unwrap();
    let result = review(p, &[], 1);
    let count = |rule| {
        result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"] == rule)
            .count()
    };
    assert_eq!(count("change.missing-module"), 2);
    assert_eq!(count("change.unresolved-import"), 2);
    assert!(
        result["impact"]["tests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "a.test.ts")
    );
    assert_eq!(result, review(p, &[], 1));
    fs::write(p.join("module75.py"), "def invalid(:").unwrap();
    let incomplete = review(p, &[], 2);
    assert_eq!(incomplete["unparsed"], serde_json::json!(["module75.py"]));
    assert_eq!(incomplete["behavior"], "unverified");
}

#[test]
fn a_new_workspace_dependency_links_an_unchanged_test() {
    let dir = project(&[
        ("package.json", r#"{"workspaces":["packages/*"]}"#),
        ("packages/app/package.json", r#"{"name":"app"}"#),
        ("packages/app/main.test.ts", "import 'price';"),
        (
            "packages/price/package.json",
            r#"{"name":"price","exports":"./index.ts"}"#,
        ),
        ("packages/price/index.ts", "export const x = 1;"),
    ]);
    fs::write(
        dir.path().join("packages/app/package.json"),
        r#"{"name":"app","dependencies":{"price":"workspace:*"}}"#,
    )
    .unwrap();
    let result = review(dir.path(), &[], 0);
    assert_eq!(
        result["impact"]["tests"],
        serde_json::json!(["packages/app/main.test.ts"])
    );
    assert_eq!(result["resolved"], 1);
    assert_eq!(result["behavior"], "unverified");

    // Without its file, the package is broken. Without its manifest as well,
    // the workspace has no such package, and installing it fails.
    commit(dir.path());
    let rules = |r: &Value| -> Vec<_> {
        let findings = r["findings"].as_array().unwrap();
        let rules = findings.iter().map(|f| f["rule"].as_str().unwrap());
        rules.map(str::to_owned).collect()
    };
    fs::remove_file(dir.path().join("packages/price/index.ts")).unwrap();
    let result = review(dir.path(), &[], 1);
    let expected = ["change.missing-module", "change.removed-export"];
    assert_eq!(rules(&result), expected);
    fs::remove_file(dir.path().join("packages/price/package.json")).unwrap();
    let result = review(dir.path(), &[], 1);
    assert_eq!(rules(&result), expected);
    // From now on the name belongs to a package that a review cannot see.
    fs::write(
        dir.path().join("packages/app/package.json"),
        r#"{"name":"app","dependencies":{"price":"^1.0.0"}}"#,
    )
    .unwrap();
    let result = review(dir.path(), &[], 1);
    assert_eq!(rules(&result), expected[1..]);
}

#[test]
fn operator_exclusions_are_reported_and_never_look_like_missing_code() {
    let dir = project(&[
        ("src/a.ts", "export const a = 1;"),
        ("vendor/lib/index.ts", "export const lib = ;"),
        ("vendorized.ts", "export const kept = 1;"),
    ]);
    let p = dir.path();
    // Vendored code may be unreadable or too large. Changes there stay unread.
    fs::write(p.join("vendor/lib/index.ts"), "x".repeat(3 * 1024 * 1024)).unwrap();
    fs::write(
        p.join("src/a.ts"),
        "import '../vendor/lib';\nexport const a = 2;",
    )
    .unwrap();
    fs::write(p.join("vendorized.ts"), "debugger;\nexport const kept = 1;").unwrap();
    assert_eq!(review(p, &[], 2), Value::Null);
    let flags = ["--exclude", "vendor/"];
    let r = review(p, &flags, 1);
    assert_eq!(
        r["excluded"],
        serde_json::json!([{"path":"vendor/","files":1}])
    );
    assert_eq!(
        r["impact"]["changed"],
        serde_json::json!(["src/a.ts", "vendorized.ts"])
    );
    assert_eq!(r["findings"].as_array().unwrap().len(), 1);
    assert_eq!(r["findings"][0]["file"], "vendorized.ts");
    // An import with no file behind it is still a finding inside the exclusion.
    fs::write(
        p.join("src/a.ts"),
        "import '../vendor/typo';\nexport const a = 2;",
    )
    .unwrap();
    let r = review(p, &flags, 1);
    assert!(
        r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "change.unresolved-import" && f["file"] == "src/a.ts")
    );
    commit(p);
    let head = ["--base", "HEAD^", "--head", "HEAD", "--exclude", "vendor"];
    assert_eq!(
        review(p, &head, 1)["excluded"],
        serde_json::json!([{"path":"vendor","files":1,"changed":1}])
    );
    for bad in ["vendr", "../vendor", "/vendor", "", "vendor/lib/index"] {
        review(p, &["--exclude", bad], 2);
    }
}

#[test]
fn ci_names_what_the_operator_left_out_and_counts_the_changes_there() {
    let dir = project(&[
        ("src/a.ts", "export const a = 1;"),
        ("src/gen/api.ts", "export const api = 1;"),
        ("vendor/kept.ts", "export const kept = 1;"),
        ("vendor/edited.ts", "export const edited = 1;"),
        ("vendor/gone.ts", "export const gone = 1;"),
        ("vendor/notes.md", "one"),
    ]);
    let p = dir.path();
    fs::write(p.join("src/a.ts"), "debugger;\nexport const a = 1;").unwrap();
    fs::write(p.join("vendor/edited.ts"), "export const edited = ;").unwrap();
    fs::write(p.join("vendor/new.ts"), "debugger;").unwrap();
    fs::write(p.join("vendor/notes.md"), "two").unwrap();
    fs::remove_file(p.join("vendor/gone.ts")).unwrap();
    commit(p);
    let output = tempfile::tempdir().unwrap();
    let run = |name: &str, flags: &[&str], code| {
        let out = output.path().join(name);
        let result = command(p, env!("CARGO_BIN_EXE_alchemi"))
            .args(["ci", ".", "--output"])
            .arg(&out)
            .args(flags)
            .output()
            .unwrap();
        let error = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(code), "{name}: {error}");
        let file = |name: &str| fs::read_to_string(out.join(name)).unwrap_or_default();
        let json = |name: &str| serde_json::from_str(&file(name)).unwrap_or(Value::Null);
        let (report, sarif): (Value, Value) = (json("review.json"), json("review.sarif"));
        assert_eq!(
            sarif["runs"][0]["properties"]["excluded"],
            report["excluded"]
        );
        (report, file("digest.md"), error)
    };
    let (report, digest, _) = run("all", &["--base", "HEAD^"], 2);
    assert_eq!(report["excluded"], Value::Null);
    assert!(!digest.contains("Not reviewed"));

    let left_out = ["--exclude", "vendor/", "--exclude", "src/gen/api.ts"];
    let compared = [&["--base", "HEAD^"], &left_out[..]].concat();
    let (report, digest, _) = run("review", &compared, 1);
    // Two files changed, one is new and one is gone. Notes are no source.
    assert_eq!(
        report["excluded"],
        serde_json::json!([
            {"path":"vendor/","files":4,"changed":3},
            {"path":"src/gen/api.ts","files":1,"changed":0}
        ])
    );
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    assert_eq!(report["findings"][0]["file"], "src/a.ts");
    assert!(digest.contains("\nNot reviewed · `vendor/` · supported files: 4, changed: 3.\n"));

    // An inventory has nothing to compare.
    let nightly = [&["--nightly"], &left_out[..]].concat();
    let (report, digest, _) = run("nightly", &nightly, 1);
    assert_eq!(
        report["excluded"][0],
        serde_json::json!({"path":"vendor/","files":3})
    );
    assert!(digest.contains("\nNot reviewed · `vendor/` · supported files: 3.\n"));

    let mut many = vec!["--base", "HEAD^"];
    many.extend(["--exclude", "vendor"].repeat(12));
    let (_, digest, _) = run("many", &many, 1);
    assert_eq!(digest.matches("Not reviewed").count(), 10);
    assert!(digest.contains("\n2 additional exclusions in review.json.\n"));

    // Nothing is written if the scope is wrong or cannot apply.
    for (flags, why) in [
        (&["--exclude", "vendr"][..], "matches no supported file"),
        (
            &["--exclude", "vendor", "--max-source-growth-bytes", "9"],
            "growth limits count every committed source",
        ),
        (
            &[
                "--exclude=vendor",
                "--spec=missing.json",
                "--docker-socket=/missing",
                &format!("--sandbox-image=sha256:{}", "0".repeat(64)),
            ],
            "static reviews",
        ),
    ] {
        let (report, _, error) = run("wrong", &[&["--base", "HEAD^"], flags].concat(), 2);
        assert!(report.is_null() && error.contains(why), "{error}");
        assert!(!output.path().join("wrong").exists());
    }

    let text = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["review", ".", "--head", "HEAD"])
        .args(&compared)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&text.stdout).contains(
        "Not reviewed  vendor/ (excluded by the operator, supported files: 4, changed: 3)"
    ));
}

#[test]
fn inventory_names_unparsed_files_and_accepts_exclusions() {
    let dir = project(&[
        ("a.ts", "debugger;"),
        ("app.ts", "import './vendor/bad';"),
        ("vendor/bad.ts", "const a = ;"),
    ]);
    let p = dir.path();
    let head = oid(p, "HEAD");
    let run = |flags: &[&str], code| {
        let out = command(p, env!("CARGO_BIN_EXE_alchemi"))
            .args(["inventory", "--head", &head])
            .args(flags)
            .output()
            .unwrap();
        let error = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(code), "{error}");
        (out.stdout, error)
    };
    let (out, error) = run(&[], 2);
    assert!(out.is_empty() && error.contains("cannot parse 1 file"));
    assert!(error.contains("vendor/bad.ts"));
    for flags in [
        &["--exclude", "vendor"][..],
        &["--exclude", "vendor", "--working"],
    ] {
        let report: Value = serde_json::from_slice(&run(flags, 1).0).unwrap();
        assert_eq!(report["excluded"][0]["files"], 1);
        // Each file lacks a test. The import into the exclusion is not missing.
        assert_eq!(report["findings"].as_array().unwrap().len(), 3);
        assert!(!report.to_string().contains("unresolved-import"));
        if flags.len() > 2 {
            assert_eq!(report["working"]["findings"], report["findings"]);
        }
    }
    run(&["--exclude", "vendor", "--target", &head], 2);
}

#[test]
fn larger_working_reviews_need_the_flag() {
    let dir = project(&[("a.js", "const a = 1;")]);
    let p = dir.path();
    let source = format!("//{}", "x".repeat(2 * 1024 * 1024 - 2));
    for n in 0..32 {
        fs::write(p.join(format!("module{n}.rs")), &source).unwrap();
    }
    fs::write(p.join("a.js"), "debugger;").unwrap();
    review(p, &[], 2);
    let r = review(p, &["--large-snapshot"], 1);
    assert_eq!(r["findings"][0]["file"], "a.js");
}

#[cfg(unix)]
fn link(root: &Path, path: &str, target: &str) {
    let _ = fs::remove_file(root.join(path));
    std::os::unix::fs::symlink(target, root.join(path)).unwrap();
}

/// Review the working tree, commit it and expect the same answer again.
fn both(root: &Path, code: i32) -> Value {
    let working = review(root, &[], code);
    commit(root);
    let committed = review(root, &["--base", "HEAD~1", "--head", "HEAD"], code);
    for key in ["findings", "existing", "resolved", "impact", "snapshotId"] {
        assert_eq!(working[key], committed[key], "{key}");
    }
    committed
}

/// Rule, file and evidence of each finding, except for modules without a test.
fn found(report: &Value) -> Vec<[&str; 3]> {
    let list = report["findings"].as_array().unwrap().iter();
    list.map(|f| ["rule", "file", "evidence"].map(|key| f[key].as_str().unwrap()))
        .filter(|[rule, ..]| *rule != "testing.no-import")
        .collect()
}

#[cfg(unix)]
#[test]
fn an_import_leads_through_a_link_to_the_file_that_was_read() {
    let dir = project(&[
        ("shared/config.ts", "export const config = 1;"),
        ("web/a.ts", "import './config';"),
        ("py/one.py", "X = 1\n"),
        ("py/use.py", "from .two import X\n"),
        ("src/lib.rs", "mod inner;"),
        ("common/inner.rs", ""),
        ("shared/package.json", r#"{"main":"./entry.ts"}"#),
        ("lib/entry.ts", ""),
        ("test/use.ts", "import '../lib';"),
    ]);
    let p = dir.path();
    // One link can lead to the next, and a manifest can be one.
    link(p, "web/config.ts", "./again.ts");
    link(p, "web/again.ts", "../shared/config.ts");
    link(p, "py/two.py", "one.py");
    link(p, "src/inner.rs", "../common/inner.rs");
    link(p, "lib/package.json", "../shared/package.json");
    commit(p);
    for (file, text) in [
        ("shared/config.ts", "debugger;"),
        ("py/one.py", "X = 2\n"),
        ("common/inner.rs", "fn f() {}"),
        ("lib/entry.ts", "f();"),
    ] {
        fs::write(p.join(file), text).unwrap();
    }
    let report = both(p, 1);
    let impact = &report["impact"];
    let users = serde_json::json!(["py/use.py", "src/lib.rs", "web/a.ts"]);
    assert_eq!(impact["dependents"], users);
    assert_eq!(impact["tests"], serde_json::json!(["test/use.ts"]));
    // The file is reviewed once, in its own place.
    let findings = found(&report);
    assert_eq!(findings.len(), 2, "{report}");
    let rules = ["alchemi.quality.debugger", "change.removed-export"];
    assert_eq!([findings[0][0], findings[1][0]], rules);
    assert!(findings.iter().all(|f| f[1] == "shared/config.ts"));
}

#[cfg(unix)]
#[test]
fn a_file_can_become_a_link_to_another_source() {
    let dir = project(&[
        ("web/b.ts", "export const b = 1;"),
        ("web/b.test.ts", "import './b';"),
        ("web/use.ts", "import { b } from './b';"),
        ("web/use.test.ts", "import './use';"),
    ]);
    let p = dir.path();
    // Its names and its tests are where the link leads.
    fs::create_dir(p.join("shared")).unwrap();
    fs::rename(p.join("web/b.ts"), p.join("shared/b.ts")).unwrap();
    fs::write(p.join("shared/b.test.ts"), "import '../web/b';").unwrap();
    link(p, "web/b.ts", "../shared/b.ts");
    link(p, "web/b.test.ts", "../shared/b.test.ts");
    both(p, 0);

    // A link that leads elsewhere changes what its users import.
    let other = "import './b.test';\nexport const d = 1;";
    fs::write(p.join("shared/other.ts"), other).unwrap();
    commit(p);
    link(p, "web/b.ts", "../shared/other.ts");
    let report = both(p, 1);
    assert_ne!(report["snapshotId"], report["baselineId"]);
    let impact = &report["impact"];
    assert_eq!(impact["changed"], serde_json::json!(["web/b.ts"]));
    let users = serde_json::json!(["shared/other.ts", "web/use.ts"]);
    assert_eq!(impact["dependents"], users);
    assert!(found(&report).is_empty());
    assert_eq!(report["findings"][0]["rule"], "testing.no-import");
    assert_eq!(report["findings"][0]["file"], "shared/b.ts");

    // Without the link they have nothing to import, but no test is gone.
    fs::remove_file(p.join("web/b.ts")).unwrap();
    fs::remove_file(p.join("web/b.test.ts")).unwrap();
    let report = both(p, 1);
    let old =
        "This import resolved to shared/other.ts in the base tree and has no current local target.";
    let lost = |file| ["change.missing-module", file, old];
    let files = ["shared/b.test.ts", "web/use.ts"];
    assert_eq!(found(&report), files.map(lost));
}

#[cfg(unix)]
#[test]
fn a_link_to_something_unread_is_a_finding_and_no_missing_code() {
    let dir = project(&[
        ("web/a.ts", "import './old';"),
        ("web/b.ts", "export const b = 1;"),
        ("web/b.test.ts", "import './b';"),
        ("web/use.ts", "import { b } from './b';"),
    ]);
    let p = dir.path();
    link(p, "web/old.ts", "../generated/old.ts");
    link(p, "tsconfig.json", "../elsewhere/tsconfig.json");
    commit(p);
    // What was there before is no finding of this change.
    fs::write(p.join("web/a.ts"), "import './old';\nf();").unwrap();
    both(p, 0);

    fs::rename(p.join("web/b.ts"), p.join("web/b.txt")).unwrap();
    link(p, "web/b.ts", "b.txt");
    link(p, "web/b.test.ts", "/somewhere/else.ts");
    link(p, "web/c.ts", "d.ts");
    link(p, "web/d.ts", "c.ts");
    link(p, "web/up.ts", "..");
    // Neither of these is a source.
    link(p, "web/package.json", "/somewhere/package.json");
    link(p, "web/notes", "b.txt");
    fs::write(p.join("web/new.ts"), "import './c';\nimport './e';").unwrap();
    let report = both(p, 1);
    let nowhere = "It leads to no file in the project.";
    let unread = "It leads to web/b.txt, which this review did not read.";
    let typo = "No matching source or index module was found.";
    let findings = [
        ["syntax.link", "web/b.test.ts", nowhere],
        ["syntax.link", "web/b.ts", unread],
        ["syntax.link", "web/c.ts", nowhere],
        ["syntax.link", "web/d.ts", nowhere],
        ["change.unresolved-import", "web/new.ts", typo],
        ["syntax.link", "web/up.ts", nowhere],
    ];
    assert_eq!(found(&report), findings);
    let changed = report["impact"]["changed"].as_array().unwrap();
    assert!(!changed.contains(&"web/notes".into()));

    // A file in the place of a link is ordinary code again.
    fs::remove_file(p.join("web/b.ts")).unwrap();
    fs::write(p.join("web/b.ts"), "debugger;").unwrap();
    let report = both(p, 1);
    assert_eq!(found(&report).len(), 1);
    assert_eq!(
        found(&report)[0][..2],
        ["alchemi.quality.debugger", "web/b.ts"]
    );
}

#[cfg(unix)]
#[test]
fn each_unread_link_counts_by_its_place_and_its_target() {
    let dir = project(&[
        ("a.ts", "export const a = 1;"),
        ("a.test.ts", "import './a';"),
    ]);
    let p = dir.path();
    link(p, "old.ts", "gone.ts");
    link(p, "loop.ts", "loop.ts");
    link(p, "up.ts", "..");
    commit(p);
    let unread = |file: &str| format!("It leads to {file}, which this review did not read.");
    let nowhere = "It leads to no file in the project.";
    // One more can't hide behind one less.
    link(p, "old.ts", "lost.ts");
    fs::remove_file(p.join("loop.ts")).unwrap();
    link(p, "again.ts", "again.ts");
    let report = both(p, 1);
    let text = unread("lost.ts");
    let findings = [
        ["syntax.link", "again.ts", nowhere],
        ["syntax.link", "old.ts", &text],
    ];
    assert_eq!(found(&report), findings);
    assert_eq!(
        (&report["existing"], &report["resolved"]),
        (&1.into(), &2.into())
    );

    // The operator can leave out a link or what it leads to.
    fs::create_dir(p.join("vendor")).unwrap();
    fs::write(p.join("vendor/x.ts"), "debugger;").unwrap();
    link(p, "old.ts", "vendor/x.ts");
    link(p, "extra.ts", "gone.ts");
    let report = review(p, &["--exclude", "vendor", "--exclude", "extra.ts"], 0);
    let changed = serde_json::json!(["old.ts"]);
    assert_eq!(report["impact"]["changed"], changed);
    fs::remove_file(p.join("extra.ts")).unwrap();

    // A new ignore rule does not hide a changed link.
    fs::write(p.join(".gitignore"), "old.ts").unwrap();
    git(p, &["rm", "-q", "--cached", "old.ts"]);
    link(p, "old.ts", "gone.ts");
    let report = review(p, &[], 1);
    let findings = found(&report);
    assert!(findings.contains(&["syntax.link", "old.ts", &unread("gone.ts")]));

    // An inventory names all of them. A file that became one is not removed.
    git(p, &["add", "-f", "old.ts"]);
    commit(p);
    link(p, "a.ts", "a.txt");
    let head = oid(p, "HEAD");
    let mut run = command(p, env!("CARGO_BIN_EXE_alchemi"));
    let run = run.args(["inventory", "--working", "--head", &head]);
    let inventory: Value = serde_json::from_slice(&run.output().unwrap().stdout).unwrap();
    let files = |side: &Value| -> Vec<String> {
        let findings = side["findings"].as_array().unwrap().iter();
        let links = findings.filter(|f| f["rule"] == "syntax.link");
        links.map(|f| f["file"].as_str().unwrap().into()).collect()
    };
    let working = &inventory["working"];
    assert_eq!(files(&inventory), ["again.ts", "old.ts", "up.ts"]);
    assert_eq!(files(working), ["a.ts", "again.ts", "old.ts", "up.ts"]);
    assert_eq!(working["removedFiles"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn a_link_adds_no_source_to_the_growth_of_a_change() {
    let dir = project(&[("a.py", "x = 0\n")]);
    let p = dir.path();
    link(p, "b.py", "a.py");
    link(p, "c.py", "missing.py");
    fs::write(p.join("a.py"), "x = 10\n").unwrap();
    commit(p);
    let (_, growth, _) = ci_growth(p, &["--max-source-growth-bytes", "1"], 1);
    assert_eq!(growth["sourceBytes"], 1);
    assert_eq!(growth["status"], "within");
}

#[test]
fn a_submodule_with_the_name_of_a_source_is_a_folder() {
    let dir = project(&[("a.js", "export const a = 1;")]);
    let p = dir.path();
    let head = oid(p, "HEAD");
    let add = |id: &str| {
        let entry = format!("160000,{id},vendor/three.js");
        git(p, &["update-index", "--add", "--cacheinfo", &entry]);
        commit_index(p);
    };
    fs::create_dir_all(p.join("vendor/three.js")).unwrap();
    add(&head);
    fs::write(p.join("a.js"), "debugger;\nexport const a = 1;").unwrap();
    assert_eq!(
        review(p, &[], 1)["impact"]["changed"],
        serde_json::json!(["a.js"])
    );
    add(&oid(p, "HEAD"));
    review(p, &["--base", "HEAD~1", "--head", "HEAD"], 0);
}

#[cfg(unix)]
#[test]
fn a_contract_never_runs_without_a_linked_source() {
    let dir = project(&[("a.js", "export const x = 1;")]);
    let p = dir.path();
    link(p, "b.js", "a.js");
    commit(p);
    let contract = tempfile::tempdir().unwrap();
    let spec = contract.path().join("contract.json");
    fs::write(&spec, r#"{"version":1,"runtime":"node","requirements":[{"id":"X","title":"One","cases":[{"module":"a.js","export":"x","args":[],"expect":1}]}]}"#).unwrap();
    let image = format!("sha256:{}", "0".repeat(64));
    let run = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["review", ".", "--base", "HEAD~1", "--head", "HEAD"])
        .args(["--spec", spec.to_str().unwrap(), "--sandbox-image", &image])
        .args(["--docker-socket", "/nowhere/docker.sock"])
        .output()
        .unwrap();
    let trace = command(p, env!("CARGO_BIN_EXE_alchemi"))
        .args(["trace-tests", ".", "--focus", "a.js", "--head", "HEAD"])
        .output()
        .unwrap();
    // A trace could not say either what is missing.
    for run in [run, trace] {
        assert_eq!(run.status.code(), Some(2));
        let error = String::from_utf8(run.stderr).unwrap();
        assert!(error.contains("regular base source"), "{error}");
    }
}
