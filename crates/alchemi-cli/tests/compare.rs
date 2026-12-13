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

#[test]
fn performance_requires_scaling_and_cannot_export_or_round_answers() {
    let candidate = fixture("audit-catalog");
    let base = fixture("catalog-reference");
    let compare = |reference: &Path| {
        let mut cmd = cli("compare", &candidate, "");
        cmd.arg("--against").arg(reference).arg("--performance");
        cmd
    };
    assert!(run(compare(&base).args(["--format", "spec"]), 2).is_empty());
    let invalid = |cmd: &mut Command, reason: &str| {
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
    };
    invalid(
        &mut compare(&fixture("challenge-discount")),
        "at least one scaling case",
    );
    let dir = tempdir().unwrap();
    let mut spec: Value =
        serde_json::from_str(&fs::read_to_string(base.join("alchemi.audit.json")).unwrap())
            .unwrap();
    spec["requirements"][0]["cases"][0]["scaling"]["expected"][1] =
        json!({"n":9007199254740993_u64});
    fs::write(dir.path().join("alchemi.audit.json"), spec.to_string()).unwrap();
    invalid(&mut compare(dir.path()), "safe numeric range");
}

#[test]
#[ignore = "uses the pinned Node image"]
fn matching_catalogs_can_regress_inside_the_absolute_budget() {
    let base = fixture("catalog-reference");
    let candidate = fixture("audit-catalog");
    let compare = |new: &Path, old: &Path| {
        let mut cmd = cli("compare", new, NODE);
        cmd.arg("--against")
            .arg(old)
            .arg("--spec")
            .arg(base.join("alchemi.audit.json"))
            .args(["--limit", "0"]);
        cmd
    };
    let default = report(&mut compare(&candidate, &base), 0);
    assert!(default.get("performance").is_none());
    let timed = report(compare(&candidate, &base).arg("--performance"), 1);
    assert_eq!(timed["snapshotId"], default["snapshotId"]);
    assert_eq!(timed["referenceSnapshotId"], default["referenceSnapshotId"]);
    assert_eq!(timed["verdict"], "regressed");
    assert_eq!(timed["summary"]["matched"], 1);
    let work = &timed["performance"][0];
    assert_eq!(work["trial"], 1);
    assert_eq!(work["trends"][2], "slower");
    for side in ["reference", "candidate"] {
        assert_eq!(work[side]["status"], "passed");
        let runs = work[side]["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        for run in runs {
            let levels = run["levels"].as_array().unwrap();
            assert_eq!(levels.len(), 3);
            assert!(
                levels
                    .iter()
                    .all(|l| l["samplesMs"].as_array().unwrap().len() == 21)
            );
        }
    }
    let reverse = report(compare(&base, &candidate).arg("--performance"), 0);
    assert_eq!(reverse["performance"][0]["trends"][2], "faster");
    assert_eq!(reverse["verdict"], "matched");
}

#[test]
#[ignore = "uses the pinned Python image"]
fn scaled_warmup_mismatch_or_changed_behavior_withholds_speed_claims() {
    let dir = tempdir().unwrap();
    let base = dir.path().join("old");
    let candidate = dir.path().join("new");
    for (p, marker, other) in [(&base, "old", "new"), (&candidate, "new", "old")] {
        fs::create_dir(p).unwrap();
        fs::write(p.join(format!("{marker}.py")), "").unwrap();
        fs::write(p.join("price.py"),format!("from pathlib import Path\ncalls = 0\ndef calc(n):\n    global calls\n    calls += 1\n    assert not Path('{other}.py').exists()\n    return 'PRIVATE_BAD' if n == 8 and calls == 1 and '{marker}' == 'new' else n\n")).unwrap();
    }
    let spec = json!({"version":1,"runtime":"python","requirements":[{"id":"R","title":"PRIVATE_TITLE","cases":[
        {"module":"price.py","export":"calc","args":[1],"expect":1},
        {"module":"price.py","export":"calc","args":[2],"expect":2,"scaling":{
            "argument":0,"input":"size","sizes":[8,16,32],"expected":[8,16,32],"maxP95Ms":5}}
    ]}]});
    fs::write(base.join("alchemi.audit.json"), spec.to_string()).unwrap();
    let compare = || {
        let mut cmd = cli("compare", &candidate, PY);
        cmd.arg("--against")
            .arg(&base)
            .args(["--performance", "--limit", "0"]);
        cmd
    };
    let partial = report(&mut compare(), 2);
    assert_eq!(partial["summary"]["matched"], 2);
    assert_eq!(partial["verdict"], "incomplete");
    let w = &partial["performance"][0];
    assert_eq!(w["trial"], 2);
    assert_eq!(w["trends"], Value::Null);
    assert_eq!(w["candidate"]["mismatchSizes"], json!([8]));
    assert_eq!(w["reference"]["status"], "passed");
    fs::write(candidate.join("price.py"), "def calc(n): return n+1\n").unwrap();
    let changed = report(&mut compare(), 1);
    assert_eq!(changed["performance"], json!([]));
    assert_eq!(changed["verdict"], "changed");
    fs::write(candidate.join("price.py"), "def calc(n): return n\n").unwrap();
    let passed = report(&mut compare(), 0);
    assert_eq!(passed["performance"][0]["candidate"]["status"], "passed");
}

#[test]
#[ignore = "uses the pinned Node image"]
fn comparisons_use_the_reference_readme_and_refuse_missing_promises() {
    let dir = tempdir().unwrap();
    let base = dir.path();
    fs::create_dir(base.join("src")).unwrap();
    let new = fixture("documented-pricing");
    fs::copy(new.join("src/price.mjs"), base.join("src/price.mjs")).unwrap();
    fs::write(
        base.join("alchemi.audit.json"),
        r#"{"version":1,"requirements":[]}"#,
    )
    .unwrap();
    let readme = base.join("README.md");
    let text = fs::read_to_string(new.join("promises.md")).unwrap();
    let compare = || {
        let mut cmd = cli("compare", &new, NODE);
        cmd.arg("--against")
            .arg(base)
            .args(["--promises", "--limit", "0"]);
        cmd
    };
    fs::write(&readme, &text).unwrap();
    let rejected = compare().output().unwrap();
    assert_eq!(rejected.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("examples for every promise"));
    fs::write(&readme, text.split("- [x]").next().unwrap()).unwrap();
    let result = report(&mut compare(), 0);
    assert_eq!(result["verdict"], "matched");
    assert_eq!(result["trials"][1]["requirementId"], "PROMISE-L12");
}
