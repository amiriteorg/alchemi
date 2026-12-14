use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

fn clean(cmd: &str) -> Command {
    let mut command = Command::new(cmd);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
}
fn git(root: &Path, args: &[&str]) -> String {
    let result = clean("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout).unwrap().trim().into()
}
fn fixture() -> (TempDir, Value) {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("repo");
    let relative = "fixtures/rendered-page";
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    fs::create_dir_all(dir.join(relative)).unwrap();
    for file in ["page.html", "render.py"] {
        fs::copy(source.join(file), dir.join(relative).join(file)).unwrap();
    }
    fs::write(dir.join("unselected.txt"), "PRIVATE_unselected").unwrap();
    git(&dir, &["init", "--quiet"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "fixture"]);
    let mut plan: Value =
        serde_json::from_slice(&fs::read(source.join("plan.json")).unwrap()).unwrap();
    plan["commit"] = json!(git(&dir, &["rev-parse", "HEAD"]));
    (tmp, plan)
}
fn run(tmp: &TempDir, plan: &Value, live: bool) -> Output {
    run_head(tmp, plan, live, None)
}
fn run_head(tmp: &TempDir, plan: &Value, live: bool, head: Option<&str>) -> Output {
    invoke(tmp, plan, live, head, false)
}
fn invoke(tmp: &TempDir, plan: &Value, live: bool, head: Option<&str>, proof: bool) -> Output {
    invoke_pinned(tmp, plan, live, head, proof, None)
}
fn invoke_pinned(
    tmp: &TempDir,
    plan: &Value,
    live: bool,
    head: Option<&str>,
    proof: bool,
    pin: Option<&str>,
) -> Output {
    let path = tmp.path().join("plan.json");
    fs::write(&path, plan.to_string()).unwrap();
    let image = |key| {
        if live {
            std::env::var(key).unwrap()
        } else {
            format!("sha256:{}", "b".repeat(64))
        }
    };
    let socket = if live {
        std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap()
    } else {
        "/missing/docker.sock".into()
    };
    clean(env!("CARGO_BIN_EXE_alchemi"))
        .arg("render")
        .args(proof.then_some("--verify-fix"))
        .args(pin.into_iter().flat_map(|hash| ["--plan-sha256", hash]))
        .args(head.into_iter().flat_map(|id| ["--head", id]))
        .arg(tmp.path().join("repo"))
        .arg("--plan")
        .arg(path)
        .args([
            "--python-image",
            &image("ALCHEMI_PYTHON_IMAGE"),
            "--browser-image",
            &image("ALCHEMI_BROWSER_IMAGE"),
            "--docker-socket",
            &socket,
        ])
        .output()
        .unwrap()
}

#[test]
fn rejects_plan_drift_before_git_or_execution() {
    let (tmp, mut plan) = fixture();
    let pin = alchemi_core::strengthen::digest(&plan.to_string());
    plan["commit"] = json!("PRIVATE_bad");
    for hash in [pin.as_str(), "invalid"] {
        let reply = invoke_pinned(&tmp, &plan, false, None, false, Some(hash));
        assert_eq!(reply.status.code(), Some(2));
        let error = String::from_utf8_lossy(&reply.stderr);
        assert!(
            error.contains("plan digest") && !error.contains("PRIVATE_"),
            "{error}"
        );
        assert!(reply.stdout.is_empty());
    }
}

#[test]
fn rejects_partial_sources_and_empty_or_invalid_journeys() {
    let (tmp, original) = fixture();
    for (key, value, reason) in [
        ("commit", json!("HEAD"), "full commit ID"),
        ("script", json!("unselected.py"), "entry point"),
        ("files", json!(["../escape.py"]), "invalid or duplicate"),
        (
            "files",
            json!([".private/data.txt"]),
            "invalid or duplicate",
        ),
        (
            "files",
            json!(["target/index.html"]),
            "invalid or duplicate",
        ),
        (
            "files",
            json!(["fixtures/rendered-page/render.py", "missing.txt"]),
            "missing render input",
        ),
        ("files", json!(["a.py", "a.py"]), "invalid or duplicate"),
        ("journeys", json!([]), "1–8 browser journeys"),
        (
            "journeys",
            json!([{"page":"index.html","viewport":"mobile","expect":[]}]),
            "assertions",
        ),
        (
            "journeys",
            json!([{"page":"other.html","viewport":"mobile","expect":[]}]),
            "index.html",
        ),
        ("command", json!("PRIVATE_command"), "invalid render plan"),
    ] {
        let mut plan = original.clone();
        plan[key] = value;
        let result = run(&tmp, &plan, false);
        assert_eq!(result.status.code(), Some(2));
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains(reason) && !error.contains("PRIVATE_"),
            "{error}"
        );
        assert!(result.stdout.is_empty());
    }
}

#[test]
#[ignore = "uses pinned Python and browser images"]
fn generated_journeys_repeat_without_checkout_or_expected_values_in_reports() {
    let (tmp, mut plan) = fixture();
    let root = tmp.path().join("repo");
    fs::write(
        root.join("fixtures/rendered-page/render.py"),
        "raise Exception()",
    )
    .unwrap();
    for expected in [0, 1] {
        let reply = run(&tmp, &plan, true);
        assert_eq!(
            reply.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&reply.stderr)
        );
        let text = String::from_utf8(reply.stdout).unwrap();
        for secret in [
            "PRIVATE_",
            "$36",
            "Ticket price",
            "@@PRICE@@",
            "unselected.txt",
        ] {
            assert!(!text.contains(secret));
        }
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["commit"], plan["commit"]);
        assert!(report.get("outcome").is_none() && report.get("candidate").is_none());
        assert_eq!(
            report["planSha256"],
            alchemi_core::strengthen::digest(&plan.to_string())
        );
        assert_eq!(report["inputs"], 2);
        assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
        for attempt in report["attempts"].as_array().unwrap() {
            assert_eq!(attempt[0]["result"]["completedSteps"], 1);
            assert_eq!(
                attempt[0]["result"]["status"],
                if expected == 0 { "passed" } else { "failed" }
            );
        }
        plan["journeys"][0]["expect"][0]["text"] = json!("PRIVATE_wrong");
    }
    assert!(!root.join("target").exists());
    assert_eq!(
        fs::read_to_string(root.join("fixtures/rendered-page/render.py")).unwrap(),
        "raise Exception()"
    );
}

#[test]
#[ignore = "uses pinned Python and browser images"]
fn following_a_page_never_adopts_an_unapproved_generator_or_new_inputs() {
    let (tmp, mut plan) = fixture();
    let root = tmp.path().join("repo");
    let page = "fixtures/rendered-page/page.html";
    let script = "fixtures/rendered-page/render.py";
    let commit = || {
        git(&root, &["commit", "-qam", "revision"]);
        git(&root, &["rev-parse", "HEAD"])
    };
    let original = fs::read_to_string(root.join(page)).unwrap();
    fs::write(root.join(page), original.replace("@@PRICE@@", "49")).unwrap();
    let changed = commit();
    let check = |plan: &Value, id: &str| run_head(&tmp, plan, true, Some(id));
    let reject = |plan: &Value, id: &str| {
        let reply = check(plan, id);
        assert_eq!(reply.status.code(), Some(2));
        assert!(reply.stdout.is_empty());
    };
    for files in [
        json!([]),
        json!([script]),
        json!([page, page]),
        json!(["absent.js"]),
    ] {
        plan["followFiles"] = files;
        reject(&plan, &changed);
    }
    plan["followFiles"] = json!([page]);
    reject(&plan, "HEAD");
    let output = check(&plan, &changed);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["commit"], changed);
    assert_eq!(
        report["planSha256"],
        alchemi_core::strengthen::digest(&plan.to_string())
    );
    assert_eq!(report["status"], "failed");
    for attempt in report["attempts"].as_array().unwrap() {
        assert_eq!(attempt[0]["issues"][0]["rule"], "browser.result");
    }
    fs::write(root.join(page), original).unwrap();
    let restored = commit();
    assert_eq!(check(&plan, &restored).status.code(), Some(0));
    // A changed generator could still write a matching page.
    let generator = fs::read_to_string(root.join(script)).unwrap();
    fs::write(root.join(script), format!("{generator}\n# changed\n")).unwrap();
    reject(&plan, &commit());
    fs::write(root.join(script), generator).unwrap();
    fs::remove_file(root.join(page)).unwrap();
    reject(&plan, &commit());
}

#[test]
#[ignore = "uses a pinned Python image"]
fn missing_changing_and_oversize_outputs_never_reach_a_verdict() {
    let (tmp, mut plan) = fixture();
    let root = tmp.path().join("repo");
    for body in [
        "print('PRIVATE_output')",
        "raise Exception('PRIVATE_failure')",
        "out.symlink_to('/etc/hosts')",
        "out.write_bytes(b'X' * (8*1024*1024+1))",
        "out.write_text(str(uuid.uuid4()))",
    ] {
        fs::write(
            root.join("fixtures/rendered-page/render.py"),
            format!("import pathlib,sys,uuid\nout=pathlib.Path(sys.argv[2])\n{body}\n"),
        )
        .unwrap();
        git(&root, &["commit", "-qam", "control"]);
        plan["commit"] = json!(git(&root, &["rev-parse", "HEAD"]));
        let reply = run(&tmp, &plan, true);
        assert_eq!(reply.status.code(), Some(2));
        assert!(reply.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&reply.stderr).contains("PRIVATE_"));
    }
}

#[test]
#[ignore = "uses pinned Python and browser images"]
fn missing_assets_and_blockers_cannot_disguise_incomplete_evidence() {
    let (tmp, mut plan) = fixture();
    let root = tmp.path().join("repo");
    let file = root.join("fixtures/rendered-page/page.html");
    let text = fs::read_to_string(&file).unwrap().replace(
        "</head>",
        r#"<link rel="stylesheet" href="missing.css"></head>"#,
    );
    fs::write(file, text).unwrap();
    git(&root, &["commit", "-qam", "missing dependency"]);
    plan["commit"] = json!(git(&root, &["rev-parse", "HEAD"]));
    plan["journeys"][0]["expect"][0]["text"] = json!("PRIVATE_wrong");
    let reply = run(&tmp, &plan, true);
    assert_eq!(reply.status.code(), Some(2));
    let report: Value = serde_json::from_slice(&reply.stdout).unwrap();
    assert_eq!(report["status"], "unverified");
    for attempt in report["attempts"].as_array().unwrap() {
        // Chromium can retry the missing stylesheet. Every attempt must
        // record the block and the separate failed text assertion.
        assert!(attempt[0]["result"]["blockedRequests"].as_u64().unwrap() > 0);
        let issues = attempt[0]["issues"].as_array().unwrap();
        for rule in ["browser.blocked-request", "browser.result"] {
            assert!(issues.iter().any(|issue| issue["rule"] == rule));
        }
        assert_eq!(attempt[0]["result"]["status"], "failed");
    }
}

#[test]
fn fix_scope_covers_the_entire_tree_before_any_guest_starts() {
    let (tmp, mut plan) = fixture();
    let dir = tmp.path().join("repo");
    let page = "fixtures/rendered-page/page.html";
    plan["followFiles"] = json!([page]);
    let reject = |id: &str| {
        let reply = invoke(&tmp, &plan, false, Some(id), true);
        let err = String::from_utf8_lossy(&reply.stderr);
        assert!(
            err.contains("fix scope") && !err.contains("PRIVATE_"),
            "{err}"
        );
        assert_eq!(reply.status.code(), Some(2));
        assert!(reply.stdout.is_empty());
    };
    assert_eq!(
        invoke(&tmp, &plan, false, None, true).status.code(),
        Some(2)
    );
    reject(plan["commit"].as_str().unwrap());
    fs::write(dir.join(page), "PRIVATE_changed").unwrap();
    git(&dir, &["add", page]);
    git(&dir, &["update-index", "--chmod=+x", page]);
    git(&dir, &["commit", "-qm", "also change mode"]);
    reject(&git(&dir, &["rev-parse", "HEAD"]));
    git(&dir, &["update-index", "--chmod=-x", page]);
    for extra in ["new.txt", "unselected.txt"] {
        fs::write(dir.join(extra), "PRIVATE_extra").unwrap();
        git(&dir, &["add", extra]);
        git(&dir, &["commit", "-qm", "outside scope"]);
        reject(&git(&dir, &["rev-parse", "HEAD"]));
        git(&dir, &["rm", "-q", extra]);
    }
    git(&dir, &["commit", "-qm", "also delete"]);
    reject(&git(&dir, &["rev-parse", "HEAD"]));
}

#[test]
#[ignore = "uses pinned Python and browser images"]
fn proof_requires_a_reproduced_failure_and_a_clean_changed_page() {
    let (tmp, mut plan) = fixture();
    let root = tmp.path().join("repo");
    let page = "fixtures/rendered-page/page.html";
    let original = fs::read_to_string(root.join(page)).unwrap();
    let good = plan["commit"].as_str().unwrap().to_owned();
    plan["followFiles"] = json!([page]);
    let commit = |html: String| {
        fs::write(root.join(page), html).unwrap();
        git(&root, &["commit", "-qam", "template"]);
        git(&root, &["rev-parse", "HEAD"])
    };
    let bad = commit(original.replace("@@PRICE@@", "49"));
    let other = commit(original.replace("@@PRICE@@", "50"));
    let unchanged = commit(original.replace("@@PRICE@@", "36"));
    let warning = commit(original.replace("<main>", "").replace("</main>", ""));
    let blocked = commit(original.replace(
        "</head>",
        r#"<link rel="stylesheet" href="missing.css"></head>"#,
    ));
    fs::write(root.join(page), "PRIVATE_dirty").unwrap();
    for (base, head, exit, expected) in [
        (&bad, &good, 0, "journeysVerified"),
        (&bad, &other, 1, "candidateFailed"),
        (&good, &bad, 2, "baselinePassed"),
        (&good, &unchanged, 2, "unchangedPage"),
        (&bad, &warning, 2, "reviewRequired"),
        (&bad, &blocked, 2, "incomplete"),
    ] {
        plan["commit"] = json!(base);
        let reply = invoke(&tmp, &plan, true, Some(head), true);
        assert_eq!(
            reply.status.code(),
            Some(exit),
            "{expected} {}",
            String::from_utf8_lossy(&reply.stderr)
        );
        let text = String::from_utf8(reply.stdout).unwrap();
        for secret in ["PRIVATE_", "$36", "Ticket price", "@@PRICE@@", page] {
            assert!(!text.contains(secret));
        }
        let proof: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(proof["version"], 1);
        assert_eq!(proof["outcome"], expected);
        assert_eq!(proof["changedFiles"], 1);
        assert_eq!(proof["baseline"]["commit"], *base);
        assert_eq!(proof["candidate"]["commit"], *head);
        for side in ["baseline", "candidate"] {
            assert_eq!(
                proof[side]["planSha256"],
                alchemi_core::strengthen::digest(&plan.to_string())
            );
            assert_eq!(proof[side]["attempts"].as_array().unwrap().len(), 2);
        }
    }
    assert_eq!(
        fs::read_to_string(root.join(page)).unwrap(),
        "PRIVATE_dirty"
    );
}
