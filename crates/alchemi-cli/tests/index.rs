use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn run(root: &Path, cache: &Path, flags: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("index")
        .arg(root)
        .arg("--cache")
        .arg(cache)
        .args(flags)
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_"));
    }
    assert_eq!(
        output.status.code(),
        Some(if ok { 0 } else { 2 }),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if ok {
        serde_json::from_slice(&output.stdout).unwrap()
    } else {
        assert!(output.stdout.is_empty());
        Value::Null
    }
}

fn db(cache: &Path) -> PathBuf {
    fs::read_dir(cache).unwrap().next().unwrap().unwrap().path()
}

#[test]
fn a_file_that_fills_the_memory_is_named() {
    let (root, cache) = (tempdir().unwrap(), tempdir().unwrap());
    fs::write(root.path().join("a.ts"), "a<b,".repeat(16_000)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("index")
        .arg(root.path())
        .arg("--cache")
        .arg(cache.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.starts_with("alchemi: \"a.ts\" needs more"), "{error}");
}

#[test]
fn warm_index_follows_end_to_end_and_node_test_imports() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let cache = tempdir().unwrap();
    fs::create_dir(root.join("e2e")).unwrap();
    fs::write(root.join("cart.ts"), "export const count=3;").unwrap();
    fs::write(root.join("e2e/cart.mjs"), "import '../cart';").unwrap();
    fs::write(root.join("test-cart.mjs"), "import './cart';").unwrap();
    fs::write(root.join("cart-test-helper.ts"), "import './cart';").unwrap();
    run(root, cache.path(), &[], true);
    let warm = run(root, cache.path(), &["--focus", "cart.ts"], true);
    assert_eq!(warm["parsed"], 0);
    assert_eq!(
        warm["impact"]["tests"],
        json!(["e2e/cart.mjs", "test-cart.mjs"])
    );
    assert_eq!(warm["impact"]["dependents"], json!(["cart-test-helper.ts"]));
}

#[test]
fn mixed_graph_is_reusable_and_private() {
    let cache = tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/graph");
    let cold = run(&root, cache.path(), &[], true);
    assert_eq!(cold["parsed"], 9);
    assert_eq!(cold["reused"], 0);
    let web = &cold["files"]["web/api.ts"];
    assert_eq!(web["imports"][0]["target"], "web/price.ts");
    assert_eq!(web["calls"][0]["target"]["file"], "web/price.ts");
    assert_eq!(web["calls"][0]["caller"], "total");
    assert_eq!(
        web["routes"][0],
        json!({"method":"POST","line":3,"handler":"total"})
    );
    let py = &cold["files"]["python/api.py"];
    assert_eq!(
        py["routes"][0],
        json!({"method":"GET","line":15,"handler":"total"})
    );
    assert!(
        py["calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|call| call["target"]["file"] == "python/pricing.py")
    );
    let swift = &cold["files"]["swift/Summary.swift"];
    assert_eq!(swift["symbols"][0]["name"], "Summary");
    assert_eq!(
        swift["calls"][0]["target"],
        json!({"file":"swift/Price.swift","line":3})
    );
    assert_eq!(
        cold["files"]["swift/Price.swift"]["imports"][0]["name"],
        "Foundation"
    );
    let warm = run(&root, cache.path(), &["--focus", "web/price.ts"], true);
    assert_eq!(warm["parsed"], 0);
    assert_eq!(warm["reused"], 9);
    assert_eq!(warm["snapshotId"], cold["snapshotId"]);
    assert_eq!(warm["impact"]["tests"], json!(["web/tests/api.test.ts"]));
    assert_eq!(warm["impact"]["dependents"], json!(["web/api.ts"]));
    assert_eq!(warm["files"].as_object().unwrap().len(), 3);
    let py_focus = run(&root, cache.path(), &["--focus", "python/pricing.py"], true);
    assert_eq!(py_focus["impact"]["tests"], json!(["python/test_api.py"]));
    let path = db(cache.path());
    assert!(!String::from_utf8_lossy(&fs::read(&path).unwrap()).contains("PRIVATE_"));
    let conn = Connection::open(path).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM routes", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn single_edit_deletion_and_failed_parse_are_atomic() {
    let tmp = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let path = tmp.path();
    let source = path.join("lib.ts");
    fs::write(&source, "export function one(){return 1}").unwrap();
    fs::write(path.join("app.ts"), "import {one} from './lib'; one();").unwrap();
    fs::write(path.join(".gitignore"), "skip.ts").unwrap();
    fs::write(path.join("skip.ts"), "broken {{{").unwrap();
    let initial = run(path, cache.path(), &[], true);
    fs::write(&source, "export function two(){return 1}").unwrap();
    let edit = run(path, cache.path(), &[], true);
    assert_eq!(edit["parsed"], 1);
    assert_eq!(edit["reused"], 1);
    assert_ne!(initial["snapshotId"], edit["snapshotId"]);
    assert!(edit["files"]["app.ts"]["calls"][0].get("target").is_none());
    assert_eq!(edit["impact"]["dependents"], json!(["app.ts"]));
    fs::write(&source, "export function one(){return 1}").unwrap();
    fs::write(path.join("z.ts"), "const PRIVATE_FAIL = ;").unwrap();
    run(path, cache.path(), &[], false);
    fs::remove_file(path.join("z.ts")).unwrap();
    assert_eq!(run(path, cache.path(), &[], true)["parsed"], 1);
    fs::remove_file(&source).unwrap();
    let deleted = run(path, cache.path(), &[], true);
    assert_eq!(deleted["removed"], 1);
    assert_eq!(deleted["parsed"], 0);
    assert_eq!(deleted["impact"]["dependents"], json!(["app.ts"]));
    assert!(
        deleted["files"]["app.ts"]["imports"][0]
            .get("target")
            .is_none()
    );
    fs::write(path.join("lib.js"), "export function one(){}").unwrap();
    let added = run(path, cache.path(), &[], true);
    assert_eq!(
        added["files"]["app.ts"]["calls"][0]["target"]["file"],
        "lib.js"
    );
    assert_eq!(added["parsed"], 1);
}

#[test]
fn refuses_project_cache_unknown_focus_and_damaged_records() {
    let tmp = tempdir().unwrap();
    let cache = tempdir().unwrap();
    fs::write(tmp.path().join("a.js"), "start()").unwrap();
    run(tmp.path(), tmp.path(), &[], false);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    run(tmp.path(), cache.path(), &["--focus", "missing.ts"], false);
    let summary = run(tmp.path(), cache.path(), &["--summary"], true);
    assert_eq!(summary["parsed"], 1);
    assert!(summary.get("files").is_none());
    let path = db(cache.path());
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE files SET facts='{}'", [])
        .unwrap();
    run(tmp.path(), cache.path(), &[], false);
    fs::write(path, b"PRIVATE_FOREIGN").unwrap();
    run(tmp.path(), cache.path(), &[], false);
    assert_eq!(fs::read(db(cache.path())).unwrap(), b"PRIVATE_FOREIGN");
}

#[test]
#[ignore = "release benchmark, run make check-index"]
fn benchmark_single_edit() {
    use std::time::Instant;
    let project = tempdir().unwrap();
    let root = project.path();
    let warm = tempdir().unwrap();
    for i in 0..250 {
        let dir = root.join(format!("module{i}"));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("price.ts"),
            include_str!("../../../fixtures/graph/web/price.ts"),
        )
        .unwrap();
        fs::write(
            dir.join("api.ts"),
            include_str!("../../../fixtures/graph/web/api.ts"),
        )
        .unwrap();
        fs::write(
            dir.join("Price.swift"),
            include_str!("../../../fixtures/graph/swift/Price.swift"),
        )
        .unwrap();
        fs::write(
            dir.join("pricing.py"),
            include_str!("../../../fixtures/graph/python/pricing.py"),
        )
        .unwrap();
    }
    let measure = |cache: &Path| {
        let start = Instant::now();
        let data = run(root, cache, &["--summary"], true);
        (start.elapsed().as_micros(), data)
    };
    assert_eq!(measure(warm.path()).1["parsed"], 1000);
    assert_eq!(measure(warm.path()).1["parsed"], 0);
    let mut full = vec![];
    let mut edits = vec![];
    for change in 0..21 {
        let cold = tempdir().unwrap();
        fs::write(
            root.join("module0/price.ts"),
            format!(
                "export function price(count: number) {{ return count * {}; }}\n",
                3 + change % 2
            ),
        )
        .unwrap();
        let ((cold_us, baseline), (warm_us, incremental)) = if change % 2 == 0 {
            (measure(cold.path()), measure(warm.path()))
        } else {
            let edit = measure(warm.path());
            (measure(cold.path()), edit)
        };
        assert_eq!(baseline["parsed"], 1000);
        assert_eq!(incremental["parsed"], 1);
        assert_eq!(incremental["reused"], 999);
        assert_eq!(
            incremental["impact"]["dependents"],
            json!(["module0/api.ts"])
        );
        for key in ["snapshotId", "symbols", "imports", "routes", "calls"] {
            assert_eq!(baseline[key], incremental[key]);
        }
        full.push(cold_us);
        edits.push(warm_us);
    }
    for (mode, mut times) in [("rebuild", full), ("edit", edits)] {
        let raw = times.clone();
        times.sort_unstable();
        println!(
            "{}",
            json!({"mode":mode,"samplesUs":raw,"p50":times[10],"p95":times[19],
            "medianIntervalUs":[times[5],times[15]],"machine":std::env::consts::ARCH,"os":std::env::consts::OS})
        );
        if mode == "edit" {
            assert!(times[19] < 200_000, "single-edit p95 exceeded 200 ms");
        }
    }
}

#[test]
fn ambiguous_swift_targets_invalidate_unchanged_callers_and_tests() {
    let root = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let project = root.path();
    fs::write(
        project.join("First.swift"),
        "func value() -> Int { return 1 }\n",
    )
    .unwrap();
    fs::write(
        project.join("Display.swift"),
        "func show() -> Int { return value() }\n",
    )
    .unwrap();
    fs::write(
        project.join("DisplayTests.swift"),
        "func testShow() { show() }\n",
    )
    .unwrap();
    run(project, cache.path(), &[], true);
    let second = project.join("Second.swift");
    fs::write(&second, "func value(_ i: Int) -> Int { return i }\n").unwrap();
    let changed = run(project, cache.path(), &[], true);
    assert_eq!(changed["parsed"], 1);
    assert!(
        changed["files"]["Display.swift"]["calls"][0]
            .get("target")
            .is_none()
    );
    assert_eq!(changed["impact"]["dependents"], json!(["Display.swift"]));
    assert_eq!(changed["impact"]["tests"], json!(["DisplayTests.swift"]));
    fs::remove_file(second).unwrap();
    let restored = run(project, cache.path(), &[], true);
    assert_eq!(restored["parsed"], 0);
    assert_eq!(restored["impact"]["tests"], json!(["DisplayTests.swift"]));
    let fresh = tempdir().unwrap();
    assert_eq!(
        restored["files"],
        run(project, fresh.path(), &[], true)["files"]
    );
}

#[cfg(unix)]
#[test]
fn project_aliases_symlinks_and_linked_caches_never_redirect_writes() {
    use std::os::unix::fs::symlink;
    let project = tempdir().unwrap();
    let other = tempdir().unwrap();
    let cache = tempdir().unwrap();
    fs::write(project.path().join("app.js"), "start();").unwrap();
    let outside = other.path().join("skip.ts");
    fs::write(&outside, "PRIVATE_INVALID {{{").unwrap();
    symlink(&outside, project.path().join("bad.ts")).unwrap();
    let alias = other.path().join("alias");
    symlink(project.path(), &alias).unwrap();
    run(project.path(), &alias, &[], false);
    assert_eq!(run(project.path(), cache.path(), &[], true)["indexed"], 1);
    let path = db(cache.path());
    fs::remove_file(&path).unwrap();
    symlink(&outside, &path).unwrap();
    run(project.path(), cache.path(), &[], false);
    fs::remove_file(&path).unwrap();
    fs::hard_link(&outside, &path).unwrap();
    run(project.path(), cache.path(), &[], false);
    assert_eq!(fs::read_to_string(outside).unwrap(), "PRIVATE_INVALID {{{");
}

#[test]
fn separate_projects_cannot_reuse_each_others_metadata() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    let cache = tempdir().unwrap();
    for dir in [&a, &b] {
        fs::write(dir.path().join("lib.js"), "export const work = () => 1;").unwrap();
    }
    let initial = run(a.path(), cache.path(), &[], true);
    let first = db(cache.path());
    let other = run(b.path(), cache.path(), &[], true);
    assert_eq!(other["parsed"], 1);
    assert_eq!(initial["snapshotId"], other["snapshotId"]);
    let second = fs::read_dir(cache.path())
        .unwrap()
        .map(|p| p.unwrap().path())
        .find(|p| p != &first)
        .unwrap();
    fs::copy(&first, &second).unwrap();
    run(b.path(), cache.path(), &[], false);
    assert_eq!(run(a.path(), cache.path(), &[], true)["reused"], 1);
}

#[test]
fn build_metadata_relinks_unchanged_sources_and_tests() {
    let tmp = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let root = tmp.path();
    for dir in ["src", "tests"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let config = root.join("tsconfig.json");
    let layout =
        r#"{"compilerOptions":{"rootDir":"src","outDir":"dist"},"comment":"PRIVATE_CONFIG"}"#;
    fs::write(&config, layout).unwrap();
    fs::write(root.join("src/a.ts"), "export function fee(){return 1;}").unwrap();
    fs::write(
        root.join("tests/a.test.mjs"),
        "import {fee} from '../dist/a.js'; fee();",
    )
    .unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\nname='runner'\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main(){}").unwrap();
    fs::write(
        root.join("tests/run.rs"),
        r#"const BIN:&str=env!("CARGO_BIN_EXE_runner");"#,
    )
    .unwrap();
    let cold = run(root, cache.path(), &[], true);
    assert_eq!(
        cold["files"]["tests/a.test.mjs"]["calls"][0]["target"]["file"],
        "src/a.ts"
    );
    assert_eq!(
        cold["files"]["tests/run.rs"]["imports"][0]["target"],
        "src/main.rs"
    );
    let warm = run(root, cache.path(), &["--focus", "src/a.ts"], true);
    assert_eq!(warm["reused"], 6);
    assert_eq!(warm["impact"]["tests"], json!(["tests/a.test.mjs"]));
    fs::remove_file(&config).unwrap();
    let lost = run(root, cache.path(), &[], true);
    assert_eq!(lost["removed"], 1);
    assert_eq!(lost["reused"], 5);
    assert!(lost["files"]["tests/a.test.mjs"]["imports"][0]["target"].is_null());
    assert!(lost["files"]["tests/a.test.mjs"]["calls"][0]["target"].is_null());
    assert_eq!(lost["impact"]["tests"], warm["impact"]["tests"]);
    fs::write(config, layout).unwrap();
    let restored = run(root, cache.path(), &[], true);
    assert_eq!(cold["files"], restored["files"]);
    assert_eq!(cold["snapshotId"], restored["snapshotId"]);
    fs::write(root.join("Cargo.toml"), "[package]\nname='other'\n").unwrap();
    let changed = run(root, cache.path(), &[], true);
    assert_eq!(changed["parsed"], 1);
    assert_eq!(changed["reused"], 5);
    assert_eq!(changed["impact"]["tests"], json!(["tests/run.rs"]));
    assert!(changed["files"]["tests/run.rs"]["imports"][0]["target"].is_null());
    assert!(!String::from_utf8_lossy(&fs::read(db(cache.path())).unwrap()).contains("PRIVATE_"));
}

#[test]
fn python_file_loads_relink_when_a_target_appears_and_disappears() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let cache = tempdir().unwrap();
    fs::create_dir(root.join("tests")).unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    let test = "tests/test_price.py";
    let target = "lib/price.py";
    fs::write(
        root.join(test),
        include_str!("../../../fixtures/python-file-links/tests/test_price.py"),
    )
    .unwrap();
    let cold = run(root, cache.path(), &[], true);
    assert_eq!(cold["parsed"], 1);
    fs::write(
        root.join(target),
        include_str!("../../../fixtures/python-file-links/lib/price.py"),
    )
    .unwrap();
    let warm = run(root, cache.path(), &["--focus", target], true);
    assert_eq!(warm["parsed"], 1);
    assert_eq!(warm["impact"]["tests"], json!([test]));
    let imports = warm["files"][test]["imports"].as_array().unwrap();
    assert!(
        imports
            .iter()
            .any(|i| i["target"] == target && i["line"] == 5)
    );
    assert!(
        !String::from_utf8_lossy(&fs::read(db(cache.path())).unwrap()).contains("PRIVATE_LABEL")
    );
    // Simulate an intact previous-version row without file-loader sites.
    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = alchemi_core::source_sha256(&fs::read(root.join(test)).unwrap());
    let mut legacy = warm["files"][test].clone();
    legacy["imports"]
        .as_array_mut()
        .unwrap()
        .retain(|i| i["target"] != target);
    let facts = legacy.to_string();
    let checksum = alchemi_core::fingerprint([test, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, test],
    )
    .unwrap();
    drop(conn);
    let upgraded = run(root, cache.path(), &["--focus", target], true);
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["snapshotId"], warm["snapshotId"]);
    assert_eq!(upgraded["impact"], warm["impact"]);
    assert_eq!(run(root, cache.path(), &[], true)["parsed"], 0);
    fs::remove_file(root.join(target)).unwrap();
    let removed = run(root, cache.path(), &[], true);
    assert_eq!(removed["parsed"], 0);
    assert_eq!(removed["impact"]["tests"], json!([test]));
    assert_eq!(removed["snapshotId"], cold["snapshotId"]);
}

#[test]
fn import_queries_refresh_old_typescript_facts_without_changing_snapshot_ids() {
    let dir = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let root = dir.path();
    let file = "adapter.test.ts";
    fs::write(root.join("source.js"), "export const price=1;").unwrap();
    fs::write(
        root.join(file),
        "async function read() { return await load<typeof import('./source.js')>(value); }",
    )
    .unwrap();
    let run_index = || run(root, cache.path(), &["--focus", "source.js"], true);
    let cold = run_index();
    let sites = &cold["files"][file];
    assert_eq!(sites["imports"][0]["target"], "source.js");
    assert_eq!(sites["calls"].as_array().unwrap().len(), 1);
    assert_eq!(sites["calls"][0]["name"], "load");
    assert_eq!(cold["impact"]["tests"], json!([file]));
    assert_eq!(run_index()["parsed"], 0);

    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = alchemi_core::source_sha256(&fs::read(root.join(file)).unwrap());
    let mut stale = sites.clone();
    stale["calls"] = json!([]);
    let facts = stale.to_string();
    let checksum = alchemi_core::fingerprint([file, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, file],
    )
    .unwrap();
    drop(conn);
    let upgraded = run_index();
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["reused"], 1);
    assert_eq!(cold["snapshotId"], upgraded["snapshotId"]);
    assert_eq!(cold["files"], upgraded["files"]);
    assert_eq!(run_index()["parsed"], 0);
}

#[test]
fn workspace_exports_relink_on_a_manifest_only_edit() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let cache = tempdir().unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["lib"],"devDependencies":{"prices":"workspace:^"}}"#,
    )
    .unwrap();
    let manifest = root.join("lib/package.json");
    fs::write(&manifest, r#"{"name":"prices","exports":"./a.js"}"#).unwrap();
    for file in ["lib/a.js", "lib/b.js"] {
        fs::write(root.join(file), "export function price() {}").unwrap();
    }
    fs::write(
        root.join("cart.test.ts"),
        "import {price} from 'prices'; price()",
    )
    .unwrap();
    let index = || run(root, cache.path(), &[], true);
    let initial = index();
    let test = "cart.test.ts";
    assert_eq!(initial["files"][test]["imports"][0]["target"], "lib/a.js");
    assert_eq!(
        initial["files"][test]["calls"][0]["target"]["file"],
        "lib/a.js"
    );
    assert_eq!(index()["parsed"], 0);
    fs::write(&manifest, r#"{"name":"prices","exports":"./b.js"}"#).unwrap();
    let moved = index();
    assert_eq!(moved["parsed"], 1);
    assert_eq!(moved["impact"]["tests"], json!([test]));
    assert_eq!(moved["files"][test]["imports"][0]["target"], "lib/b.js");
    assert_eq!(
        moved["files"][test]["calls"][0]["target"]["file"],
        "lib/b.js"
    );
    assert_ne!(initial["snapshotId"], moved["snapshotId"]);
    fs::remove_file(manifest).unwrap();
    let gone = index();
    assert!(gone["files"][test]["imports"][0]["target"].is_null());
    assert_eq!(gone["impact"]["tests"], json!([test]));
}

#[test]
fn names_relink_when_only_the_settings_change() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let cache = tempdir().unwrap();
    for folder in ["src", "lib"] {
        fs::create_dir(root.join(folder)).unwrap();
        let file = root.join(folder).join("price.ts");
        fs::write(file, "export function price() {} export function tax() {}").unwrap();
    }
    let settings = |folder: &str| {
        let paths = format!(r#"{{"compilerOptions":{{"paths":{{"~/*":["./{folder}/*"]}}}}}}"#);
        fs::write(root.join("tsconfig.base.json"), paths).unwrap();
        let manifest = format!(r##"{{"imports":{{"#price":"./{folder}/price.ts"}}}}"##);
        fs::write(root.join("package.json"), manifest).unwrap();
    };
    settings("src");
    let config = r#"{"extends":"./tsconfig.base.json","compilerOptions":{"allowJs":true}}"#;
    fs::write(root.join("tsconfig.json"), config).unwrap();
    // An earlier version left these names out, whatever the kind of the file.
    let tests = [
        ("cart.test.js", "js-escapes-v1"),
        ("cart.test.ts", "ts-gaps-v1"),
        ("cart.test.tsx", "tsx-gaps-v1"),
    ];
    let source = "import {price} from '~/price'; import {tax} from '#price'; price(); tax();";
    for (test, _) in tests {
        fs::write(root.join(test), source).unwrap();
    }
    let index = || run(root, cache.path(), &[], true);
    let leads = |report: &Value, file: &str| {
        for (test, _) in tests {
            let sites = &report["files"][test];
            for (at, name) in ["~/price", "#price"].into_iter().enumerate() {
                let import = &sites["imports"][at];
                assert_eq!([&import["name"], &import["target"]], [name, file]);
                assert_eq!(sites["calls"][at]["target"]["file"], file);
            }
        }
    };
    let initial = index();
    leads(&initial, "src/price.ts");
    settings("lib");
    let changed = index();
    // Those are the two files with settings.
    assert_eq!(changed["parsed"], 2);
    leads(&changed, "lib/price.ts");
    assert_eq!(
        changed["impact"]["tests"],
        json!(tests.map(|(test, _)| test))
    );

    for (test, version) in tests {
        let conn = Connection::open(db(cache.path())).unwrap();
        let digest = alchemi_core::source_sha256(source.as_bytes());
        let digest = format!("{version}:{digest}");
        let mut stale = changed["files"][test].clone();
        stale["imports"] = json!([]);
        let facts = stale.to_string();
        let checksum = alchemi_core::fingerprint([test, &digest, &facts]);
        let rows = conn
            .execute(
                "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
                rusqlite::params![digest, facts, checksum, test],
            )
            .unwrap();
        assert_eq!(rows, 1);
        drop(conn);
        let upgraded = index();
        assert_eq!(upgraded["parsed"], 1);
        assert_eq!(upgraded["files"], changed["files"]);
    }
}

#[test]
fn python_roots_reparse_legacy_rows_and_relink_after_manifest_edits() {
    let tmp = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let root = tmp.path();
    let test = "test_shop.py";
    let target = "src/shop/rates.py";
    fs::create_dir_all(root.join("src/shop")).unwrap();
    fs::write(root.join(target), "def tax(): return 4\n").unwrap();
    let original = "import sys\nfrom pathlib import Path\nsys.path.insert(0,str(Path(__file__).parent / 'src'))\nfrom shop import rates\ntax()\n";
    fs::write(root.join(test), original).unwrap();
    let index = || run(root, cache.path(), &["--focus", target], true);
    let cold = index();
    assert_eq!(cold["impact"]["tests"], json!([test]));
    let sites = &cold["files"][test];
    assert!(
        sites["calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "tax" && c["target"].is_null())
    );
    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = format!(
        "py-load-v1:{}",
        alchemi_core::source_sha256(original.as_bytes())
    );
    let mut stale = sites.clone();
    stale["imports"] = json!([]);
    let facts = stale.to_string();
    let checksum = alchemi_core::fingerprint([test, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, test],
    )
    .unwrap();
    drop(conn);
    let upgraded = index();
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["files"], cold["files"]);
    assert_eq!(upgraded["snapshotId"], cold["snapshotId"]);
    assert_eq!(index()["parsed"], 0);
    fs::write(root.join(test), "from shop import rates\n").unwrap();
    assert_eq!(index()["impact"]["tests"], json!([]));
    let manifest = root.join("pyproject.toml");
    fs::write(
        &manifest,
        include_str!("../../../fixtures/python-roots/pyproject.toml"),
    )
    .unwrap();
    let added = run(root, cache.path(), &[], true);
    assert_eq!(added["parsed"], 1);
    assert_eq!(added["impact"]["tests"], json!([test]));
    fs::write(manifest, "").unwrap();
    let removed = run(root, cache.path(), &[], true);
    assert_eq!(removed["parsed"], 1);
    assert_eq!(removed["impact"]["tests"], json!([test]));
    assert_eq!(index()["impact"]["tests"], json!([]));
}

#[test]
fn swift_contextual_identifiers_keep_call_targets_after_reuse() {
    let cache = tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/swift-context");
    let result = run(&root, cache.path(), &["--focus", "Values.swift"], true);
    assert_eq!(result["parsed"], 2);
    assert_eq!(result["impact"]["tests"], json!(["ValuesTests.swift"]));
    let calls = result["files"]["Values.swift"]["calls"].as_array().unwrap();
    assert!(
        calls
            .iter()
            .any(|c| c["name"] == "readValue" && c["line"] == 14 && c["target"]["line"] == 7)
    );
    let tests = result["files"]["ValuesTests.swift"]["calls"]
        .as_array()
        .unwrap();
    // The constructor on line 5 is the first edge, then the assertion on line 7.
    for (name, line, definition) in [("Reading", 5, 9), ("number", 7, 3)] {
        assert!(tests.iter().any(|c| c["name"] == name
            && c["line"] == line
            && c["target"] == json!({"file":"Values.swift","line":definition})));
    }
    let again = run(&root, cache.path(), &["--focus", "Values.swift"], true);
    assert_eq!(again["parsed"], 0);
    assert_eq!(again["files"], result["files"]);
    assert_eq!(again["snapshotId"], result["snapshotId"]);
}

#[test]
fn xcodegen_relinks_cached_calls_and_upgrades_legacy_swift_rows() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let cache = tempdir().unwrap();
    let file = "Math.swift";
    let test = "Specs/MathTests.swift";
    let source = "struct Amount {}";
    let manifest = root.join("project.yml");
    fs::create_dir(root.join("Specs")).unwrap();
    fs::write(root.join(file), source).unwrap();
    fs::write(root.join(test), "func testAmount() { let _ = Amount() }").unwrap();
    let index = || run(root, cache.path(), &["--focus", file], true);
    let initial = index();
    assert_eq!(initial["impact"]["tests"], json!([]));
    fs::write(&manifest,"name: P\ntargets:\n  Unit: {type: bundle.unit-test, platform: iOS, sources: [Specs, Math.swift]}").unwrap();
    let linked = index();
    assert_eq!(linked["parsed"], 1);
    assert_eq!(linked["impact"]["tests"], json!([test]));
    assert_eq!(linked["files"][file]["symbols"][0]["swiftModule"], true);
    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = alchemi_core::source_sha256(source.as_bytes());
    let mut stale = linked["files"][file].clone();
    stale["symbols"][0]
        .as_object_mut()
        .unwrap()
        .remove("swiftModule");
    let facts = stale.to_string();
    let checksum = alchemi_core::fingerprint([file, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, file],
    )
    .unwrap();
    drop(conn);
    let upgraded = index();
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["files"], linked["files"]);
    assert_eq!(upgraded["snapshotId"], linked["snapshotId"]);
    assert_eq!(index()["parsed"], 0);
    fs::remove_file(manifest).unwrap();
    let gone = index();
    assert_eq!(gone["parsed"], 0);
    assert_eq!(gone["impact"]["tests"], json!([]));
    assert_eq!(gone["snapshotId"], initial["snapshotId"]);
}

#[test]
fn swift_static_cached_receivers_relink_after_type_and_method_changes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let cache = tempdir().unwrap();
    let test = "ServiceTests.swift";
    let file = "Service.swift";
    let source = "func testService() { Service.load() }";
    fs::write(root.join(test), source).unwrap();
    fs::write(root.join(file), "enum Service {\n static func load() {}\n}").unwrap();
    let index = || run(root, cache.path(), &["--focus", file], true);
    let linked = index();
    assert_eq!(linked["impact"]["tests"], json!([test]));
    let call = &linked["files"][test]["calls"][0];
    assert_eq!(call["swiftReceiver"], "Service");
    assert_eq!(call["direct"], false);
    assert_eq!(call["target"], json!({"file":file,"line":2}));
    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = format!(
        "swift-scope-v1:{}",
        alchemi_core::source_sha256(source.as_bytes())
    );
    let mut stale = linked["files"][test].clone();
    let old = stale["calls"][0].as_object_mut().unwrap();
    old.remove("swiftReceiver");
    old.remove("target");
    let facts = stale.to_string();
    let checksum = alchemi_core::fingerprint([test, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, test],
    )
    .unwrap();
    drop(conn);
    let upgraded = index();
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["files"], linked["files"]);
    assert_eq!(upgraded["snapshotId"], linked["snapshotId"]);
    assert_eq!(index()["parsed"], 0);
    for declaration in [
        "enum Service {}",
        "extension Service { static func load(_ x: Int) {} }",
    ] {
        let conflicting = root.join("Other.swift");
        fs::write(&conflicting, declaration).unwrap();
        let ambiguous = index();
        assert_eq!(ambiguous["parsed"], 1);
        assert_eq!(ambiguous["impact"]["tests"], json!([]));
        fs::remove_file(conflicting).unwrap();
        let restored = index();
        assert_eq!(restored["parsed"], 0);
        assert_eq!(restored["files"], linked["files"]);
    }
}

#[test]
fn refresh_only_tsx_rows_when_jsx_text_recovery_changes() {
    let dir = tempdir().unwrap();
    let cache = tempdir().unwrap();
    let root = dir.path();
    let file = "label.test.tsx";
    let source = "import './shared'; const label = <p>Tea & honey</p>;";
    fs::write(root.join(file), source).unwrap();
    fs::write(root.join("shared.ts"), "export const x = 1;").unwrap();
    let index = || run(root, cache.path(), &["--focus", "shared.ts"], true);
    let cold = index();
    assert_eq!(cold["impact"]["tests"], json!([file]));
    assert_eq!(index()["parsed"], 0);
    let conn = Connection::open(db(cache.path())).unwrap();
    let digest = format!(
        "ts-query-v1:{}",
        alchemi_core::source_sha256(source.as_bytes())
    );
    let mut stale = cold["files"][file].clone();
    stale["imports"] = json!([]);
    let facts = stale.to_string();
    let checksum = alchemi_core::fingerprint([file, &digest, &facts]);
    conn.execute(
        "UPDATE files SET digest=?1,facts=?2,checksum=?3 WHERE path=?4",
        rusqlite::params![digest, facts, checksum, file],
    )
    .unwrap();
    drop(conn);
    let upgraded = index();
    assert_eq!(upgraded["parsed"], 1);
    assert_eq!(upgraded["reused"], 1);
    assert_eq!(upgraded["files"], cold["files"]);
    assert_eq!(upgraded["snapshotId"], cold["snapshotId"]);
    assert_eq!(index()["parsed"], 0);
}
