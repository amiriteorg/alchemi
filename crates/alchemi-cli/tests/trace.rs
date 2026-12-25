use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn trace(root: &Path, focus: &str, args: &[&str], ok: bool) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .arg("trace-tests")
        .arg(root)
        .arg("--focus")
        .arg(focus)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(if ok { 0 } else { 2 }),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_"));
    if !ok {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["version"], 1);
    assert_eq!(report["focus"], focus);
    assert_eq!(report["behavior"], "unverified");
    assert_eq!(report["snapshotId"].as_str().unwrap().len(), 64);
    report
}

#[test]
fn shortest_paths_are_deterministic_and_do_not_use_type_only_edges() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    for (name, body) in [
        ("price.ts", "export const price = 3;"),
        (
            "api.ts",
            "import './cycle';\nexport {price} from './price';",
        ),
        ("cycle.ts", "import './api';"),
        ("index.ts", "export * from './api';"),
        (
            "cart.test.ts",
            "import './index';\nimport type {Price} from './price';\nimport './api';",
        ),
        (
            "types.test.ts",
            "type T = typeof import('./price'); export {type Price} from './price';",
        ),
        ("only.d.ts", "export {price} from './price';"),
        ("decl.test.ts", "import './only.d.ts';"),
        ("direct.test.ts", "import './price'; import './price';"),
        ("external.test.ts", "import 'PRIVATE_external';"),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let result = trace(root, "price.ts", &[], true);
    assert_eq!(result, trace(root, "price.ts", &[], true));
    assert_eq!(result["total"], 2);
    assert_eq!(result["truncated"], false);
    assert_eq!(result["tests"][0]["test"], "direct.test.ts");
    assert_eq!(result["tests"][0]["steps"][0]["line"], 1);
    assert_eq!(
        result["tests"][1],
        json!({"test":"cart.test.ts","steps":[
            {"file":"cart.test.ts","line":3,"kind":"import","target":"api.ts"},
            {"file":"api.ts","line":2,"kind":"import","target":"price.ts"}
        ]})
    );
    let none = trace(root, "price.ts", &["--test", "types.test.ts"], true);
    assert_eq!(none["tests"], json!([]));
    assert_eq!(none["total"], 0);
    assert_eq!(none["snapshotId"], result["snapshotId"]);
    fs::write(root.join("api.ts"), "export const price=1;").unwrap();
    let changed = trace(root, "price.ts", &[], true);
    assert_ne!(changed["snapshotId"], result["snapshotId"]);
    assert_eq!(changed["total"], 1);
}

#[test]
fn build_and_python_sites_are_relative_and_line_numbered() {
    for (name, focus, test, kind, line) in [
        (
            "build-links",
            "src/price.ts",
            "tests/price.test.mjs",
            "import",
            3,
        ),
        (
            "python-file-links",
            "lib/price.py",
            "tests/test_price.py",
            "fileLoad",
            5,
        ),
    ] {
        let report = trace(&fixture(name), focus, &[], true);
        assert_eq!(
            report["tests"],
            json!([{"test":test,"steps":[{"file":test,"kind":kind,"line":line,"target":focus}]}])
        );
    }
}

#[test]
fn limits_and_invalid_inputs_never_yield_partial_success() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("src.js"), "export const x=1").unwrap();
    for i in 0..52 {
        fs::write(root.join(format!("{i:02}.test.js")), "import './src';").unwrap();
    }
    let report = trace(root, "src.js", &[], true);
    assert_eq!(report["total"], 52);
    assert_eq!(report["truncated"], true);
    assert_eq!(report["tests"].as_array().unwrap().len(), 50);
    let last = trace(root, "src.js", &["--test", "51.test.js"], true);
    assert_eq!(last["tests"][0]["test"], "51.test.js");
    assert_eq!(last["total"], 1);
    for focus in ["../src.js", "src.js/..", "missing.js", "/src.js"] {
        trace(root, focus, &[], false);
    }
    trace(root, "src.js", &["--test", "src.js"], false);
    trace(root, "src.js", &["--test", "missing.test.js"], false);
    fs::write(root.join("bad.ts"), "const = ;").unwrap();
    trace(root, "src.js", &[], false);
}

#[test]
fn pinned_workspace_ignores_dirty_sources_and_rejects_bad_revisions() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    for (name, body) in [
        (
            "package.json",
            r#"{"workspaces":["lib"],"devDependencies":{"@shop/price":"workspace:*"}}"#,
        ),
        (
            "lib/package.json",
            r#"{"name":"@shop/price","exports":"./price.ts"}"#,
        ),
        ("lib/price.ts", "export const x=1;"),
        ("lib/Price.swift", "struct Price {}"),
        ("PriceTests.swift", "func testPrice() { let _ = Price() }"),
        (
            "project.yml",
            "name: P\ntargets:\n  Unit: {type: bundle.unit-test, platform: macOS, sources: [PriceTests.swift, lib]}",
        ),
        (
            "test-cart.mjs",
            "import '@shop/price'; throw Error('PRIVATE_BODY');",
        ),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        let out = cmd.current_dir(root).args(args).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Tests",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "fixture",
    ]);
    let head = git(&["rev-parse", "HEAD"]);
    let focus = "lib/price.ts";
    let clean = trace(root, focus, &[], true);
    fs::write(root.join("project.yml"), "").unwrap();
    assert_eq!(trace(root, "lib/Price.swift", &[], true)["total"], 0);
    assert_eq!(
        trace(root, "lib/Price.swift", &["--head", &head], true)["total"],
        1
    );
    fs::write(root.join("lib/package.json"), "{}").unwrap();
    let dirty = trace(root, focus, &[], true);
    assert_eq!(dirty["total"], 0);
    assert!(dirty.get("headCommit").is_none());
    fs::write(root.join("test-cart.mjs"), "const = ;").unwrap();
    let before = git(&["status", "--porcelain"]);
    let pinned = trace(root, focus, &["--head", "HEAD"], true);
    assert_eq!(pinned["headCommit"], head);
    assert_eq!(pinned["snapshotId"], clean["snapshotId"]);
    assert_eq!(pinned["tests"], clean["tests"]);
    assert_eq!(pinned["tests"][0]["steps"][0]["kind"], "workspaceImport");
    assert_eq!(pinned, trace(root, focus, &["--head", &head], true));
    assert_eq!(before, git(&["status", "--porcelain"]));
    trace(root, focus, &["--head", "missing"], false);
    trace(root, focus, &["--head=--help"], false);
    trace(root, "lib/package.json", &["--head", "HEAD"], false);
}

#[test]
fn a_step_can_go_through_a_name_from_the_settings() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    for (name, body) in [
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
        ),
        ("src/price.ts", "export const price = 1;"),
        ("src/cart.ts", "import '@/price';"),
        ("a.test.ts", "import './src/cart';"),
        ("types.test.ts", "import type {Price} from '@/price';"),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    let report = trace(root, "src/price.ts", &[], true);
    assert_eq!(
        report["tests"],
        json!([{"test":"a.test.ts","steps":[
            {"file":"a.test.ts","line":1,"kind":"import","target":"src/cart.ts"},
            {"file":"src/cart.ts","line":1,"kind":"workspaceImport","target":"src/price.ts"}
        ]}])
    );
    fs::write(root.join("tsconfig.json"), "{}").unwrap();
    let report = trace(root, "src/price.ts", &[], true);
    assert_eq!(report["total"], 0);
}

#[test]
fn swift_and_rust_use_only_resolved_sites() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("tests")).unwrap();
    fs::write(root.join("Price.swift"), "func price() -> Int { return 1 }").unwrap();
    fs::write(
        root.join("PriceTests.swift"),
        "func testPrice() {\n let _ = price()\n}",
    )
    .unwrap();
    fs::write(root.join("tests/test.rs"), "include!(\"../price.rs\");").unwrap();
    fs::write(root.join("price.rs"), "pub fn price() {}").unwrap();
    for (file, kind, line) in [
        ("Price.swift", "swiftCall", 2),
        ("price.rs", "rustDependency", 1),
    ] {
        let result = trace(root, file, &[], true);
        assert_eq!(result["total"], 1, "{result}");
        assert_eq!(result["tests"][0]["steps"][0]["kind"], kind);
        assert_eq!(result["tests"][0]["steps"][0]["line"], line);
    }
    fs::write(root.join("Other.swift"), "func price() -> Int { return 2 }").unwrap();
    assert_eq!(trace(root, "Price.swift", &[], true)["total"], 0);
}

#[test]
fn python_roots_use_only_declarations_and_ordered_module_level_insertions() {
    let root = fixture("python-roots");
    for (focus, test, kind, line) in [
        ("src/shop/rates.py", "tests/test_rates.py", "import", 1),
        (
            "bench/cart/items.py",
            "bench/tests/test_items.py",
            "import",
            5,
        ),
        (
            "bench/cart/items.py",
            "bench/tests/test_loader.py",
            "fileLoad",
            7,
        ),
    ] {
        let report = trace(&root, focus, &["--test", test], true);
        assert_eq!(
            report["tests"],
            json!([{"test":test,"steps":[{"file":test,"kind":kind,"line":line,"target":focus}]}])
        );
    }
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/helper.py"), "").unwrap();
    let start = "import sys\nfrom pathlib import Path\n";
    let insert = "sys.path.insert(0, str(Path(__file__).parent / 'lib'))";
    let check = |body: &str, total: usize| {
        fs::write(root.join("test_a.py"), format!("{start}{body}\n")).unwrap();
        assert_eq!(
            trace(root, "lib/helper.py", &[], true)["total"],
            total,
            "{body}"
        );
    };
    check(&format!("{insert}\nimport helper"), 1);
    check(&format!("import helper\n{insert}"), 0);
    for clause in [
        "sys = other",
        "str = fake",
        "Path = other",
        "import other as sys",
        "from other import Path",
        "from other import str",
        "__file__ = other",
        "from other import *",
    ] {
        check(&format!("{clause}\n{insert}\nimport helper"), 0);
    }
    for change in [
        insert.replace("0,", "1,"),
        insert.replace("'lib'", "name"),
        insert.replace(".parent", ".parents[1]"),
        format!("if ready:\n    {insert}"),
        format!("{insert}\nsys.path.clear()"),
        format!("{insert}\n{insert}"),
    ] {
        check(&format!("{change}\nimport helper"), 0);
    }
    fs::write(root.join("helper.py"), "").unwrap();
    check(&format!("{insert}\nimport helper"), 0);
    assert_eq!(trace(root, "helper.py", &[], true)["total"], 0);
}

#[test]
fn swift_contextual_identifiers_retain_the_original_call_lines() {
    let root = fixture("swift-context");
    let result = trace(&root, "Values.swift", &[], true);
    assert_eq!(
        result["tests"],
        json!([{"test":"ValuesTests.swift","steps":[
            {"file":"ValuesTests.swift","line":5,"kind":"swiftCall","target":"Values.swift"}
        ]}])
    );
    let dir = tempdir().unwrap();
    let file = dir.path().join("Values.swift");
    let original = fs::read_to_string(root.join("Values.swift")).unwrap();
    let tests = fs::read_to_string(root.join("ValuesTests.swift")).unwrap();
    for body in [
        original.replace("any: Any?", "other: Any?"),
        original.replace("var yield:", "var other:"),
        tests.replace("var weak =", "var other ="),
        format!(
            "func other(_ any: Any?) {{}}\n{}",
            original.replace("any: Any?", "other: Any?")
        ),
        format!(
            "struct Other {{ var yield: Int? }}\n{}",
            original.replace("var yield:", "var other:")
        ),
        format!(
            "func earlier() {{ var weak = Reading() }}\n{}",
            tests.replace("var weak =", "var other =")
        ),
        original.replace("as? NSNumber", "as?"),
        original.replace("readValue(\"PRIVATE_FIELD\")", "readValue("),
        tests.replace("weak.score = nil", "weak.score = ;"),
        format!("{original}\nfunc broken( {{"),
    ] {
        fs::write(&file, body).unwrap();
        trace(dir.path(), "Values.swift", &[], false);
    }
}

#[test]
fn xcodegen_traces_only_calls_inside_the_explicit_test_target() {
    let root = fixture("xcodegen");
    let focus = "apple/Math/Point.swift";
    let test = "apple/Specs/PointTests.swift";
    let result = trace(&root, focus, &["--test", test], true);
    assert_eq!(
        result["tests"],
        json!([{"test":test,"steps":[
            {"file":test,"line":5,"kind":"swiftCall","target":focus}
        ]}])
    );
    assert_eq!(
        trace(&root, "apple/Other/Point.swift", &[], true)["total"],
        0
    );
    trace(&root, "apple/project.yml", &[], false);
}

#[test]
fn xcodegen_rejects_ambiguous_nonlocal_and_nonmodule_sites() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let bundle = "name: P\ntargets:\n  Unit:\n    type: bundle.unit-test\n    platform: macOS\n    sources: [Specs, Lib]\n";
    fs::create_dir(root.join("Specs")).unwrap();
    fs::create_dir(root.join("Lib")).unwrap();
    let file = "Lib/Math.swift";
    let project = root.join("project.yaml");
    fs::write(&project, bundle).unwrap();
    fs::write(
        root.join("Specs/MathTests.swift"),
        "func testSum() { sum() }",
    )
    .unwrap();
    let check = |expected| assert_eq!(trace(root, file, &[], true)["total"], expected);
    for declaration in [
        "private func sum() {}",
        "fileprivate func sum() {}",
        "struct Calc { func sum() {} }",
        "func outer() { func sum() {} }",
        "func sum() {}\nfunc sum(_ value: Int) {}",
    ] {
        fs::write(root.join(file), declaration).unwrap();
        check(0);
    }
    fs::write(root.join(file), "func sum() {}").unwrap();
    check(1);
    fs::write(
        &project,
        format!("{bundle}  Another: {{type: bundle.unit-test, platform: macOS, sources: [Specs]}}"),
    )
    .unwrap();
    check(0);
    fs::write(
        &project,
        bundle.replace("Lib]", "Lib, Specs, Lib/Math.swift]"),
    )
    .unwrap();
    check(1);
    fs::write(root.join("Lib/Second.swift"), "func sum() {}").unwrap();
    check(0);
}

#[test]
fn swift_static_calls_keep_the_receiver_and_exact_source() {
    let root = fixture("swift-static");
    let file = "Specs/GeometryTests.swift";
    let focus = "Math/Size.swift";
    let result = trace(&root, focus, &["--test", file], true);
    assert_eq!(
        result["tests"],
        json!([{"test":file,"steps":[
            {"file":file,"line":5,"kind":"swiftCall","target":focus}
        ]}])
    );
    assert_eq!(trace(&root, "Math/Radius.swift", &[], true)["total"], 0);
}

const HARNESS: &str = r#"import subprocess
from pathlib import Path

def launch(env, program, *args):
    result = subprocess.run([env.python, "-c", program, *map(str, args)], check=True)
    return result

def test_session(env):
    launch(env, r"""
import json, sys
sys.path.insert(0, sys.argv[1])
import sibling, widget as PRIVATE_alias
from widget import PRIVATE_name
raise Exception("PRIVATE_body")
""", Path(__file__).resolve().parents[1] / "plugins")
"#;

#[test]
fn embedded_python_locates_launch_and_import_without_claiming_an_edge() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let focus = "plugins/widget.py";
    let test = "tests/test_session.py";
    fs::create_dir(root.join("plugins")).unwrap();
    fs::create_dir(root.join("tests")).unwrap();
    fs::write(root.join(focus), "").unwrap();
    fs::write(root.join(test), HARNESS).unwrap();
    let normal = trace(root, focus, &[], true);
    assert_eq!(normal["tests"], json!([]));
    let mut hints = trace(root, focus, &["--embedded-python"], true);
    assert_eq!(
        hints
            .as_object_mut()
            .unwrap()
            .remove("embeddedPython")
            .unwrap(),
        json!({
            "total":2, "truncated":false, "sites":[
                {"test":test,"callLine":9,"launchLine":5,"importLine":12},
                {"test":test,"callLine":9,"launchLine":5,"importLine":13}
            ]
        })
    );
    assert_eq!(normal, hints);
    let no_hints = |body: &str| {
        fs::write(root.join(test), body).unwrap();
        let data = trace(root, focus, &["--embedded-python"], true);
        assert_eq!(
            data["embeddedPython"],
            json!({"total":0,"truncated":false,"sites":[]}),
            "{body}"
        );
    };
    fs::write(root.join("widget.py"), "").unwrap();
    no_hints(HARNESS);
    fs::remove_file(root.join("widget.py")).unwrap();
    for (old, new) in [
        ("launch(env, r", "print(env, r"),
        ("r\"\"\"", "f\"\"\""),
        ("sys.argv[1]", "sys.argv[2]"),
        ("import json, sys", "import json"),
        ("-c", "-m"),
        ("env.python", "'sh'"),
        (
            "result = subprocess",
            "program = 'other'\n    result = subprocess",
        ),
        ("result = subprocess", "args = []\n    result = subprocess"),
        ("sys.path.insert", "sys = other\nsys.path.insert"),
        ("*map(str, args)", "'other', *args"),
        ("program, *map", "other, *map"),
        ("parents[1]", "parents[2]"),
        ("plugins", "other"),
        ("import sibling", "x = 0\nimport sibling"),
        ("import sibling", "broken = !\nimport sibling"),
        ("sys.path.insert", "# sys.path.insert"),
    ] {
        no_hints(&HARNESS.replace(old, new));
    }
    no_hints(&format!("{HARNESS}\ndef launch(a,b,*args): pass\n"));
}

#[test]
fn embedded_python_limits_sites_and_respects_test_filter() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let focus = "widget.py";
    let script = r#"import subprocess
from pathlib import Path
subprocess.run(["python", "-c", '''
import sys
sys.path.insert(0,sys.argv[1])
import widget, widget
''', str(Path(__file__).parent)])
"#;
    fs::write(root.join(focus), "").unwrap();
    fs::write(root.join("helper.py"), script).unwrap();
    fs::write(root.join("test_one.py"), script.repeat(52)).unwrap();
    fs::write(root.join("test_two.py"), script).unwrap();
    let all = trace(root, focus, &["--embedded-python"], true);
    let details = &all["embeddedPython"];
    assert_eq!(details["total"], 53);
    assert_eq!(details["truncated"], true);
    assert_eq!(details["sites"].as_array().unwrap().len(), 50);
    let selected = trace(
        root,
        focus,
        &["--test", "test_two.py", "--embedded-python"],
        true,
    );
    assert_eq!(
        selected["embeddedPython"]["sites"],
        json!([
            {"test":"test_two.py","callLine":3,"launchLine":3,"importLine":6}
        ])
    );
}
