mod history;
use history::{command, commit, git, project};
use std::fs;

const PRICE: &str = include_str!("../../../fixtures/bisect/contract.json");
const BAD: &str = include_str!("../../../fixtures/test-replay/change/price.mjs");
const BIN: &str = env!("CARGO_BIN_EXE_alchemi");

#[test]
fn rejects_unpinned_or_checkout_inputs_and_excess_attempts() {
    let dir = project(PRICE);
    let p = &dir.path().join("repo");
    fs::write(p.join("spec.json"), PRICE).unwrap();
    let head = commit(p, "price.mjs", BAD);
    let before = git(p, &["status", "--porcelain"]);
    for (revision, spec, limit) in [
        ("HEAD", "../contract.json", "1"),
        (&head, "spec.json", "1"),
        (&head, "../contract.json", "4"),
        (&head, "../contract.json", "0"),
    ] {
        let out = command(p, BIN)
            .args([
                "fix",
                "--head",
                revision,
                "--spec",
                spec,
                "--max-attempts",
                limit,
                "--finding",
                "PRICE case 1",
                "--sandbox-image",
                &format!("sha256:{}", "1".repeat(64)),
                "--docker-socket",
                "/trusted.sock",
                "--format",
                "publication",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    assert_eq!(git(p, &["status", "--porcelain"]), before);
}

#[cfg(unix)]
mod controlled {
    use super::*;
    use serde_json::Value;
    use std::os::unix::fs::PermissionsExt;

    // Fixed responses model an inconsistent or missing second audit. The
    // transport reads the request without executing any of the project.
    fn fix(values: &str, finding: &str, format: &str, expected: i32) -> String {
        let dir = project(PRICE);
        let p = &dir.path().join("repo");
        fs::write(p.join("price.test.mjs"), "// PRIVATE_TEST\n").unwrap();
        fs::write(p.join("README"), "PRIVATE_OTHER_FILE\n").unwrap();
        let head = commit(p, "price.mjs", BAD);
        let docker = dir.path().join("docker");
        fs::write(&docker, include_str!("fix-runner.sh")).unwrap();
        fs::set_permissions(docker, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join("queue"), values).unwrap();
        fs::write(p.join("price.mjs"), "PRIVATE_DIRTY").unwrap();
        let out = command(p, BIN)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .args([
                "fix",
                "--head",
                &head,
                "--spec",
                "../contract.json",
                "--max-attempts",
                "1",
                "--finding",
                finding,
                "--sandbox-image",
                &format!("sha256:{}", "a".repeat(64)),
                "--docker-socket",
                "/trusted.sock",
                "--format",
                format,
            ])
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(expected), "{text} {err}");
        assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
        assert_eq!(fs::read_to_string(dir.path().join("queue")).unwrap(), "");
        assert_eq!(
            fs::read_to_string(p.join("price.mjs")).unwrap(),
            "PRIVATE_DIRTY"
        );
        assert_eq!(git(p, &["rev-parse", "HEAD"]), head);
        text
    }

    #[test]
    fn only_a_proven_change_for_the_selected_failure_can_emit_source() {
        for (values, finding, code) in [
            ("50\n", "OTHER case 1", 1),
            ("40\n", "PRICE case 1", 1),
            ("50\n40\n50\n", "PRICE case 1", 1),
            ("50\n40\ninvalid\n", "PRICE case 1", 2),
        ] {
            let text = fix(values, finding, "publication", code);
            let result: Value = serde_json::from_str(&text).unwrap();
            assert!(result.get("publication").is_none());
            assert_eq!(result["report"]["verified"], false);
            assert!(!text.contains("return items"));
        }
        let rejected = fix("50\n40\n50\n", "PRICE case 1", "git-pack", 1);
        assert!(!rejected.contains("publication"));
        assert!(fix("50\n40\n50\n", "PRICE case 1", "patch", 1).is_empty());
    }

    #[test]
    fn success_keeps_json_source_free_and_binds_the_diff_to_the_verified_file() {
        let verify = |format| fix("50\n40\n40\n", "PRICE case 1", format, 0);
        let text = verify("json");
        let report: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["report"]["verified"], true);
        assert!(report.get("publication").is_none());
        assert!(!text.contains("return items"));
        let publication: Value = serde_json::from_str(&verify("publication")).unwrap();
        assert_eq!(publication["report"], report["report"]);
        assert_eq!(
            publication["publication"]["tree"][0]["content"],
            include_str!("../../../fixtures/test-replay/base/price.mjs")
        );
        assert!(publication["publication"].get("packHex").is_none());
        let pack: Value = serde_json::from_str(&verify("git-pack")).unwrap();
        assert_eq!(pack["report"], report["report"]);
        for key in ["tree", "baseTree", "expectedTree"] {
            assert_eq!(pack["publication"][key], publication["publication"][key]);
        }
        assert!(
            pack["publication"]["packHex"]
                .as_str()
                .unwrap()
                .starts_with("5041434b")
        );
        assert_eq!(pack["publication"]["commit"].as_str().unwrap().len(), 40);
        let patch = verify("patch");
        assert_eq!(
            alchemi_core::fingerprint([patch.as_str()]),
            report["report"]["attempts"][0]["diffId"]
        );
    }
}

#[test]
fn operator_controls_preserve_unrecognized_files_and_parent_pauses() {
    let dir = project(PRICE);
    let state = dir.path();
    let control = |action: &str, extra: &[&str], code| {
        let out = command(state, BIN)
            .args(["autopilot", action, "--state"])
            .arg(state)
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code));
        if code == 0 {
            serde_json::from_slice(&out.stdout).unwrap()
        } else {
            serde_json::Value::Null
        }
    };
    fs::write(state.join("PAUSED"), "operator note").unwrap();
    control("resume", &[], 2);
    assert_eq!(
        fs::read_to_string(state.join("PAUSED")).unwrap(),
        "operator note"
    );
    let pr = ["--repo", "Example/Demo", "--pr", "42"];
    control("pause", &pr, 0);
    control("pause", &["--org", "example"], 0);
    assert_eq!(
        control("resume", &pr, 0)["pausedBy"],
        serde_json::json!(["global", "organization"])
    );
    assert_eq!(
        control("status", &["--repo", "other/demo"], 0)["pausedBy"],
        serde_json::json!(["global"])
    );
    control("pause", &["--pr", "42"], 2);
    for bad in ["../secret", "a//b", "a/../b", "a/b/.", "a/b/"] {
        control("pause", &["--repo", bad], 2);
    }
    let nested = ["--repo", "my_org/group/repo", "--pr", "7"];
    control("pause", &["--org", "My_Org"], 0);
    assert_eq!(
        control("status", &nested, 0)["pausedBy"],
        serde_json::json!(["global", "organization"])
    );
    control("pause", &nested, 0);
    assert_eq!(
        control("status", &nested, 0)["pausedBy"],
        serde_json::json!(["global", "organization", "pull-request"])
    );
}
