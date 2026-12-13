use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{TempDir, tempdir};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn copy(name: &str) -> TempDir {
    fn copy_tree(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let src = entry.unwrap().path();
            let dst = dst.join(src.file_name().unwrap());
            if src.is_dir() {
                copy_tree(&src, &dst);
            } else {
                fs::copy(src, dst).unwrap();
            }
        }
    }
    let dir = tempdir().unwrap();
    copy_tree(&fixture(name), dir.path());
    dir
}

fn cmd(root: &Path, tool: &str) -> Command {
    let mut c = Command::new(tool);
    c.current_dir(root);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c
}

fn git(root: &Path, args: &[&str]) -> String {
    let r = cmd(root, "git").args(args).output().unwrap();
    assert!(r.status.success(), "{:?}", r.stderr);
    String::from_utf8(r.stdout).unwrap().trim().into()
}

fn commit_fixture(root: &Path) -> String {
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=tests@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "test",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn setup(python: bool) -> (TempDir, Value) {
    let dir = copy(if python {
        "python-library"
    } else {
        "audit-store"
    });
    let root = dir.path();
    if python {
        fs::write(
            root.join("library/rates.py"),
            "def fee(days):\n    return 0 if days < 7 else 2\n",
        )
        .unwrap();
    }
    let head = commit_fixture(root);
    let mut reviews: Value =
        serde_json::from_slice(&fs::read(fixture("reports/postage-reviews.json")).unwrap())
            .unwrap();
    if python {
        reviews = json!([{"id":301,"user":{"login":"greptile[bot]"},"path":"library/rates.py","side":"RIGHT",
            "start_line":1,"start_side":"RIGHT","line":2,
            "body":"PRIVATE_NOTE\n```suggestion\ndef fee(days):\n    return 0 if days <= 7 else 2\n```"}]);
    }
    for c in reviews.as_array_mut().unwrap() {
        c["commit_id"] = json!(head);
    }
    fs::write(root.join("comments.json"), reviews.to_string()).unwrap();
    (dir, reviews)
}

fn cli(root: &Path, op: &str, live: bool) -> Command {
    let mut c = cmd(root, env!("CARGO_BIN_EXE_alchemi"));
    c.args([op, ".", "--github-reviews", "comments.json"]);
    if live {
        let var = if root.join("library").is_dir() {
            "ALCHEMI_PYTHON_IMAGE"
        } else {
            "ALCHEMI_SANDBOX_IMAGE"
        };
        c.arg("--sandbox-image")
            .arg(std::env::var(var).unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    } else if op == "repair" {
        missing_runner(&mut c);
    }
    c
}

fn missing_runner(c: &mut Command) {
    c.args([
        "--sandbox-image",
        &format!("sha256:{}", "0".repeat(64)),
        "--docker-socket",
        "/tmp/missing-suggestion.sock",
    ]);
}

// The image is part of the snapshot ID even when no container can start.
// Use the same absent runner for both sides of offline repair checks.
fn pinned_preview(p: &Path) -> Value {
    let mut c = cli(p, "audit", false);
    missing_runner(&mut c);
    report(c.arg("--suggestions"), 2)
}

fn run(c: &mut Command, code: i32) -> String {
    let out = c.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{err} {}",
        text.chars().take(400).collect::<String>()
    );
    for secret in ["PRIVATE_", "Synthetic proposal", "```suggestion"] {
        assert!(!text.contains(secret) && !err.contains(secret));
    }
    if !c.get_args().any(|v| v == "patch") {
        assert!(
            !text.contains("const bulk")
                && !text.contains("const shipping")
                && !text.contains("return subtotal")
                && !text.contains("return 0 if")
        );
    }
    text
}

fn report(c: &mut Command, code: i32) -> Value {
    serde_json::from_str(&run(c.args(["--format", "json"]), code)).unwrap()
}

fn audit(root: &Path, live: bool) -> Value {
    report(
        cli(root, "audit", live).arg("--suggestions"),
        if live { 1 } else { 2 },
    )
}

fn repair(root: &Path, proof: &Value, id: &str, live: bool) -> Command {
    let mut c = cli(root, "repair", live);
    c.args([
        "--suggestion",
        id,
        "--snapshot",
        proof["snapshotId"].as_str().unwrap(),
        "--review-id",
        proof["reviewInputs"]["id"].as_str().unwrap(),
    ]);
    c
}

#[test]
fn listing_edits_preserves_existing_reports_and_excludes_ambiguous_or_ineligible_changes() {
    let (dir, mut data) = setup(false);
    let p = dir.path();
    let plain = report(&mut cli(p, "audit", false), 2);
    assert!(plain["reviewInputs"].get("suggestions").is_none());
    let preview = audit(p, false);
    assert_eq!(preview["reviewInputs"]["id"], plain["reviewInputs"]["id"]);
    assert_eq!(preview["snapshotId"], plain["snapshotId"]);
    assert_eq!(preview["issues"], plain["issues"]);
    let edits = &preview["reviewInputs"]["suggestions"];
    assert_eq!(edits[0]["commentId"], "301");
    assert_eq!(edits[1]["source"], "greptile");
    assert_ne!(edits[0]["diffId"], edits[1]["diffId"]);
    let original = data[0].clone();
    for (i, (file, body)) in [
        ("test/cart.test.mjs", "```suggestion\nPRIVATE_TEST\n```"),
        (
            "src/postage.mjs",
            "```suggestion\nx\n```\n```suggestion\ny\n```",
        ),
        (
            "src/postage.mjs",
            "```suggestion\n  return subtotal > 50 ? 0 : 5;\n```",
        ),
        ("package.json", "```suggestion\nPRIVATE_SCRIPT\n```"),
        ("src/cart.mjs", "PRIVATE_COMMENT"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut entry = original.clone();
        entry["id"] = json!(i + 501);
        entry["body"] = json!(body);
        entry["path"] = json!(file);
        data.as_array_mut().unwrap().push(entry);
    }
    data[0]["id"] = json!(u64::MAX);
    fs::write(p.join("comments.json"), data.to_string()).unwrap();
    let mixed = audit(p, false);
    assert_eq!(mixed["reviewInputs"]["comments"], 7);
    let items = mixed["reviewInputs"]["suggestions"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["commentId"], u64::MAX.to_string());
    let pinned = pinned_preview(p);
    for id in ["501", "502", "503", "504", "505", "999"] {
        assert!(run(repair(p, &pinned, id, false).args(["--format", "patch"]), 2).is_empty());
    }
}

#[test]
fn both_pins_and_the_original_reviewed_blobs_are_required() {
    let (dir, mut data) = setup(false);
    let p = dir.path();
    let first = pinned_preview(p);
    for args in [
        vec![],
        vec!["--suggestion", "301"],
        vec!["--review-id", "a", "--snapshot", "b"],
    ] {
        assert!(run(cli(p, "repair", false).args(args), 2).is_empty());
    }
    assert!(run(repair(p, &first, "301", false).args(["--patch", "-"]), 2).is_empty());
    let mut wrong = first.clone();
    wrong["snapshotId"] = json!("a".repeat(64));
    assert!(run(&mut repair(p, &wrong, "301", false), 2).is_empty());
    data[0]["body"] = json!("```suggestion\n  return PRIVATE_CHANGED;\n```");
    fs::write(p.join("comments.json"), data.to_string()).unwrap();
    assert!(run(&mut repair(p, &first, "301", false), 2).is_empty());
    let second = pinned_preview(p);
    assert_ne!(first["reviewInputs"]["id"], second["reviewInputs"]["id"]);
    assert_eq!(first["snapshotId"], second["snapshotId"]);
    assert!(
        run(
            repair(p, &second, "301", false).args(["--format", "patch"]),
            2
        )
        .is_empty()
    );
    git(
        p,
        &["update-index", "--assume-unchanged", "src/postage.mjs"],
    );
    fs::write(p.join("src/postage.mjs"), "// changed\n// second line\n").unwrap();
    assert!(run(cli(p, "audit", false).arg("--suggestions"), 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Node image"]
fn only_the_edit_that_preserves_neighboring_examples_can_export_a_patch() {
    let (dir, _) = setup(false);
    let root = dir.path();
    let before = audit(root, true);
    for (index, id) in ["301", "302"].into_iter().enumerate() {
        let good = index == 0;
        let code = if good { 0 } else { 1 };
        let r = report(&mut repair(root, &before, id, true), code);
        let item = &before["reviewInputs"]["suggestions"][index];
        assert_eq!(r["mode"], "suggestion");
        assert_eq!(&r["suggestion"], item);
        assert_eq!(r["reviewId"], before["reviewInputs"]["id"]);
        assert_eq!(r["submissionId"], item["diffId"]);
        assert_eq!(r["baseline"]["snapshotId"], before["snapshotId"]);
        assert_eq!(r["verified"], good);
        let trial = &r["attempts"][0];
        assert_eq!(trial["diffId"], item["diffId"]);
        assert_eq!(trial["resolved"], json!(["POST-2 case 1"]));
        assert_eq!(trial["candidate"]["checks"]["test"], "passed");
        let patch = run(
            repair(root, &before, id, true).args(["--format", "patch"]),
            code,
        );
        if good {
            assert_eq!(trial["confirmation"]["verdict"], "passed");
            assert_eq!(alchemi_core::fingerprint([patch.as_str()]), item["diffId"]);
            assert!(patch.contains("+  return subtotal >= 50"));
            fs::write(root.join("verified.patch"), patch).unwrap();
            git(root, &["apply", "--check", "verified.patch"]);
        } else {
            assert!(patch.is_empty());
            assert_eq!(trial["regressions"], json!(["POST-1 case 1"]));
            assert!(trial["confirmation"].is_null());
        }
    }
    assert!(git(root, &["diff", "HEAD"]).is_empty());
}

#[test]
#[ignore = "uses the pinned Python image"]
fn a_multiline_python_suggestion_must_retain_collected_tests() {
    let (dir, _) = setup(true);
    let root = dir.path();
    let before = audit(root, true);
    let r = report(&mut repair(root, &before, "301", true), 0);
    assert_eq!(r["suggestion"]["line"], 1);
    assert_eq!(r["suggestion"]["endLine"], 2);
    assert!(r["baseline"]["suiteId"].is_string());
    assert_eq!(
        r["baseline"]["suiteId"],
        r["attempts"][0]["confirmation"]["suiteId"]
    );
    assert_eq!(r["verified"], true);
    assert!(git(root, &["diff", "HEAD"]).is_empty());
}

#[test]
#[ignore = "uses the pinned Node and browser images"]
fn offline_viewer_separates_an_unverified_edit_from_a_rejected_repair() {
    let (dir, _) = setup(false);
    let p = dir.path();
    let before = audit(p, true);
    let preview = run(
        cli(p, "audit", false).args(["--suggestions", "--format", "html"]),
        2,
    );
    let after = run(
        repair(p, &before, "302", true).args(["--format", "html"]),
        1,
    );
    let combined = pricing();
    let proof = audit(combined.path(), true);
    let html = run(
        pair(combined.path(), &proof).args(["--suggestion", "403", "--format", "html"]),
        1,
    );
    let site = tempdir().unwrap();
    let root = site.path();
    fs::write(root.join("index.html"), preview).unwrap();
    fs::write(root.join("repair.html"), after).unwrap();
    fs::write(root.join("combined.html"), html).unwrap();
    let checks = json!({"version":1,"requirements":[{"id":"VIEW","title":"Review suggested edits","journeys":[
        {"page":"index.html","viewport":"mobile",
         "steps":[{"action":"fill","id":"query","value":"missing"},{"action":"click","id":"review-suggestions"}],
         "expect":[{"id":"results-1","text":"Findings (2)"}]},
        {"page":"repair.html","viewport":"mobile",
         "steps":[{"action":"click","id":"changes"}],
         "expect":[{"id":"headline","text":"Repair rejected"},{"id":"summary","text":"Showing 2 of 5 checks"}]},
        {"page":"repair.html","viewport":"desktop",
         "steps":[{"action":"click","id":"changes"},{"action":"click","id":"changes"}],
         "expect":[{"id":"summary","text":"Showing 5 of 5 checks"}]},
        {"page":"combined.html","viewport":"mobile",
         "steps":[{"action":"click","id":"changes"}],
         "expect":[{"id":"headline","text":"Repair rejected"},{"id":"edit-401","text":"REQUIRED"},
           {"id":"edit-403","text":"UNNECESSARY"},{"id":"summary","text":"Showing 2 of 5 checks"}]}
    ]}]});
    fs::write(root.join("alchemi.audit.json"), checks.to_string()).unwrap();
    let mut c = cmd(root, env!("CARGO_BIN_EXE_alchemi"));
    c.args(["audit", ".", "--sandbox-image"])
        .arg(std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap())
        .arg("--docker-socket")
        .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    let r = report(&mut c, 0);
    for j in r["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(j["accessibility"], json!([]));
        assert_eq!(j["overflowPx"], 0);
        assert_eq!(j["blockedRequests"], 0);
    }
}

fn pricing() -> TempDir {
    let dir = copy("combined-reviews");
    let p = dir.path();
    let head = commit_fixture(p);
    let data = fs::read_to_string(fixture("reports/pricing-reviews.json")).unwrap();
    fs::write(
        p.join("comments.json"),
        data.replace(&"0".repeat(40), &head),
    )
    .unwrap();
    dir
}

fn pair(root: &Path, before: &Value) -> Command {
    let mut c = repair(root, before, "401", true);
    c.args(["--suggestion", "402"]);
    c
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_combined_patch_requires_both_repeated_omission_checks() {
    let dir = pricing();
    let p = dir.path();
    let a = audit(p, true);
    let r = report(&mut pair(p, &a), 0);
    assert_eq!(r["mode"], "suggestions");
    assert_eq!(r["verified"], true);
    assert_eq!(r["attempts"][0]["confirmation"]["verdict"], "passed");
    assert_eq!(
        r["suggestions"],
        json!(a["reviewInputs"]["suggestions"].as_array().unwrap()[..2])
    );
    for (i, key) in ["BULK case 1", "SHIP case 1"].iter().enumerate() {
        let o = &r["omissions"][i];
        assert_eq!(o["commentId"], r["suggestions"][i]["commentId"]);
        assert_eq!(o["status"], "required");
        assert_eq!(o["runs"][0], o["runs"][1]);
        assert_eq!(o["runs"][0]["suiteId"], r["baseline"]["suiteId"]);
        assert!(
            o["runs"][0]["mismatches"]
                .as_array()
                .unwrap()
                .contains(&json!(key))
        );
    }
    let patch = run(
        repair(p, &a, "402", true).args(["--suggestion", "401", "--format", "patch"]),
        0,
    );
    assert_eq!(
        alchemi_core::fingerprint([patch.as_str()]),
        r["submissionId"]
    );
    fs::write(p.join("verified.patch"), patch).unwrap();
    git(p, &["apply", "--check", "verified.patch"]);
    let extra = |fmt: &str| {
        run(
            pair(p, &a).args(["--suggestion", "403", "--format", fmt]),
            1,
        )
    };
    let rejected: Value = serde_json::from_str(&extra("json")).unwrap();
    assert_eq!(rejected["attempts"][0]["confirmation"]["verdict"], "passed");
    assert_eq!(rejected["verified"], false);
    assert_eq!(rejected["omissions"][2]["status"], "unnecessary");
    assert!(extra("patch").is_empty());
    assert!(git(p, &["diff", "HEAD"]).is_empty());
}

#[test]
fn conflicting_repeated_unavailable_or_excessive_selections_stop_before_execution() {
    let (dir, _) = setup(false);
    let p = dir.path();
    let a = pinned_preview(p);
    for (more, reason) in [
        (vec!["302"], "overlap"),
        (vec!["301"], "repeated"),
        (vec!["999"], "missing"),
        (vec!["302", "303", "304", "305"], "one to four"),
    ] {
        let mut c = repair(p, &a, "301", false);
        for id in more {
            c.args(["--suggestion", id]);
        }
        let result = c.args(["--format", "patch"]).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        let err = String::from_utf8(result.stderr).unwrap();
        assert!(err.contains(reason), "{err}");
    }
}

#[test]
#[ignore = "uses the pinned Node image"]
fn a_crash_after_omission_cannot_justify_an_edit() {
    let dir = pricing();
    let root = dir.path();
    let file = root.join("comments.json");
    let comments = fs::read_to_string(&file)
        .unwrap()
        .replace("shipping = subtotal", "shipping = bulk || subtotal");
    fs::write(file, comments).unwrap();
    let a = audit(root, true);
    let r = report(&mut pair(root, &a), 2);
    assert_eq!(r["attempts"][0]["confirmation"]["verdict"], "passed");
    assert_eq!(r["omissions"][0]["status"], "inconclusive");
    assert_eq!(r["verdict"], "incomplete");
    assert_eq!(r["verified"], false);
    assert!(run(pair(root, &a).args(["--format", "patch"]), 2).is_empty());
}

#[test]
#[ignore = "uses the pinned Node image"]
fn edits_across_modules_can_also_restore_failing_project_tests() {
    let dir = copy("combined-reviews");
    let p = dir.path();
    fs::write(p.join("src/quote.mjs"),"import { fee } from './fee.mjs';\nexport function quote(quantity) {\n  const price = quantity > 10 ? 4 : 5;\n  const subtotal = quantity * price;\n  return { subtotal, shipping: fee(subtotal) };\n}\n").unwrap();
    fs::write(
        p.join("src/fee.mjs"),
        "export function fee(subtotal) {\n  return subtotal > 40 ? 0 : 5;\n}\n",
    )
    .unwrap();
    let tests = p.join("test/quote.test.mjs");
    let mut suite = fs::read_to_string(&tests).unwrap();
    suite.push_str("test('boundary', () => assert.equal(quote(8).shipping, 0));\n");
    fs::write(tests, suite).unwrap();
    let head = commit_fixture(p);
    let mut data: Value =
        serde_json::from_slice(&fs::read(fixture("reports/pricing-reviews.json")).unwrap())
            .unwrap();
    data.as_array_mut().unwrap().truncate(2);
    data[0]["commit_id"] = json!(head);
    data[0]["line"] = json!(3);
    data[1]["commit_id"] = json!(head);
    data[1]["path"] = json!("src/fee.mjs");
    data[1]["line"] = json!(2);
    data[1]["body"] = json!("```suggestion\n  return subtotal >= 40 ? 0 : 5;\n```");
    fs::write(p.join("comments.json"), data.to_string()).unwrap();
    let a = audit(p, true);
    let r = report(&mut pair(p, &a), 0);
    assert_eq!(
        r["attempts"][0]["files"],
        json!(["src/fee.mjs", "src/quote.mjs"])
    );
    assert_eq!(r["baseline"]["checks"]["node:test"], "failed");
    assert_eq!(
        r["omissions"][1]["runs"][0]["checks"]["node:test"],
        "failed"
    );
    assert_eq!(
        r["omissions"][0]["runs"][0]["checks"]["node:test"],
        "passed"
    );
    assert_eq!(r["verified"], true);
}
