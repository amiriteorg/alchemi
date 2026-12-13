use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn catalog() -> TempDir {
    let dir = tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audit-catalog");
    for name in [
        "src/catalog.mjs",
        "test/catalog.test.mjs",
        "package.json",
        "alchemi.audit.json",
    ] {
        let dst = dir.path().join(name);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::copy(fixture.join(name), dst).unwrap();
    }
    dir
}

fn cli(dir: &TempDir, op: &str, format: &str, image: Option<&str>, exit: i32) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op).arg(dir.path()).args(["--format", format]);
    if let Some(key) = image {
        cmd.args([
            "--docker-socket",
            &std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
            "--sandbox-image",
            &std::env::var(key).unwrap(),
        ]);
    }
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        out.status.code(),
        Some(exit),
        "{} {text}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains("PRIVATE_"));
    text
}

const NODE: Option<&str> = Some("ALCHEMI_SANDBOX_IMAGE");

#[test]
fn scaling_requires_execution_and_bounded_reviewed_inputs() {
    let dir = catalog();
    let report: Value = serde_json::from_str(&cli(&dir, "audit", "json", None, 2)).unwrap();
    assert_eq!(report["verdict"], "incomplete");
    let path = dir.path().join("alchemi.audit.json");
    let contract: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut no_limits = contract.clone();
    let scale = no_limits["requirements"][0]["cases"][0]["scaling"]
        .as_object_mut()
        .unwrap();
    scale.remove("maxGrowth");
    scale.remove("maxP95Ms");
    let mut excessive = contract.clone();
    excessive["requirements"][0]["cases"] =
        json!(vec![&contract["requirements"][0]["cases"][0]; 5]);
    for bad in [no_limits, excessive] {
        fs::write(&path, bad.to_string()).unwrap();
        assert!(cli(&dir, "audit", "json", None, 2).is_empty());
    }
    for (field, val) in [
        ("argument", json!(1)),
        ("input", json!("shell")),
        ("sizes", json!([1, 1, 2])),
        ("sizes", json!([0, 5, 10])),
        ("sizes", json!([1, 5, 1000000000])),
        ("expected", json!([1, 5])),
        ("maxGrowth", json!(0)),
        ("maxP95Ms", json!(-1)),
        ("command", json!("PRIVATE_INPUT")),
    ] {
        let mut bad = contract.clone();
        bad["requirements"][0]["cases"][0]["scaling"][field] = val;
        fs::write(&path, bad.to_string()).unwrap();
        assert!(cli(&dir, "audit", "json", None, 2).is_empty(), "{field}");
    }
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn returns_correct_values_but_fails_at_scale_and_verifies_a_faster_repair() {
    let dir = catalog();
    let file = dir.path().join("src/catalog.mjs");
    let original = fs::read_to_string(&file).unwrap();
    let report: Value = serde_json::from_str(&cli(&dir, "audit", "json", NODE, 1)).unwrap();
    assert_eq!(report["checks"][0]["status"], "passed");
    let case = &report["requirements"][0]["cases"][0];
    assert_eq!(case["samples"], 1);
    assert_eq!(case["scaling"]["status"], "failed");
    assert_eq!(case["scaling"]["runs"].as_array().unwrap().len(), 2);
    assert_eq!(
        case["scaling"]["runs"][0]["levels"][2]["samplesMs"]
            .as_array()
            .unwrap()
            .len(),
        21
    );
    assert_eq!(report["issues"][0]["rule"], "performance.scaling");
    assert!(!report.to_string().contains("testing.missed-case"));
    let proof: Value = serde_json::from_str(&cli(&dir, "repair", "json", NODE, 0)).unwrap();
    assert_eq!(proof["verified"], true);
    for stage in ["candidate", "confirmation"] {
        assert_eq!(
            proof["attempts"][0][stage]["scaling"]["CATALOG case 1"]["status"],
            "passed"
        );
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
#[ignore = "uses the pinned Python runtime"]
fn cycle_and_size_check_warmups_and_keep_values_private() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("work.py"),
        r#"
seen = False
def count(items):
    items.append('PRIVATE_OUTPUT')
    return len(items) - 1

def identity(n):
    global seen
    if n == 4 and not seen:
        seen = True
        return 'PRIVATE_WRONG'
    return n
"#,
    )
    .unwrap();
    let mut contract = json!({"version":1,"runtime":"python","requirements":[{
        "id":"CYCLE","title":"Verify the workload generators","cases":[
            {"module":"work.py","export":"count","args":[["PRIVATE_INPUT",2]],"expect":2,
             "scaling":{"argument":0,"input":"cycle","sizes":[3,5,11],"expected":[3,5,11],"maxP95Ms":1000}},
            {"module":"work.py","export":"identity","args":[0],"expect":0,
             "scaling":{"argument":0,"input":"size","sizes":[2,4,8],"expected":[2,4,8],"maxP95Ms":1000}}
        ]
    }]});
    let python = Some("ALCHEMI_PYTHON_IMAGE");
    let path = dir.path().join("alchemi.audit.json");
    fs::write(&path, contract.to_string()).unwrap();
    let report: Value = serde_json::from_str(&cli(&dir, "audit", "json", python, 1)).unwrap();
    let cases = &report["requirements"][0]["cases"];
    assert_eq!(cases[0]["scaling"]["status"], "passed");
    assert_eq!(cases[1]["scaling"]["reason"], "mismatch");
    assert_eq!(cases[1]["scaling"]["mismatchSizes"], json!([4]));
    assert_eq!(cases[1]["scaling"]["runs"], json!([]));
    assert!(!report.to_string().contains("performance.scaling"));
    contract["requirements"][0]["cases"][1]["scaling"]["expected"][2] = json!("PRIVATE_EXPECTED");
    fs::write(&path, contract.to_string()).unwrap();
    let text = cli(&dir, "audit", "text", python, 1);
    assert!(text.contains("workload sizes [4, 8]"));
    assert!(text.contains("Run 2  growth") && text.contains("p95") && text.contains("MAD"));
}

#[test]
#[ignore = "uses the pinned Node runtime"]
fn faster_count_that_changes_nan_handling_cannot_release_a_patch() {
    let dir = catalog();
    // Only the generated inputs include the reserved ID. indexOf skips NaN, Set counts it.
    let file = dir.path().join("src/catalog.mjs");
    let source = fs::read_to_string(&file).unwrap().replace(
        "distinctCount(ids) {",
        "distinctCount(items) {\n  const ids = items.map(id => id === 42 ? NaN : id);",
    );
    fs::write(&file, &source).unwrap();
    let path = dir.path().join("alchemi.audit.json");
    let mut contract: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let scale = &mut contract["requirements"][0]["cases"][0]["scaling"];
    scale["expected"] = json!([1499, 2999, 5999]);
    scale["maxP95Ms"] = json!(0.001);
    fs::write(&path, contract.to_string()).unwrap();
    let proof: Value = serde_json::from_str(&cli(&dir, "repair", "json", NODE, 1)).unwrap();
    assert_eq!(proof["verified"], false);
    let attempt = &proof["attempts"][0];
    assert_eq!(
        attempt["candidate"]["scaling"]["CATALOG case 1"]["mismatchSizes"],
        json!([1500, 3000, 6000])
    );
    assert!(attempt["confirmation"].is_null());
    assert!(cli(&dir, "repair", "patch", NODE, 1).is_empty());
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}
