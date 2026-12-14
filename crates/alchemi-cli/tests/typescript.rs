use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

#[test]
#[ignore = "requires Node and an explicit path to the TypeScript compiler API, run make check-typescript"]
fn real_typescript_diagnostics() {
    let compiler = std::env::var("TYPESCRIPT")
        .expect("set TYPESCRIPT to an absolute path to lib/typescript.js");
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    for file in ["tsconfig.json", "order.ts"] {
        fs::copy(fixture.join(file), root.join(file)).unwrap();
    }
    let scan = |status: i32| {
        let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
            .arg("scan")
            .arg(root)
            .arg("--typescript")
            .arg(&compiler)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(status),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!root.join("tsconfig.tsbuildinfo").exists());
        assert!(!root.join("order.js").exists());
        if status == 2 {
            assert!(out.stdout.is_empty());
            return Value::Null;
        }
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let report = scan(1);
    assert_eq!(report.as_array().unwrap().len(), 1);
    assert_eq!(report[0]["ruleId"], "typescript.TS2322");
    assert_eq!(report[0]["location"]["startLine"], 2);
    assert!(!report.to_string().contains("two"));
    let file = root.join("order.ts");
    fs::write(
        &file,
        "\nexport function itemCount(): number {\n  return \"two\";\n}",
    )
    .unwrap();
    assert_eq!(scan(1)[0]["id"], report[0]["id"]);
    fs::write(file, "export function itemCount(): number {return 2;}").unwrap();
    assert_eq!(scan(0), serde_json::json!([]));
    fs::write(
        root.join("loader.ts"),
        "declare function load<T>(): Promise<T>;\nexport async function read() { return { ...(await load<typeof import('./order')>()) }; }",
    ).unwrap();
    assert_eq!(scan(0), serde_json::json!([]));
    fs::write(root.join("tsconfig.json"), "{broken").unwrap();
    scan(2);
}
