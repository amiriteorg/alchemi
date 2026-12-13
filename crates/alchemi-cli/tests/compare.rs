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

fn cli(op: &str, root: &Path, image: &str) -> Command {
    let (image, socket) = if image.is_empty() {
        (
            format!("sha256:{}", "0".repeat(64)),
            "/tmp/no-alchemi-engine.sock".into(),
        )
    } else {
        (
            std::env::var(image).unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    };
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg(op)
        .arg(root)
        .args(["--sandbox-image", &image, "--docker-socket", &socket]);
    cmd
}

fn run(cmd: &mut Command, exit: i32) -> String {
    let out = cmd.output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(exit), "{err} {text}");
    assert!(!err.contains("PRIVATE_"));
    if !cmd.get_args().any(|a| a == "spec") {
        assert!(!text.contains("PRIVATE_"));
    }
    if exit != 0 && cmd.get_args().any(|a| a == "spec") {
        assert!(text.is_empty());
    }
    text
}

fn report(cmd: &mut Command, exit: i32) -> Value {
    serde_json::from_str(&run(cmd.args(["--format", "json"]), exit)).unwrap()
}

const NODE: &str = "ALCHEMI_SANDBOX_IMAGE";
const PY: &str = "ALCHEMI_PYTHON_IMAGE";

#[test]
fn rejects_stale_overlapping_and_invalid_inputs_before_running() {
    let dir = tempdir().unwrap();
    let base = fixture("challenge-discount");
    let new = fixture("rewrite-price");
    let compare = |reference: &Path| {
        let mut cmd = cli("compare", &new, "");
        cmd.arg("--against")
            .arg(reference)
            .args(["--format", "spec"]);
        cmd
    };
    for extra in [
        ["--snapshot", "stale"],
        ["--reference-snapshot", "stale"],
        ["--limit", "17"],
        ["--limit", "-1"],
    ] {
        assert!(run(compare(&base).args(extra), 2).is_empty());
    }
    assert!(run(&mut compare(&new), 2).is_empty());
    assert!(run(&mut compare(&new.join("src")), 2).is_empty());
    assert!(run(&mut compare(&base), 2).is_empty());
    for spec in [
        json!({"version":1,"requirements":[]}),
        json!({"version":1,"requirements":[{"id":"R","title":"PRIVATE_TITLE","cases":[
            {"module":"a.js","export":"f","args":[{"n":9007199254740992i64}],"expect":42}]}]}),
    ] {
        fs::write(dir.path().join("alchemi.audit.json"), spec.to_string()).unwrap();
        assert!(run(&mut compare(dir.path()), 2).is_empty());
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_passing_rewrite_can_be_reaudited_and_repaired_with_the_missing_example() {
    let dir = tempdir().unwrap();
    let base = fixture("challenge-discount");
    let new = fixture("rewrite-price");
    let spec = new.join("alchemi.audit.json");
    let audit = |path: &Path, spec: &Path, exit| {
        report(cli("audit", path, NODE).arg("--spec").arg(spec), exit)
    };
    let old = audit(&base, &spec, 0);
    let current = audit(&new, &spec, 0);
    assert_eq!(current["checks"][0]["status"], "passed");
    let compare = || {
        let mut cmd = cli("compare", &new, NODE);
        cmd.arg("--against")
            .arg(&base)
            .arg("--spec")
            .arg(&spec)
            .args([
                "--limit",
                "1",
                "--snapshot",
                current["snapshotId"].as_str().unwrap(),
                "--reference-snapshot",
                old["snapshotId"].as_str().unwrap(),
            ]);
        cmd
    };
    let result = report(&mut compare(), 1);
    assert_eq!(
        result["summary"],
        json!({"seeds":2,"generated":1,"changed":1,"matched":2,"inconclusive":0})
    );
    assert_eq!(
        result["trials"][2]["variation"],
        json!({"argument":1,"change":"increment","depth":0})
    );
    assert_eq!(result["trials"][2]["comparison"], "higher");
    assert_eq!(result["verdict"], "changed");
    let expanded = dir.path().join("replay.json");
    fs::write(&expanded, run(compare().args(["--format", "spec"]), 0)).unwrap();
    let failed = audit(&new, &expanded, 1);
    assert_eq!(failed["requirements"][1]["id"], "REPLAY-003");
    assert_eq!(failed["requirements"][1]["cases"][0]["status"], "failed");
    assert_eq!(failed["requirements"][0]["status"], "passed");
    let patch = run(
        cli("repair", &new, NODE)
            .arg("--spec")
            .arg(&expanded)
            .args(["--format", "patch"]),
        0,
    );
    assert!(patch.contains("+  const rate = items >= 10"));
    assert!(
        fs::read_to_string(new.join("src/price.mjs"))
            .unwrap()
            .contains("items > 10")
    );
}

#[test]
#[ignore = "uses the pinned Python image"]
fn async_python_replays_nested_inputs_and_keeps_the_two_projects_apart() {
    let dir = tempdir().unwrap();
    let base = dir.path().join("stable");
    let new = dir.path().join("candidate");
    for (root, op, other) in [(&base, "<=", "new"), (&new, "<", "old")] {
        fs::create_dir(root).unwrap();
        fs::write(root.join("price.py"),format!("from pathlib import Path\nasync def fee(obj):\n    assert not Path('{other}.py').exists()\n    return 'PRIVATE_FREE' if obj['PRIVATE_KEY'] {op} 7 else 'PRIVATE_PAID'\n")).unwrap();
    }
    fs::write(base.join("old.py"), "").unwrap();
    fs::write(new.join("new.py"), "").unwrap();
    let spec = json!({"version":1,"runtime":"python","requirements":[{"id":"FEE","title":"PRIVATE_CLAIM","cases":[
        {"module":"price.py","export":"fee","args":[{"PRIVATE_KEY":6}],"expect":"PRIVATE_FREE"}]}]});
    fs::write(base.join("alchemi.audit.json"), spec.to_string()).unwrap();
    fs::write(new.join("alchemi.audit.json"), "invalid candidate contract").unwrap();
    let compare = || {
        let mut cmd = cli("compare", &new, PY);
        cmd.arg("--against").arg(&base).args(["--limit", "1"]);
        cmd
    };
    let result = report(&mut compare(), 1);
    assert_eq!(result["trials"][1]["result"], "changed");
    assert_eq!(result["trials"][1]["variation"]["depth"], 1);
    let exported = run(compare().args(["--format", "spec"]), 0);
    assert!(!exported.contains("PRIVATE_PAID"));
    let expanded: Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(
        expanded["requirements"][1]["cases"][0]["args"],
        json!([{"PRIVATE_KEY":7}])
    );
    assert_eq!(
        expanded["requirements"][1]["cases"][0]["expect"],
        "PRIVATE_FREE"
    );
    fs::copy(base.join("price.py"), new.join("price.py")).unwrap();
    fs::remove_file(new.join("new.py")).unwrap();
    assert_eq!(report(&mut compare(), 0)["verdict"], "matched");
    run(compare().args(["--format", "spec"]), 1);
    fs::write(base.join("old.py"), "changed=1").unwrap();
    run(
        compare()
            .arg("--reference-snapshot")
            .arg(result["referenceSnapshotId"].as_str().unwrap()),
        2,
    );
}

#[test]
#[ignore = "uses the pinned Node image"]
fn missing_failed_and_contradictory_evidence_cannot_export_answers() {
    let dir = tempdir().unwrap();
    let base = dir.path().join("old");
    let new = dir.path().join("new");
    fs::create_dir(&base).unwrap();
    fs::create_dir(&new).unwrap();
    let cases: Vec<_> = ["conflict", "missing", "failed", "changed"]
        .iter()
        .map(|name| json!({"module":format!("{name}.mjs"),"export":"run","args":[1],"expect":true}))
        .collect();
    let spec =
        json!({"version":1,"requirements":[{"id":"R","title":"PRIVATE_TITLE","cases":cases}]});
    fs::write(base.join("alchemi.audit.json"), spec.to_string()).unwrap();
    let yes = "export function run(){return true}";
    let no = "export function run(){return false}";
    for name in ["missing", "failed", "changed"] {
        fs::write(base.join(format!("{name}.mjs")), yes).unwrap();
    }
    fs::write(base.join("conflict.mjs"), no).unwrap();
    fs::write(new.join("conflict.mjs"), no).unwrap();
    fs::write(
        new.join("changed.mjs"),
        "export function run(n){return n===1}",
    )
    .unwrap();
    fs::write(
        new.join("failed.mjs"),
        "export function run(){throw Error('PRIVATE_ERROR')}",
    )
    .unwrap();
    let compare = || {
        let mut cmd = cli("compare", &new, NODE);
        cmd.arg("--against").arg(&base).args(["--limit", "4"]);
        cmd
    };
    let r = report(&mut compare(), 2);
    assert_eq!(r["verdict"], "incomplete");
    assert_eq!(r["trials"][0]["reference"], "conflict");
    assert_eq!(r["trials"][1]["candidate"], "missing");
    assert_eq!(r["trials"][2]["candidate"], "failed");
    assert_eq!(r["summary"]["changed"], 1);
    run(compare().args(["--format", "spec"]), 2);
}
