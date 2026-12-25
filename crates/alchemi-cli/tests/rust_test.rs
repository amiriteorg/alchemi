use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn clean(exe: &str) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    cmd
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

fn fixture(code: &str) -> (TempDir, String) {
    let dir = tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("tests")).unwrap();
    fs::create_dir(root.join(".cargo")).unwrap();
    for (file, text) in [
        (
            "Cargo.toml",
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'",
        ),
        (
            "Cargo.lock",
            "version=4\n[[package]]\nname='fixture'\nversion='0.1.0'",
        ),
        ("src/lib.rs", code),
        (
            "tests/public.rs",
            "#[test] fn private_case(){assert_eq!(2+2,4);}",
        ),
        (".cargo/config.toml", "[build]\nrustc='PRIVATE_TRAP'"),
        ("PRIVATE_DATA.txt", "PRIVATE_DATA"),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    (dir, head)
}

fn invoke(root: &Path, head: &str, args: &[&str], live: bool, code: i32) -> Value {
    let mut cmd = clean(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("rust-test")
        .arg(root)
        .args(["--head", head])
        .args(args);
    if live {
        cmd.arg("--sandbox-image")
            .arg(std::env::var("ALCHEMI_RUST_IMAGE").unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    } else {
        cmd.args([
            "--plan",
            "--sandbox-image",
            &format!("sha256:{}", "b".repeat(64)),
        ]);
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for raw in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(raw);
        assert!(!text.contains("PRIVATE_") && !text.contains("private_case"));
    }
    if !live && code == 2 {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

const UNIT: &[&str] = &["--standalone", "src/lib.rs"];
const PACKAGE: &[&str] = &["--package", "fixture"];

#[test]
fn rust_test_plan_uses_only_regular_committed_sources_and_binds_the_policy() {
    let (dir, head) = fixture("compile_error!(\"PRIVATE_DATA\");");
    let root = dir.path();
    let plan = |args: &[&str]| invoke(root, &head, args, false, 0);
    let single = plan(UNIT);
    assert_eq!(single["behavior"], "unverified");
    assert_eq!(single["inputs"], serde_json::json!(["src/lib.rs"]));
    assert_eq!(single["attempts"], serde_json::json!([]));
    let full = plan(PACKAGE);
    assert_eq!(
        full["inputs"],
        serde_json::json!(["Cargo.lock", "Cargo.toml", "src/lib.rs", "tests/public.rs"])
    );
    assert_ne!(single["snapshotId"], full["snapshotId"]);
    assert_ne!(
        single["snapshotId"],
        plan(&["--standalone", "src/lib.rs", "--min-tests", "2"])["snapshotId"]
    );
    fs::write(root.join("src/lib.rs"), "different").unwrap();
    fs::remove_file(root.join("Cargo.lock")).unwrap();
    assert_eq!(full, plan(PACKAGE));
    for bad in [
        &["--standalone", "../bad.rs"][..],
        &["--standalone", ".hidden.rs"],
        &["--standalone", "missing.rs"],
        &["--package", "*"],
        &["--package", "fixture", "--min-tests", "0"],
        &["--standalone", "src/lib.rs", "--package", "fixture"],
        &["--package", "fixture", "--snapshot", "wrong"],
    ] {
        invoke(root, &head, bad, false, 2);
    }
    invoke(root, "HEAD", UNIT, false, 2);
    git(root, &["add", "-u"]);
    git(root, &["commit", "-qm", "no lock"]);
    invoke(root, &git(root, &["rev-parse", "HEAD"]), PACKAGE, false, 2);
}

#[cfg(unix)]
#[test]
fn rust_test_rejects_linked_inputs_in_both_modes() {
    let (dir, _) = fixture("");
    let root = dir.path();
    fs::remove_file(root.join("src/lib.rs")).unwrap();
    std::os::unix::fs::symlink("../tests/public.rs", root.join("src/lib.rs")).unwrap();
    git(root, &["add", "-u"]);
    git(root, &["commit", "-qm", "linked"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    for flags in [UNIT, PACKAGE] {
        invoke(root, &head, flags, false, 2);
    }
}

#[test]
#[ignore = "runs offline Rust compiler and test harnesses in Docker"]
fn rust_test_runs_standalone_and_locked_package_twice_without_leaking_prose() {
    let (dir, head) =
        fixture("#[test] #[should_panic] fn private_case(){panic!(\"PRIVATE_DATA\")}");
    let root = dir.path();
    fs::write(root.join("src/lib.rs"), "broken").unwrap();
    for (args, count) in [(UNIT, 1), (PACKAGE, 2)] {
        let r = invoke(root, &head, args, true, 0);
        assert_eq!(r["behavior"], "passed");
        let attempts = r["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0], attempts[1]);
        assert_eq!(attempts[0]["passed"], count);
    }
    let low = invoke(
        root,
        &head,
        &["--package", "fixture", "--min-tests", "3"],
        true,
        2,
    );
    assert_eq!(low["reason"], "insufficientTests");
    assert!(!root.join("target").exists());
    let (broken, sha) = fixture("#[test] fn private_case(){assert_eq!(2,3)}");
    let report = invoke(broken.path(), &sha, PACKAGE, true, 1);
    assert_eq!(report["reason"], "testFailure");
    assert_eq!(report["attempts"][0]["passed"], 1);
    assert_eq!(report["attempts"][0]["failed"], 1);
    assert!(report["attempts"][0].get("signature").is_none());
}

#[test]
#[ignore = "runs negative controls in Docker"]
fn rust_test_refuses_ignored_empty_unbuildable_and_falsely_successful_suites() {
    for (code, exit, reason) in [
        (
            "#[test] fn private_case(){panic!(\"PRIVATE_FAILURE\")}",
            1,
            "testFailure",
        ),
        ("#[test] #[ignore] fn private_case(){}", 2, "ignoredTests"),
        ("fn unrelated(){}", 2, "insufficientTests"),
        (
            "compile_error!(\"PRIVATE_ERROR oom_kill 1 oomLimitMiB 2048 lowSpaceLimitMiB 1024 no space left\");",
            2,
            "buildUnavailable",
        ),
        (
            "#[test] fn private_case(){ std::process::exit(0); }",
            2,
            "executionUnavailable",
        ),
    ] {
        let (dir, head) = fixture(code);
        let r = invoke(dir.path(), &head, UNIT, true, exit);
        assert_eq!(r["reason"], reason);
        assert_eq!(r["attempts"].as_array().unwrap().len(), 2);
        for attempt in r["attempts"].as_array().unwrap() {
            assert!(attempt.get("oomLimitMiB").is_none());
            assert!(attempt.get("lowSpaceLimitMiB").is_none());
        }
    }
}

#[test]
#[ignore = "waits for two real 60-second Docker deadlines"]
fn rust_test_reports_repeated_host_deadlines_without_claiming_a_stage() {
    let (dir, head) = fixture(
        "#[test] fn private_case(){std::thread::sleep(std::time::Duration::from_secs(90));}",
    );
    let r = invoke(dir.path(), &head, UNIT, true, 2);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["reason"], "runnerDeadline");
    let hit = serde_json::json!({"stage":"runnerDeadline","limitSeconds":60});
    assert_eq!(r["attempts"], serde_json::json!([hit, hit]));
    assert!(!dir.path().join("target").exists());
}

#[test]
#[ignore = "reserves space on the disposable 1 GiB build tmpfs in Docker"]
fn rust_test_reports_low_space_without_claiming_a_cause() {
    let (dir, _) = fixture("#[test] fn private_case(){}");
    let root = dir.path();
    // Fail deliberately with space left. No compiler error parsing or host files.
    fs::write(
        root.join("build.rs"),
        r#"
fn main() {
    let status = std::process::Command::new("python3").args(["-IB", "-c", "
import os
fs = os.statvfs('/build')
assert fs.f_blocks * fs.f_frsize == 1 << 30
with open('/build/PRIVATE_DATA', 'xb') as f:
    os.posix_fallocate(f.fileno(), 0, fs.f_bavail * fs.f_frsize - (8 << 20))
"]).status().unwrap();
    assert!(status.success());
    panic!("PRIVATE_FAILURE");
}"#,
    )
    .unwrap();
    git(root, &["add", "build.rs"]);
    git(root, &["commit", "-qm", "build pressure"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let r = invoke(root, &head, PACKAGE, true, 2);
    assert_eq!(r["behavior"], "unverified");
    assert_eq!(r["reason"], "buildUnavailable");
    let hit = serde_json::json!({"stage":"buildUnavailable","lowSpaceLimitMiB":1024});
    assert_eq!(r["attempts"], serde_json::json!([hit, hit]));
    assert!(!root.join("target").exists());
}

fn cargo_fixtures() -> (TempDir, String, String, String) {
    let (dir, _) = fixture(
        r#"#[test] fn private_case() {
        assert_eq!(include_str!("../cases.json"),"[42]");
        assert!(include_str!("../client.ts").contains("42"));
    }"#,
    );
    let root = dir.path();
    let pin = |name: &str, text: &str| {
        fs::write(root.join(name), text).unwrap();
        format!("{}={}", name, alchemi_core::strengthen::digest(text))
    };
    let cases = pin("cases.json", "[42]");
    let client = pin("client.ts", "export const value = 42; // PRIVATE_SOURCE");
    pin("package.json", "[42]");
    pin("tsconfig.base.json", "[42]");
    pin("binary.txt", "abc\0xyz");
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "fixture data"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    fs::remove_file(root.join("cases.json")).unwrap();
    fs::write(root.join("client.ts"), "dirty").unwrap();
    (dir, head, cases, client)
}

#[test]
fn rust_fixture_pins_require_regular_visible_commit_inputs_and_match_bytes() {
    let (dir, head, cases, client) = cargo_fixtures();
    let root = dir.path();
    let plan = |flags: &[&str]| invoke(root, &head, flags, false, 0);
    let plain = plan(PACKAGE);
    assert!(plain.get("fixtures").is_none());
    let selected =
        |a: &str, b: &str| plan(&["--package", "fixture", "--fixture", a, "--fixture", b]);
    let pinned = selected(&cases, &client);
    assert_ne!(pinned["snapshotId"], plain["snapshotId"]);
    assert_eq!(pinned, selected(&client, &cases));
    assert_eq!(
        pinned["fixtures"]["cases.json"],
        alchemi_core::strengthen::digest("[42]")
    );
    assert_eq!(pinned["inputs"].as_array().unwrap().len(), 6);
    // Only the main settings of a project are never data.
    let settings = cases.replace("cases.json", "tsconfig.base.json");
    assert_eq!(
        selected(&cases, &settings)["fixtures"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    for bad in [
        "missing.json",
        "../cases.json",
        "package.json",
        ".cases.json",
        "target/tmp.ts",
        "src/lib.rs",
        "Cargo.lock",
        "a.sh",
        "client.ts",
    ] {
        let pin = cases.replace("cases.json", bad);
        invoke(
            root,
            &head,
            &["--package", "fixture", "--fixture", &pin],
            false,
            2,
        );
    }
    let nul = format!(
        "binary.txt={}",
        alchemi_core::strengthen::digest("abc\0xyz")
    );
    for flags in [
        vec![
            "--package",
            "fixture",
            "--fixture",
            &cases,
            "--fixture",
            &cases,
        ],
        vec!["--package", "fixture", "--fixture", &nul],
        vec!["--package", "fixture", "--fixture", "cases.json=123"],
        vec!["--standalone", "src/lib.rs", "--fixture", &cases],
        vec![
            "--package",
            "fixture",
            "--fixture",
            &cases,
            "--snapshot",
            plain["snapshotId"].as_str().unwrap(),
        ],
    ] {
        invoke(root, &head, &flags, false, 2);
    }
}

#[test]
#[ignore = "runs Rust compile-time includes in Docker"]
fn rust_fixture_includes_require_both_pins_and_ignore_the_working_tree() {
    let (dir, head, cases, client) = cargo_fixtures();
    let root = dir.path();
    let missing = invoke(
        root,
        &head,
        &["--package", "fixture", "--fixture", &cases],
        true,
        2,
    );
    assert_eq!(missing["reason"], "buildUnavailable");
    let full = invoke(
        root,
        &head,
        &[
            "--package",
            "fixture",
            "--fixture",
            &cases,
            "--fixture",
            &client,
        ],
        true,
        0,
    );
    assert_eq!(full["reason"], "repeatedPass");
    assert_eq!(full["attempts"][0]["passed"], 2);
    assert_eq!(full["attempts"][0], full["attempts"][1]);
    assert!(!root.join("cases.json").exists());
}

#[test]
fn rust_fixture_limits_count_bytes_and_git_mode() {
    let (dir, _) = fixture("");
    let root = dir.path();
    let mut pins = Vec::new();
    for index in 0..33 {
        let path = format!("case-{index}.csv");
        let text = if index == 0 {
            "a".repeat(256 * 1024)
        } else {
            index.to_string()
        };
        fs::write(root.join(&path), &text).unwrap();
        pins.push(format!(
            "{path}={}",
            alchemi_core::strengthen::digest(&text)
        ));
    }
    let large = "a".repeat(256 * 1024 + 1);
    fs::write(root.join("large.txt"), &large).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "regular data"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let mut flags = PACKAGE.to_vec();
    for pin in &pins[..32] {
        flags.extend(["--fixture", pin]);
    }
    let plan = invoke(root, &head, &flags, false, 0);
    assert_eq!(plan["fixtures"].as_object().unwrap().len(), 32);
    flags.extend(["--fixture", &pins[32]]);
    invoke(root, &head, &flags, false, 2);
    let oversize = format!("large.txt={}", alchemi_core::strengthen::digest(&large));
    invoke(
        root,
        &head,
        &["--package", "fixture", "--fixture", &oversize],
        false,
        2,
    );

    git(root, &["update-index", "--chmod=+x", "case-0.csv"]);
    git(root, &["commit", "-qm", "executable data"]);
    let executable = git(root, &["rev-parse", "HEAD"]);
    invoke(
        root,
        &executable,
        &["--package", "fixture", "--fixture", &pins[0]],
        false,
        2,
    );
}

#[test]
fn rust_large_build_requires_its_own_cargo_plan() {
    let (dir, head) = fixture("");
    let root = dir.path();
    let default = invoke(root, &head, PACKAGE, false, 0);
    let large = invoke(
        root,
        &head,
        &["--package", "fixture", "--large-build"],
        false,
        0,
    );
    let lean = invoke(
        root,
        &head,
        &["--package", "fixture", "--lean-build"],
        false,
        0,
    );
    let release = invoke(
        root,
        &head,
        &["--package", "fixture", "--release-build"],
        false,
        0,
    );
    let replay = invoke(
        root,
        &head,
        &["--package", "fixture", "--check-ignored"],
        false,
        0,
    );
    assert_eq!(release["buildProfile"], "release");
    assert_eq!(replay["ignoredReplay"]["status"], "notRun");
    assert!(default.get("ignoredReplay").is_none());
    invoke(
        root,
        &head,
        &[
            "--package",
            "fixture",
            "--probe-returns",
            "src/lib.rs",
            "--check-ignored",
        ],
        false,
        2,
    );
    for flag in ["--lean-build", "--large-build"] {
        invoke(
            root,
            &head,
            &["--package", "fixture", "--release-build", flag],
            false,
            2,
        );
    }
    assert!(default.get("buildProfile").is_none());
    assert_eq!(large["buildProfile"], "large");
    assert_eq!(lean["buildProfile"], "lean");
    let profiles = [
        (PACKAGE, &default),
        (&["--package", "fixture", "--release-build"][..], &release),
        (&["--package", "fixture", "--check-ignored"][..], &replay),
        (&["--package", "fixture", "--large-build"][..], &large),
        (&["--package", "fixture", "--lean-build"][..], &lean),
    ];
    for (flags, plan) in profiles {
        assert_eq!(plan["inputs"], default["inputs"]);
        for (other_flags, other) in profiles {
            if flags == other_flags {
                continue;
            }
            assert_ne!(other["snapshotId"], plan["snapshotId"]);
            let mut args = flags.to_vec();
            args.extend(["--snapshot", other["snapshotId"].as_str().unwrap()]);
            invoke(root, &head, &args, false, 2);
        }
    }
    invoke(
        root,
        &head,
        &["--package", "fixture", "--large-build", "--lean-build"],
        false,
        2,
    );
    for flag in [
        "--large-build",
        "--lean-build",
        "--release-build",
        "--check-ignored",
    ] {
        if flag != "--check-ignored" {
            invoke(root, &head, &["--standalone", "src/lib.rs", flag], false, 2);
        }
        let no_plan = clean(env!("CARGO_BIN_EXE_alchemi"))
            .arg("rust-test")
            .arg(root)
            .args([
                "--head",
                &head,
                "--package",
                "fixture",
                flag,
                "--sandbox-image",
                &format!("sha256:{}", "b".repeat(64)),
                "--docker-socket",
                "/missing/docker.sock",
            ])
            .output()
            .unwrap();
        assert_eq!(no_plan.status.code(), Some(2));
        assert!(no_plan.stdout.is_empty());
        assert!(String::from_utf8_lossy(&no_plan.stderr).contains("--snapshot"));
    }
}

#[test]
#[ignore = "runs the approved large Cargo profile in Docker"]
fn rust_large_build_repeats_passes_and_failures() {
    for (flag, profile, jobs) in [
        ("--large-build", "large", "3"),
        ("--lean-build", "lean", "1"),
    ] {
        for (body, exit, reason) in [
            (
                "assert_eq!(std::env::var(\"CARGO_BUILD_JOBS\").unwrap(),\"COUNT\");",
                0,
                "repeatedPass",
            ),
            ("panic!(\"PRIVATE_FAILURE\");", 1, "testFailure"),
        ] {
            let body = body.replace("COUNT", jobs);
            let (dir, head) = fixture(&format!("#[test] fn private_case(){{{body}}}"));
            let root = dir.path();
            let image = std::env::var("ALCHEMI_RUST_IMAGE").unwrap();
            let flags = ["--package", "fixture", flag, "--min-tests", "2"];
            let plan = clean(env!("CARGO_BIN_EXE_alchemi"))
                .arg("rust-test")
                .arg(root)
                .args(["--head", &head, "--plan", "--sandbox-image", &image])
                .args(flags)
                .output()
                .unwrap();
            assert!(plan.status.success());
            let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
            let mut args = flags.to_vec();
            args.extend(["--snapshot", plan["snapshotId"].as_str().unwrap()]);
            let r = invoke(root, &head, &args, true, exit);
            assert_eq!(r["snapshotId"], plan["snapshotId"]);
            assert_eq!(r["buildProfile"], profile);
            assert_eq!(r["reason"], reason);
            assert_eq!(r["attempts"].as_array().unwrap().len(), 2);
            assert_eq!(r["attempts"][0], r["attempts"][1]);
        }
    }
}

const PROBE: &[&str] = &["--package", "fixture", "--probe-returns", "src/lib.rs"];

#[test]
fn rust_guard_comparison_requires_two_independently_reviewed_snapshots() {
    let (dir, head) = fixture("#[test] fn private_case(){ if true {return;} assert!(true); }");
    let root = dir.path();
    let left = format!("sha256:{}", "b".repeat(64));
    let right = format!("sha256:{}", "c".repeat(64));
    let mut flags = PROBE.to_vec();
    flags.extend(["--compare-image", &right]);
    let before = invoke(root, &head, PROBE, false, 0);
    let plan = invoke(root, &head, &flags, false, 0);
    assert_eq!(plan["original"], before);
    assert_eq!(plan["kind"], "rustGuardComparison");
    assert_eq!(plan["comparison"], serde_json::json!({"status":"notRun"}));
    assert_eq!(plan["verifiedPatch"], false);
    assert_eq!(plan["alternative"]["image"], right);
    assert_ne!(plan["alternative"]["snapshotId"], before["snapshotId"]);
    assert_eq!(plan["alternative"]["returnProbe"], before["returnProbe"]);
    let original = before["snapshotId"].as_str().unwrap();
    let alternative = plan["alternative"]["snapshotId"].as_str().unwrap();
    let run = |extra: &[&str]| {
        let out = clean(env!("CARGO_BIN_EXE_alchemi"))
            .arg("rust-test")
            .arg(root)
            .args(PROBE)
            .args([
                "--head",
                &head,
                "--sandbox-image",
                &left,
                "--docker-socket",
                "/absent",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(
        run(&["--snapshot", original, "--compare-image", &right]).contains("--compare-snapshot")
    );
    assert!(
        run(&["--compare-snapshot", alternative, "--compare-image", &right]).contains("--snapshot")
    );
    assert!(
        run(&["--snapshot", original, "--compare-snapshot", alternative])
            .contains("--compare-image")
    );
    assert!(
        run(&[
            "--snapshot",
            original,
            "--compare-image",
            &right,
            "--compare-snapshot",
            original
        ])
        .contains("unexpected comparison snapshot")
    );
    for bad in [&left, "latest"] {
        let mut args = PROBE.to_vec();
        args.extend(["--compare-image", bad]);
        invoke(root, &head, &args, false, 2);
    }
    invoke(
        root,
        &head,
        &["--package", "fixture", "--compare-image", &right],
        false,
        2,
    );
    let mut pinned = flags.clone();
    pinned.extend(["--snapshot", original, "--compare-snapshot", alternative]);
    assert_eq!(invoke(root, &head, &pinned, false, 0), plan);
    pinned.push("--large-build");
    invoke(root, &head, &pinned, false, 2);
}

#[test]
fn rust_probe_pins_selection_and_rejects_empty_or_unavailable_sites() {
    let (dir, head) = fixture(
        r#"#[test]
fn private_case() -> Result<(), ()> {
    let Some(_) = Some(42) else { return Ok(()) };
    Ok(())
}"#,
    );
    let root = dir.path();
    let plain = invoke(root, &head, PACKAGE, false, 0);
    let plan = invoke(root, &head, PROBE, false, 0);
    assert!(plain.get("returnProbe").is_none());
    assert_ne!(plan["snapshotId"], plain["snapshotId"]);
    assert_eq!(plan["returnProbe"]["file"], "src/lib.rs");
    assert_eq!(plan["returnProbe"]["lines"], serde_json::json!([3]));
    assert_eq!(plan["returnProbe"]["attempts"], serde_json::json!([]));
    let unapproved = clean(env!("CARGO_BIN_EXE_alchemi"))
        .arg("rust-test")
        .arg(root)
        .args(PROBE)
        .args([
            "--head",
            &head,
            "--sandbox-image",
            &format!("sha256:{}", "b".repeat(64)),
            "--docker-socket",
            "/missing/docker.sock",
        ])
        .output()
        .unwrap();
    assert_eq!(unapproved.status.code(), Some(2));
    assert!(unapproved.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unapproved.stderr).contains("--snapshot"));
    let mut stale = PROBE.to_vec();
    stale.extend(["--snapshot", plain["snapshotId"].as_str().unwrap()]);
    invoke(root, &head, &stale, false, 2);
    for file in [
        "Cargo.toml",
        "tests/public.rs",
        "missing.rs",
        "../src/lib.rs",
    ] {
        invoke(
            root,
            &head,
            &["--package", "fixture", "--probe-returns", file],
            false,
            2,
        );
    }
}

#[test]
#[ignore = "runs the opening return checks in fresh Docker guests"]
fn rust_probe_distinguishes_early_success_from_running_the_test_body() {
    for (body, exit, reason) in [
        (
            r#"#[test] fn private_case(){ if false {return;} std::fs::write("/tmp/alchemi-return-0", "x").unwrap(); }"#,
            2,
            "returnProbeIncomplete",
        ),
        (
            "#[test] fn private_case(){ if true {return;} panic!(\"PRIVATE_FAILURE\"); }",
            2,
            "earlyReturnObserved",
        ),
        (
            "#[test] fn private_case(){ if false {return;} assert!(true); }",
            0,
            "repeatedPass",
        ),
        (
            "#[test] fn private_case(){ if false {return;} assert!(false); }",
            1,
            "testFailure",
        ),
        (
            "#[cfg(any())] #[test] fn private_case(){ if true {return;} assert!(false); }",
            2,
            "returnProbeIncomplete",
        ),
    ] {
        let (dir, head) = fixture(body);
        let root = dir.path();
        let image = std::env::var("ALCHEMI_RUST_IMAGE").unwrap();
        let out = clean(env!("CARGO_BIN_EXE_alchemi"))
            .arg("rust-test")
            .arg(root)
            .args(["--head", &head, "--plan", "--sandbox-image", &image])
            .args(PROBE)
            .output()
            .unwrap();
        assert!(out.status.success());
        let plan: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut args = PROBE.to_vec();
        args.extend(["--snapshot", plan["snapshotId"].as_str().unwrap()]);
        let r = invoke(root, &head, &args, true, exit);
        assert_eq!(r["reason"], reason);
        for attempt in r["returnProbe"]["attempts"].as_array().unwrap() {
            assert!(attempt.get("returns").is_none());
            assert!(attempt.get("signature").is_none());
        }
        assert_eq!(
            r["returnProbe"]["attempts"].as_array().unwrap().len(),
            if exit == 1 { 0 } else { 2 }
        );
        if reason == "earlyReturnObserved" {
            assert_eq!(r["returnProbe"]["returnedEarly"], serde_json::json!([1]));
            assert_eq!(r["attempts"][0]["passed"], 2);
        }
        assert_eq!(fs::read_to_string(root.join("src/lib.rs")).unwrap(), body);
    }
}

#[test]
fn rust_follow_rebuilds_both_plan_ids_only_for_identical_staged_inputs() {
    let (dir, head) = fixture("#[test] fn private_case(){ if true {return;} assert!(true); }");
    let root = dir.path();
    let other = format!("sha256:{}", "c".repeat(64));
    let mut flags = PROBE.to_vec();
    flags.extend(["--compare-image", &other]);
    let plan = invoke(root, &head, &flags, false, 0);
    let primary = plan["original"]["snapshotId"].as_str().unwrap();
    let second = plan["alternative"]["snapshotId"].as_str().unwrap();
    let change = |path: &str, text: &str| {
        fs::write(root.join(path), text).unwrap();
        git(root, &["add", path]);
        git(root, &["commit", "-qm", "next"]);
        git(root, &["rev-parse", "HEAD"])
    };
    let next = change("notes.md", "docs");
    fs::write(root.join("src/lib.rs"), "dirty").unwrap();
    let follow = |target: &str, left: &str, right: &str, code| {
        let mut args = flags.clone();
        args.extend([
            "--snapshot",
            left,
            "--compare-snapshot",
            right,
            "--follow-head",
            target,
        ]);
        invoke(root, &head, &args, false, code)
    };
    let current = follow(&next, primary, second, 0);
    assert_eq!(current, invoke(root, &next, &flags, false, 0));
    for side in ["original", "alternative"] {
        assert_ne!(current[side]["snapshotId"], plan[side]["snapshotId"]);
        assert_eq!(current[side]["headCommit"], next);
        assert!(current[side]["attempts"].as_array().unwrap().is_empty());
    }
    follow(&head, primary, second, 2);
    follow("HEAD", primary, second, 2);
    follow(&next, primary, primary, 2);
    follow(&next, second, primary, 2);
    let mut partial = flags.clone();
    partial.extend(["--snapshot", primary, "--follow-head", &next]);
    invoke(root, &head, &partial, false, 2);
    let single = invoke(root, &head, UNIT, false, 0);
    let mut args = UNIT.to_vec();
    args.extend(["--follow-head", &next]);
    invoke(root, &head, &args, false, 2);
    args.extend(["--snapshot", single["snapshotId"].as_str().unwrap()]);
    assert_eq!(
        invoke(root, &head, &args, false, 0),
        invoke(root, &next, UNIT, false, 0)
    );
    let changed = change("tests/public.rs", "#[test] fn replacement(){}");
    follow(&changed, primary, second, 2);
    // Standalone builds never receive other package files.
    args[3] = &changed;
    assert_eq!(
        invoke(root, &head, &args, false, 0),
        invoke(root, &changed, UNIT, false, 0)
    );
    let edited = change(
        "src/lib.rs",
        "#[test] fn private_case(){ if false {return;} assert!(true); }",
    );
    args[3] = &edited;
    invoke(root, &head, &args, false, 2);
    for (path, text) in [
        ("build.rs", "fn main(){}"),
        ("shader.wgsl", "shader"),
        ("Cargo.lock", "other"),
    ] {
        git(
            root,
            &["restore", "--source", &head, "--staged", "--worktree", "."],
        );
        let added = change(path, text);
        follow(&added, primary, second, 2);
    }
    git(
        root,
        &["restore", "--source", &head, "--staged", "--worktree", "."],
    );
    git(root, &["rm", "tests/public.rs"]);
    git(root, &["commit", "-qm", "remove"]);
    follow(&git(root, &["rev-parse", "HEAD"]), primary, second, 2);
}

#[test]
fn rust_follow_never_authorizes_a_socket_or_a_changed_fixture() {
    let (dir, head) = fixture("#[test] fn sample(){}");
    let root = dir.path();
    fs::write(root.join("data.txt"), "before").unwrap();
    git(root, &["add", "data.txt"]);
    git(root, &["commit", "-qm", "data"]);
    let approved = git(root, &["rev-parse", "HEAD"]);
    let pin = format!("data.txt={}", alchemi_core::strengthen::digest("before"));
    let flags = ["--package", "fixture", "--fixture", &pin];
    let plan = invoke(root, &approved, &flags, false, 0);
    let mut args = flags.to_vec();
    args.extend([
        "--snapshot",
        plan["snapshotId"].as_str().unwrap(),
        "--follow-head",
        &head,
    ]);
    invoke(root, &approved, &args, false, 2);
    fs::write(root.join("data.txt"), "after").unwrap();
    git(root, &["commit", "-qam", "changed fixture"]);
    let changed = git(root, &["rev-parse", "HEAD"]);
    args[7] = &changed;
    invoke(root, &approved, &args, false, 2);
    let out = clean(env!("CARGO_BIN_EXE_alchemi"))
        .arg("rust-test")
        .arg(root)
        .args([
            "--head",
            &approved,
            "--sandbox-image",
            &format!("sha256:{}", "b".repeat(64)),
            "--docker-socket",
            "/absent",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--follow-head"));
}

#[test]
#[ignore = "uses the approved local Docker image"]
fn rust_replay_is_conditional_and_repeated() {
    for (attr, body, code, reason, status) in [
        ("#[ignore]", "", 2, "ignoredTests", "passed"),
        ("#[ignore]", "panic!()", 1, "ignoredReplayFailure", "failed"),
        ("", "panic!()", 1, "testFailure", "notRun"),
        ("", "", 0, "repeatedPass", "notRun"),
    ] {
        let (dir, head) = fixture(&format!("#[test] {attr} fn private_case(){{{body}}}"));
        let image = std::env::var("ALCHEMI_RUST_IMAGE").unwrap();
        let flags = ["--standalone", "src/lib.rs", "--check-ignored"];
        let plan = clean(env!("CARGO_BIN_EXE_alchemi"))
            .arg("rust-test")
            .arg(dir.path())
            .args(["--head", &head, "--plan", "--sandbox-image", &image])
            .args(flags)
            .output()
            .unwrap();
        assert!(plan.status.success());
        let plan: Value = serde_json::from_slice(&plan.stdout).unwrap();
        let mut args = flags.to_vec();
        args.extend(["--snapshot", plan["snapshotId"].as_str().unwrap()]);
        let r = invoke(dir.path(), &head, &args, true, code);
        assert_eq!(r["reason"], reason);
        assert_eq!(r["ignoredReplay"]["status"], status);
        let attempts = r["ignoredReplay"]["attempts"].as_array().unwrap();
        if attr.is_empty() {
            assert!(attempts.is_empty());
        } else {
            assert_eq!(r["attempts"][0]["ignored"], 1);
            assert_eq!(attempts.len(), 2);
            assert_eq!(attempts[0], attempts[1]);
            assert_eq!(attempts[0]["ignored"], 0);
        }
        assert!(!r.to_string().contains("signature") && !r.to_string().contains("control"));
    }
}

fn check(root: &Path, head: &str, image: &str, flags: &[&str], exit: i32) -> Value {
    let output = clean(env!("CARGO_BIN_EXE_alchemi"))
        .arg("rust-check")
        .arg(root)
        .args([
            "--head",
            head,
            "--sandbox-image",
            image,
            "--package",
            "fixture",
        ])
        .args(flags)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(exit), "{stderr} {stdout}");
    for forbidden in ["PRIVATE_", "private_case", "signature", "/work/", "/build/"] {
        assert!(!stdout.contains(forbidden) && !stderr.contains(forbidden));
    }
    if stdout.is_empty() {
        assert_eq!(exit, 2);
        return Value::Null;
    }
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["behavior"], "unverified");
    assert_eq!(report["kind"], "cargoTestCheck");
    assert!(report.get("largeCompilerCandidate").is_none());
    assert_eq!(report["buildProfile"], "test");
    assert_eq!(report["cargoJobs"], 2);
    assert!(report.get("passed").is_none());
    report
}

#[test]
fn rust_check_has_separate_authorization_and_no_test_verdict() {
    let (dir, head) = fixture("#[test] fn private_case(){panic!()}");
    let root = dir.path();
    let image = format!("sha256:{}", "b".repeat(64));
    let test = invoke(
        root,
        &head,
        &["--package", "fixture", "--lean-build"],
        false,
        0,
    );
    let plan = check(root, &head, &image, &["--plan"], 0);
    assert_eq!(plan["status"], "notRun");
    assert_eq!(plan["inputs"], test["inputs"]);
    assert_ne!(plan["snapshotId"], test["snapshotId"]);
    assert_eq!(plan["attempts"], serde_json::json!([]));
    let other = format!("sha256:{}", "c".repeat(64));
    assert_ne!(
        plan["snapshotId"],
        check(root, &head, &other, &["--plan"], 0)["snapshotId"]
    );
    for flags in [
        vec!["--docker-socket", "/missing"],
        vec![
            "--docker-socket",
            "/missing",
            "--snapshot",
            test["snapshotId"].as_str().unwrap(),
        ],
        vec!["--plan", "--min-tests", "1"],
        vec!["--plan", "--check-ignored"],
        vec!["--plan", "--fixture", "private.txt=no"],
    ] {
        assert!(check(root, &head, &image, &flags, 2).is_null());
    }
}

#[test]
#[ignore = "uses a trusted local Rust image and Docker socket"]
fn rust_check_compares_test_targets_and_reports_only_local_compiler_locations() {
    let image = std::env::var("ALCHEMI_RUST_IMAGE").unwrap();
    let socket = std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap();
    let (dir, head) = fixture("#[test] fn private_case(){panic!(\"PRIVATE_PANIC\")}");
    let root = dir.path();
    let run = |head: &str, exit| {
        let plan = check(root, head, &image, &["--plan"], 0);
        let pin = plan["snapshotId"].as_str().unwrap();
        let report = check(
            root,
            head,
            &image,
            &["--snapshot", pin, "--docker-socket", &socket],
            exit,
        );
        assert_eq!(report["snapshotId"], pin);
        assert_eq!(report["attempts"].as_array().unwrap().len(), 2);
        let text = serde_json::to_string_pretty(&report).unwrap() + "\n";
        let pin = alchemi_core::strengthen::digest(&text);
        let read = read_check(root, &text, &pin, 0);
        for key in [
            "attempts",
            "status",
            "diagnostics",
            "targets",
            "snapshotId",
            "behavior",
        ] {
            assert_eq!(read[key], report[key]);
        }
        report
    };
    fs::write(
        root.join("tests/public.rs"),
        "#[test] fn private_case(){\n let _:u8 = \"PRIVATE_TEXT\";\n}",
    )
    .unwrap();
    let good = run(&head, 0);
    assert_eq!(good["status"], "checked");
    assert_eq!(good["targets"], 2);
    git(root, &["add", "tests/public.rs"]);
    git(root, &["commit", "-qm", "type mismatch"]);
    let bad = run(&git(root, &["rev-parse", "HEAD"]), 1);
    assert_eq!(bad["status"], "diagnostics");
    assert_eq!(
        bad["diagnostics"],
        serde_json::json!([{"file":"tests/public.rs","line":2,"code":"E0308"}])
    );
    fs::write(
        root.join("build.rs"),
        "fn main(){panic!(\"PRIVATE_BUILD\")}",
    )
    .unwrap();
    git(root, &["add", "build.rs"]);
    git(root, &["commit", "-qm", "broken build script"]);
    let unavailable = run(&git(root, &["rev-parse", "HEAD"]), 2);
    assert_eq!(unavailable["status"], "unverified");
    assert_eq!(unavailable["diagnostics"], serde_json::json!([]));
}

fn read_check(root: &Path, text: &str, pin: &str, exit: i32) -> Value {
    use std::{io::Write, process::Stdio};
    let mut child = clean(env!("CARGO_BIN_EXE_alchemi"))
        .arg("rust-check-read")
        .arg(root)
        .args(["--report-sha256", pin])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It can refuse its arguments before it reads this.
    let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
    let out = child.wait_with_output().unwrap();
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE"));
    }
    assert_eq!(
        out.status.code(),
        Some(exit),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if exit == 0 {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        Value::Null
    }
}

#[test]
fn rust_check_reader_reconstructs_locked_observations_and_rejects_relabeling() {
    use alchemi_core::strengthen::digest;
    use serde_json::json;
    let (dir, _) = fixture("fn helper(){}");
    let root = dir.path();
    let lock = format!(
        "version = 4\n[[package]]\nname = \"dep\"\nversion = \"1.0.0\"\nsource = \"registry+https://PRIVATE.invalid\"\nchecksum = \"{}\"\n",
        "a".repeat(64)
    );
    fs::write(root.join("Cargo.lock"), lock).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "locked source"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let plan = check(
        root,
        &head,
        &format!("sha256:{}", "b".repeat(64)),
        &["--plan"],
        0,
    );
    let encoded = |r: &Value| serde_json::to_string_pretty(r).unwrap() + "\n";
    let read = |r: &Value, exit| {
        let text = encoded(r);
        read_check(root, &text, &digest(&text), exit)
    };
    read(&plan, 2);
    let mut r = plan.clone();
    r["attempts"] = json!(["diagnostics", "diagnostics"]);
    r["status"] = json!("diagnostics");
    r["diagnostics"] = json!([{"file":"tests/public.rs","line":1,"code":"E0308"}]);
    fs::write(root.join("tests/public.rs"), "\nPRIVATE\n").unwrap();
    let summary = read(&r, 0);
    assert_eq!(summary["diagnostics"], r["diagnostics"]);
    assert_eq!(summary["behavior"], "unverified");
    assert_eq!(summary["verifiedPatch"], false);
    assert_eq!(summary["reportSha256"], digest(&encoded(&r)));
    for key in ["fixtures", "inputs", "image"] {
        assert!(summary.get(key).is_none());
    }
    for (field, bad) in [
        ("diagnostics", json!([])),
        ("behavior", json!("passed")),
        ("status", json!("checked")),
        ("inputs", json!(["Cargo.toml"])),
        ("image", json!(format!("sha256:{}", "1".repeat(64)))),
        ("package", json!("other")),
        ("snapshotId", json!("a".repeat(64))),
        ("message", json!("PRIVATE")),
        ("attempts", json!(["diagnostics", "runnerDeadline"])),
        ("targets", json!(1)),
    ] {
        let mut bad_report = r.clone();
        bad_report[field] = bad;
        read(&bad_report, 2);
    }
    for (field, bad) in [
        ("line", json!(2)),
        ("code", json!("PRIVATE")),
        ("file", json!("Cargo.toml")),
        ("file", json!("missing.rs")),
    ] {
        let mut b = r.clone();
        b["diagnostics"][0][field] = bad;
        read(&b, 2);
    }
    let bytes = encoded(&r);
    read_check(root, &bytes, &"0".repeat(64), 2);
    let duplicate = bytes.replacen('{', "{\n  \"version\": 1,", 1);
    read_check(root, &duplicate, &digest(&duplicate), 2);
    let mut r = plan;
    r["attempts"] = json!(["checked", "checked"]);
    r["status"] = json!("checked");
    r["targets"] = json!(2);
    read(&r, 0);
    r["targets"] = json!(65);
    read(&r, 2);
    r["status"] = json!("unverified");
    r["targets"] = Value::Null;
    read(&r, 0);
    r["attempts"] = json!(["registryUnavailable", "registryUnavailable"]);
    r["unreadableRegistrySource"] = json!({"line":2,"name":"dep","version":"1.0.0"});
    read(&r, 0);
    r["unreadableRegistrySource"]["line"] = json!(3);
    read(&r, 2);
    r["unreadableRegistrySource"] = Value::Null;
    r["attempts"] = json!(["buildUnavailable", "buildUnavailable"]);
    r["largeCompilerCandidate"] = json!({"name":"dep","version":"1.0.0"});
    read(&r, 2);
    r["oomLimitMiB"] = json!(6144);
    r["lowSpaceLimitMiB"] = json!(3072);
    read(&r, 0);
    r["largeCompilerCandidate"]["version"] = json!("1.0.1");
    read(&r, 2);
    r.as_object_mut().unwrap().remove("largeCompilerCandidate");
    r["attempts"][0] = json!("runnerDeadline");
    read(&r, 2);
    r["lowSpaceLimitMiB"] = Value::Null;
    r["oomLimitMiB"] = Value::Null;
    read(&r, 0);
}
