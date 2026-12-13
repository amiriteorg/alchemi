use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn explore(root: &Path, live: bool, args: &[&str], code: i32) -> Value {
    let (image, socket) = if live {
        (
            std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap(),
            std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap(),
        )
    } else {
        (
            format!("sha256:{}", "0".repeat(64)),
            "/tmp/no-alchemi-browser.sock".into(),
        )
    };
    let out = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("explore")
        .arg(root)
        .args([
            "--sandbox-image",
            &image,
            "--docker-socket",
            &socket,
            "--format",
            "json",
        ])
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(code), "{err} {text}");
    assert!(!text.contains("PRIVATE_") && !err.contains("PRIVATE_"));
    if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap()
    }
}

fn save(root: &Path, page: &str, content: &str) {
    fs::write(root.join(page),format!(r#"<!doctype html><html lang="en"><title>PRIVATE_TITLE</title><meta name="viewport" content="width=device-width, initial-scale=1"><main>{content}</main></html>"#)).unwrap();
}

#[test]
fn discovery_is_bounded_and_unavailable_browsers_cannot_pass() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    save(root, ".hidden.html", "<h1>Ignored</h1>");
    #[cfg(unix)]
    std::os::unix::fs::symlink(".hidden.html", root.join("link.html")).unwrap();
    assert!(explore(root, false, &[], 2).is_null());
    save(root, "index.html", "<h1>PRIVATE_TEXT</h1>");
    for args in [
        vec!["--limit", "0"],
        vec!["--limit", "9"],
        vec!["--page", "../index.html"],
        vec!["--page", "index.html", "--page", "index.html"],
        vec!["--page", "https://example.invalid/"],
    ] {
        assert!(explore(root, false, &args, 2).is_null());
    }
    let first = explore(root, false, &[], 2);
    assert_eq!(first["verdict"], "incomplete");
    assert_eq!(first["pagesAvailable"], 1);
    assert_eq!(first["summary"]["unverified"], 2);
    assert!(first["views"][0]["reading"].is_null());
    let id = first["snapshotId"].as_str().unwrap();
    assert!(explore(root, false, &["--limit", "2", "--snapshot", id], 2).is_null());
    fs::write(root.join("site.css"), "main{}").unwrap();
    assert!(explore(root, false, &["--snapshot", id], 2).is_null());
    for i in 0..8 {
        save(root, &format!("page{i}.html"), "<p>Page</p>");
    }
    assert!(explore(root, false, &[], 2).is_null());
    let narrow = explore(root, false, &["--page", "index.html"], 2);
    assert_eq!(narrow["pagesAvailable"], 9);
    assert_eq!(narrow["views"].as_array().unwrap().len(), 2);
}

#[test]
#[ignore = "uses the pinned browser image"]
fn discovers_the_mobile_only_panel_failure_and_rechecks_independent_actions() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let source = include_str!("../../../fixtures/explore-studio/index.html");
    let file = root.join("index.html");
    fs::write(&file, source).unwrap();
    let broken = explore(root, true, &[], 1);
    assert_eq!(broken["verdict"], "failed");
    assert_eq!(broken["summary"]["actions"], 8);
    for (i, v) in broken["views"].as_array().unwrap().iter().enumerate() {
        assert_eq!(v["reading"]["overflowPx"], 0);
        assert_eq!(v["actions"][0]["effect"], "responded");
        assert_eq!(
            v["actions"][1]["runs"],
            if i == 0 {
                json!(["overflow", "overflow"])
            } else {
                json!(["responded"])
            }
        );
        assert_eq!(v["actions"][2]["runs"], json!(["unchanged", "unchanged"]));
        assert_eq!(
            v["actions"][3]["runs"],
            json!(["missingPage", "missingPage"])
        );
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    let fixed=source.replace("width: 600px","width: 100%")
        .replace("</script>",r##"document.querySelector("#cancel").onclick=()=>document.querySelector("#message").textContent="PRIVATE_CANCELLED";</script>"##);
    fs::write(&file, fixed).unwrap();
    save(root, "directions.html", "<h1>Location</h1>");
    let green = explore(root, true, &[], 0);
    assert_eq!(green["summary"]["passed"], 4);
    assert_eq!(green["pagesAvailable"], 2);
    assert_eq!(green["views"][2]["actions"][3]["effect"], "navigated");
    assert_eq!(green["views"][3]["reading"]["controls"][3]["tabStop"], 4);
    assert_ne!(green["snapshotId"], broken["snapshotId"]);
}

#[test]
#[ignore = "uses the pinned browser image"]
fn focus_placeholders_and_unchecked_controls_are_explicit() {
    let dir = tempdir().unwrap();
    save(
        dir.path(),
        "index.html",
        r##"<h1>Check</h1>
        <button tabindex="-1" onclick="this.textContent='PRIVATE_DONE'">Go</button>
        <a href="#">Placeholder</a><a href="#PRIVATE_ANCHOR">Info</a>
        <a href="https://example.invalid/PRIVATE_URL">Remote</a>
        <button hidden>Hidden</button><button disabled>Disabled</button><button>Later</button>"##,
    );
    let r = explore(dir.path(), true, &["--limit", "3"], 2);
    assert_eq!(r["summary"]["skipped"], 2);
    assert_eq!(r["summary"]["excludedLinks"], 2);
    assert_eq!(
        r["views"][1]["reading"]["controls"][0]["tabStop"],
        Value::Null
    );
    for v in r["views"].as_array().unwrap() {
        assert_eq!(v["reading"]["total"], 4);
        assert_eq!(v["actions"][0]["effect"], "responded");
        assert_eq!(v["actions"][1]["effect"], "unchanged");
        assert_eq!(v["actions"][2]["effect"], "missingFragment");
    }
}

#[test]
#[ignore = "uses the pinned browser image"]
fn background_activity_does_not_count_as_feedback_and_click_errors_are_rechecked() {
    let dir = tempdir().unwrap();
    save(
        dir.path(),
        "clock.html",
        r#"<h1>Clock</h1><button>Stop</button><output>0</output>
        <script>setInterval(() => document.querySelector("output").textContent = Date.now(), 20)</script>"#,
    );
    save(
        dir.path(),
        "events.html",
        r#"<h1>Events</h1>
        <button onclick="throw Error('PRIVATE_EVENT')">Open</button>
        <button onclick="this.textContent='PRIVATE_LOADING'; fetch('https://example.invalid/PRIVATE_URL').catch(()=>{})">Load</button>
        <details><summary>More</summary>PRIVATE_DETAILS</details>"#,
    );
    let report = explore(dir.path(), true, &[], 1);
    assert_eq!(report["summary"]["unverified"], 2);
    assert_eq!(report["summary"]["failed"], 2);
    for view in report["views"].as_array().unwrap() {
        let actions = &view["actions"];
        if view["page"] == "clock.html" {
            assert_eq!(actions[0]["runs"], json!(["unstable"]));
        } else {
            assert_eq!(view["reading"]["pageErrors"], 0);
            assert_eq!(actions[0]["runs"], json!(["pageError", "pageError"]));
            assert_eq!(actions[1]["runs"], json!(["blocked"]));
            assert_eq!(actions[2]["runs"], json!(["responded"]));
        }
    }
}

#[test]
#[ignore = "uses the pinned browser image"]
fn empty_pages_errors_and_axe_violations_survive_redaction() {
    let dir = tempdir().unwrap();
    save(dir.path(), "blank.html", "");
    save(
        dir.path(),
        "error.html",
        r#"<h1>Dashboard</h1><input type="text"><script>throw Error("PRIVATE_STACK")</script>"#,
    );
    save(
        dir.path(),
        "offline.html",
        r#"<h1>Offline</h1><script src="https://example.invalid/PRIVATE_SCRIPT.js"></script>"#,
    );
    let r = explore(dir.path(), true, &[], 1);
    assert_eq!(r["summary"]["failed"], 4);
    assert_eq!(r["summary"]["unverified"], 2);
    assert_eq!(r["views"][0]["reading"]["blank"], true);
    let error = &r["views"][2]["reading"];
    assert_eq!(error["pageErrors"], 1);
    assert!(
        error["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["rule"] == "label")
    );
    assert_eq!(r["views"][4]["reading"]["blockedRequests"], 1);
}
