use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::{TempDir, tempdir};

fn project() -> TempDir {
    let dir = tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audit-browser");
    for name in [
        "index.html",
        "style.css",
        "price.mjs",
        "checkout.mjs",
        "alchemi.audit.json",
    ] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    dir
}

fn audit(root: &Path, live: bool, code: i32) -> Value {
    let output = report(root, live, code, "json");
    if output.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&output).unwrap()
}

fn report(root: &Path, live: bool, code: i32, format: &str) -> Vec<u8> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alchemi"));
    cmd.arg("audit").arg(root).args(["--format", format]);
    if live {
        cmd.arg("--sandbox-image")
            .arg(std::env::var("ALCHEMI_BROWSER_IMAGE").unwrap())
            .arg("--docker-socket")
            .arg(std::env::var("ALCHEMI_DOCKER_SOCKET").unwrap());
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    out.stdout
}

fn contract(root: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(root.join("alchemi.audit.json")).unwrap()).unwrap()
}
fn save(root: &Path, contract: &Value) {
    fs::write(root.join("alchemi.audit.json"), contract.to_string()).unwrap();
}

#[test]
fn static_journeys_are_unverified_and_include_layout_in_snapshot() {
    let dir = project();
    let root = dir.path();
    let first = audit(root, false, 2);
    assert_eq!(first["summary"]["browserAssets"], 4);
    assert_eq!(
        first["requirements"][0]["journeys"][0]["status"],
        "unverified"
    );
    assert_eq!(
        first["requirements"][0]["journeys"][1]["viewport"],
        "mobile"
    );
    fs::write(root.join("style.css"), "main{}").unwrap();
    assert_ne!(audit(root, false, 2)["snapshotId"], first["snapshotId"]);
}

#[test]
fn contracts_reject_navigation_scripts_unknown_actions_and_empty_evidence() {
    let dir = project();
    let root = dir.path();
    let original = contract(root);
    for (field, bad) in [
        ("page", json!("../index.html")),
        ("page", json!("https://example.invalid/")),
        ("viewport", json!("auto")),
        ("expect", json!([])),
        ("steps", json!([{"action":"evaluate","code":"1"}])),
        ("steps", json!([{"action":"press","key":"Alt+F4"}])),
        ("expect", json!([{"id":"*","text":"yes"}])),
        ("maxLoadMs", json!(0)),
    ] {
        let mut data = original.clone();
        data["requirements"][0]["journeys"][0][field] = bad;
        save(root, &data);
        assert!(audit(root, false, 2).is_null());
    }
}

fn fix(root: &Path, name: &str, old: &str, new: &str) {
    let file = root.join(name);
    fs::write(&file, fs::read_to_string(&file).unwrap().replace(old, new)).unwrap();
}

#[test]
#[ignore = "runs real desktop and mobile Chromium in Docker"]
fn green_function_still_requires_correct_visible_result_and_mobile_layout() {
    let dir = project();
    let root = dir.path();
    let broken = audit(root, true, 1);
    let req = &broken["requirements"][0];
    assert_eq!(req["cases"][0]["status"], "passed");
    assert_eq!(req["journeys"][0]["status"], "failed");
    assert_eq!(req["journeys"][0]["mismatches"], json!(["amount"]));
    assert_eq!(
        req["journeys"][0]["loadedAssets"],
        json!(["checkout.mjs", "index.html", "price.mjs", "style.css"])
    );
    assert_eq!(req["journeys"][0]["overflowPx"], 0);
    assert!(req["journeys"][1]["overflowPx"].as_u64().unwrap() >= 130);
    fix(
        root,
        "checkout.mjs",
        "quantity.defaultValue",
        "quantity.value",
    );
    let narrow = audit(root, true, 1);
    assert_eq!(narrow["requirements"][0]["journeys"][0]["status"], "passed");
    assert_eq!(narrow["requirements"][0]["journeys"][1]["status"], "failed");
    fix(root, "style.css", "width: 520px", "width: min(520px, 90%)");
    let clean = audit(root, true, 0);
    assert_eq!(clean["verdict"], "passed");
    assert_ne!(clean["snapshotId"], narrow["snapshotId"]);
    assert!(clean["requirements"][0]["journeys"][0]["loadMs"].is_number());
}

fn one_page(root: &Path, html: &str, steps: Value) {
    fs::write(root.join("index.html"),format!(r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Counter</title></head><body><main><h1>Counter</h1>{html}</main></body></html>"#)).unwrap();
    save(
        root,
        &json!({"version":1,"requirements":[{"id":"R1","title":"A visible result","journeys":[{
            "page":"index.html","viewport":"desktop","steps":steps,"expect":[{"id":"amount","text":"PRIVATE_EXPECTATION"}]
        }]}]}),
    );
}

#[test]
#[ignore = "runs real browser failure and privacy checks"]
fn hidden_outputs_accessibility_errors_load_budgets_and_exceptions_fail() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    one_page(
        root,
        r#"
        <button></button>
        <div id="amount" style="opacity:0">PRIVATE_EXPECTATION</div>
        <script>throw new Error("PRIVATE_MESSAGE")</script>"#,
        json!([]),
    );
    let mut spec = contract(root);
    spec["requirements"][0]["journeys"][0]["maxLoadMs"] = json!(1);
    save(root, &spec);
    let data = audit(root, true, 1);
    let rules = data["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["rule"].as_str().unwrap())
        .collect::<Vec<_>>();
    for rule in [
        "browser.result",
        "axe.button-name",
        "browser.page-error",
        "budget.page-load",
    ] {
        assert!(rules.contains(&rule), "{rules:?}");
    }
    assert!(!data.to_string().contains("PRIVATE_"));
}

#[test]
#[ignore = "runs real browser request interception and actionability checks"]
fn unavailable_assets_and_external_requests_never_pass_or_expose_data() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".env"), "PRIVATE_ENV").unwrap();
    one_page(
        root,
        r#"
        <div id="amount">PRIVATE_EXPECTATION</div>
        <script>
        for (const url of ["/alchemi.audit.json","/.env","https://example.invalid/PRIVATE_URL"]) {
            fetch(url).then(()=>document.getElementById("amount").innerText="exposed").catch(()=>{});
        }
        </script>"#,
        json!([]),
    );
    let report = audit(root, true, 2);
    let journey = &report["requirements"][0]["journeys"][0];
    assert_eq!(journey["blockedRequests"], 3);
    assert_eq!(journey["status"], "unverified");
    assert_eq!(journey["mismatches"], json!([]));
    assert!(!report.to_string().contains("PRIVATE_"));
    one_page(
        root,
        r#"<button id="submit" disabled>Order</button><div id="amount">PRIVATE_EXPECTATION</div>"#,
        json!([{"action":"click","id":"submit"}]),
    );
    let blocked = audit(root, true, 1);
    assert_eq!(blocked["issues"][0]["rule"], "browser.interaction");
}

#[test]
#[ignore = "runs real Chromium against a local linked page and binary asset"]
fn local_navigation_binary_assets_and_wait_for_work_in_an_offline_snapshot() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    one_page(
        root,
        r#"<a id="open" href="next.html">Next page</a>"#,
        json!([
            {"action":"click","id":"open"},{"action":"waitFor","id":"amount"}
        ]),
    );
    fs::write(root.join("next.html"),r#"<!doctype html><html lang="en"><head><title>Page two</title></head>
        <body><main><h1>Page two</h1><img alt="" src="dot.gif">
        <script>document.querySelector("img").onload = () => setTimeout(() => {
        const node = document.createElement("p"); node.id="amount"; node.textContent="PRIVATE_EXPECTATION";
        document.querySelector("main").append(node); }, 100)</script></main></body></html>"#).unwrap();
    fs::write(
        root.join("dot.gif"),
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;",
    )
    .unwrap();
    let data = audit(root, true, 0);
    assert_eq!(data["requirements"][0]["journeys"][0]["completedSteps"], 2);
    assert!(!data.to_string().contains("PRIVATE_"));
}

#[test]
#[ignore = "runs real browser paint and layout budgets"]
fn late_content_changes_are_measured_before_accessibility_analysis() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    one_page(
        root,
        r#"
        <div id="amount">PRIVATE_EXPECTATION</div>
        <script>
        setTimeout(() => {
            document.querySelector("main").style.marginTop="240px";
            document.getElementById("amount").insertAdjacentHTML("afterend", "<p id='ready'>Ready</p>");
        }, 400);
        </script>"#,
        json!([{"action":"waitFor","id":"ready"}]),
    );
    let mut spec = contract(root);
    let journey = &mut spec["requirements"][0]["journeys"][0];
    journey["maxLayoutShift"] = json!(0);
    journey["maxLcpMs"] = json!(1);
    save(root, &spec);
    let data = audit(root, true, 1);
    let result = &data["requirements"][0]["journeys"][0];
    assert!(result["layoutShift"].as_f64().unwrap() > 0.0);
    assert!(result["lcpMs"].as_u64().unwrap() > 1);
    assert_eq!(result["status"], "failed");
    for rule in ["budget.lcp", "budget.layout-shift"] {
        assert!(
            data["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["rule"] == rule)
        );
    }
}

#[test]
#[ignore = "checks Alchemi's own report in isolated Chromium"]
fn audit_viewer_renders_with_its_content_security_policy() {
    let source = project();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(source.path())
        .args(["--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"VIEWER","title":"Filter requirements by status","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"show-failed"}],
             "expect":[{"id":"project","text":source.path().file_name().unwrap().to_str().unwrap()},
                       {"id":"results-0","text":"Requirements (0)"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"show-failed"},{"action":"click","id":"show-failed"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    let journeys = result["requirements"][0]["journeys"].as_array().unwrap();
    assert_eq!(result["summary"]["browserAssets"], 1);
    assert_eq!(journeys.len(), 2);
    for journey in journeys {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks the imported review filter in isolated Chromium"]
fn audit_viewer_filters_by_source_and_keeps_integrity_visible() {
    let source = tempdir().unwrap();
    let dir = tempdir().unwrap();
    fs::write(
        source.path().join("sum.ts"),
        include_str!("../../../fixtures/math/sum.ts"),
    )
    .unwrap();
    let scan = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("scan")
        .arg(source.path())
        .args(["--format", "sarif", "--include-source-hashes"])
        .output()
        .unwrap();
    assert_eq!(scan.status.code(), Some(1));
    let report = source.path().join("scan.sarif");
    // A long producer name must not expand the mobile toolbar's grid track.
    let mut synthetic: Value = serde_json::from_slice(&scan.stdout).unwrap();
    synthetic["runs"][0]["tool"]["driver"]["name"] = json!("Alchemi.".repeat(10));
    fs::write(&report, synthetic.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(source.path())
        .arg("--sarif-report")
        .arg(&report)
        .args(["--sarif-integrity", "web", "--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"SOURCE","title":"Review by source","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"section-1"},{"action":"click","id":"status"},
               {"action":"press","key":"ArrowDown"},{"action":"press","key":"ArrowDown"},
               {"action":"press","key":"ArrowDown"},{"action":"press","key":"ArrowDown"},
               {"action":"press","key":"ArrowDown"},{"action":"press","key":"Enter"}],
             "expect":[{"id":"results-1","text":"Findings (1)"},{"id":"integrity","text":"SHA-256 matched"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"section-1"},{"action":"fill","id":"query","value":"SARIF · Alchemi"}],
             "expect":[{"id":"results-1","text":"Findings (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks the invariant navigator in isolated Chromium"]
fn audit_viewer_can_inspect_variations_without_showing_private_examples() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/distinct-node");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(source)
        .args(["--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"ORDERS","title":"Navigate equivalent examples","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"inspect-VISITORS-2"}],
             "expect":[{"id":"order-VISITORS-2","text":"Reorder argument 1 · From #1 · Positions 1, 3, 2"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"inspect-VISITORS-5"}],
             "expect":[{"id":"order-VISITORS-5","text":"Repeat one entry in argument 1 · From #1 · Positions 1, 2, 3, 3"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks promise coverage in isolated Chromium"]
fn promise_gap_filter_clears_search_and_excludes_static_examples() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/documented-pricing");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(&source)
        .arg("--examples")
        .arg(source.join("promises.md"))
        .args(["--promises", "--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"GAPS","title":"Review missing examples","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"section-1"},{"action":"fill","id":"query","value":"no matches"},
                 {"action":"click","id":"review-promises"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"review-promises"},{"action":"click","id":"review-promises"}],
             "expect":[{"id":"results-0","text":"Requirements (3)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks rejection evidence in isolated Chromium"]
fn rejection_filter_distinguishes_unexecuted_cases_from_real_errors() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/seats-node");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(source)
        .args(["--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"ERRORS","title":"Review invalid inputs","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"status"},{"action":"press","key":"ArrowDown"},
                 {"action":"press","key":"ArrowDown"},{"action":"press","key":"ArrowDown"},
                 {"action":"press","key":"ArrowDown"},{"action":"press","key":"Enter"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"},{"id":"observed-MINIMUM-2","text":"Not run"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"fill","id":"query","value":"RangeError"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"},{"id":"observed-MINIMUM-1","text":"Not run"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "reviews offline dependency evidence in isolated Chromium"]
fn dependency_review_resets_filters_and_searches_introducing_packages() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(fixtures.join("dependency-demo"))
        .arg("--snyk-report")
        .arg(fixtures.join("reports/snyk-npm.json"))
        .args(["--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_"));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"DEPENDENCIES","title":"Review npm evidence","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"fill","id":"query","value":"no matches"},{"action":"click","id":"review-dependencies"}],
             "expect":[{"id":"results-1","text":"Findings (2)"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"review-dependencies"},{"action":"fill","id":"query","value":"@demo/printer"}],
             "expect":[{"id":"results-1","text":"Findings (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks OpenAPI operation evidence in isolated Chromium"]
fn operation_filters_distinguish_missing_examples_from_static_checks() {
    let dir = tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut doc: Value =
        serde_json::from_slice(&fs::read(fixtures.join("reports/shipping.openapi.json")).unwrap())
            .unwrap();
    doc["paths"]["/PRIVATE_NEW"] =
        json!({"get":{"responses":{"200":{"description":"No example"}}}});
    let input = dir.path().join("input.json");
    fs::write(&input, doc.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(fixtures.join("shipping-node"))
        .arg("--openapi")
        .arg(&input)
        .args(["--handler", "src/quote.mjs:handler", "--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_"));
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"OPENAPI","title":"Review documented HTTP examples","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"section-1"},{"action":"fill","id":"query","value":"no matches"},
                 {"action":"click","id":"review-omissions"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"},{"id":"gap-OAS-1-GET","text":"Provide a JSON example per response, a single JSON schema response or a bodyless status."}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"review-openapi"},{"action":"fill","id":"query","value":"POST"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "checks schema controls and redacted positions in isolated Chromium"]
fn response_schema_checks_can_be_found_without_exposing_payloads() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(fixtures.join("shipping-node"))
        .arg("--openapi")
        .arg(fixtures.join("reports/shipping-schema.openapi.json"))
        .args(["--handler", "src/quote.mjs:handler", "--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"SCHEMA","title":"Review documented responses","journeys":[
            {"page":"index.html","viewport":"mobile",
             "steps":[{"action":"click","id":"review-openapi"},{"action":"fill","id":"query","value":"schemaCheck"}],
             "expect":[{"id":"results-0","text":"Requirements (2)"}]},
            {"page":"index.html","viewport":"desktop",
             "steps":[{"action":"click","id":"review-openapi"},{"action":"fill","id":"query","value":"POST"}],
             "expect":[{"id":"results-0","text":"Requirements (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
        assert_eq!(journey["blockedRequests"], 0);
    }
}

#[test]
#[ignore = "exercises the report navigation and keyboard in isolated Chromium"]
fn audit_navigation_recovers_checks_across_tabs_and_closes_the_mobile_menu() {
    let source = project();
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .arg("audit")
        .arg(source.path())
        .args(["--format", "html"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("index.html"), output.stdout).unwrap();
    save(
        dir.path(),
        &json!({"version":1,"requirements":[{"id":"NAV","title":"Navigate the report","journeys":[
            {"page":"index.html","viewport":"mobile",
            "steps":[{"action":"click","id":"section-1"},{"action":"click","id":"menu"},
              {"action":"press","key":"Escape"},{"action":"press","key":"Enter"},
              {"action":"click","role":"link","name":"Project checks"}],
            "expect":[{"id":"project-checks","text":"Project checks"},{"id":"results-0","text":"Requirements (1)"}]},
            {"page":"index.html","viewport":"desktop",
            "steps":[{"action":"click","id":"section-2"},{"action":"click","role":"link","name":"Project checks"},
              {"action":"click","role":"link","name":"Summary"}],
            "expect":[{"id":"results-0","text":"Requirements (1)"}]}
        ]}]}),
    );
    let result = audit(dir.path(), true, 0);
    for journey in result["requirements"][0]["journeys"].as_array().unwrap() {
        assert_eq!(journey["blockedRequests"], 0);
        assert_eq!(journey["accessibility"], json!([]));
        assert_eq!(journey["overflowPx"], 0);
    }
}

fn performance_project() -> TempDir {
    let dir = tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/browser-performance");
    for name in [
        "index.html",
        "fixed.html",
        "stock.css",
        "alchemi.audit.json",
    ] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    dir
}

#[test]
fn performance_limits_bind_to_the_snapshot_and_require_real_samples() {
    let dir = performance_project();
    let text = String::from_utf8(report(dir.path(), false, 2, "text")).unwrap();
    assert!(text.contains("Layout passes  no sample  (limit 18)"));
    let root = dir.path();
    let original = audit(root, false, 2);
    let journey = &original["requirements"][0]["journeys"][0];
    assert_eq!(journey["performance"]["limits"]["maxLayoutCount"], 18);
    assert!(journey["performance"]["sample"].is_null());
    assert_eq!(journey["status"], "unverified");
    let mut spec = contract(root);
    spec["requirements"][0]["journeys"][0]["performance"]["maxLayoutCount"] = json!(20);
    save(root, &spec);
    assert_ne!(audit(root, false, 2)["snapshotId"], original["snapshotId"]);
    for bad in [
        json!({}),
        json!({"maxBytes":5}),
        json!({"maxScriptMs":-1}),
        json!({"maxLayoutCount":3.5}),
        json!({"maxInteractionMs":10001}),
    ] {
        spec["requirements"][0]["journeys"][0]["performance"] = bad;
        save(root, &spec);
        assert!(audit(root, false, 2).is_null());
    }
    spec["requirements"][0]["journeys"][0]["performance"] = json!({"maxInteractionMs":250});
    spec["requirements"][0]["journeys"][0]["steps"] = json!([]);
    save(root, &spec);
    assert!(audit(root, false, 2).is_null());
}

#[test]
#[ignore = "renders a live audit inside isolated mobile Chromium"]
fn budget_alone_fails_and_viewer_shows_each_limit() {
    let source = performance_project();
    let mut spec = contract(source.path());
    let journey = &mut spec["requirements"][0]["journeys"][0];
    journey["page"] = json!("fixed.html");
    journey["performance"] = json!({"maxAssetBytes": 1, "maxBlockingResources": 0});
    save(source.path(), &spec);
    let html = report(source.path(), true, 1, "html");
    let viewer = tempdir().unwrap();
    fs::write(viewer.path().join("index.html"), html).unwrap();
    save(
        viewer.path(),
        &json!({"version":1,"requirements":[{"id":"VIEWER","title":"Read budgets","journeys":[{
            "page":"index.html","viewport":"mobile","steps":[],
            "expect":[{"id":"budget-REFRESH-1-assets","text":"Over limit"},
                      {"id":"budget-REFRESH-1-blocking","text":"Within limit"}]
        }]}]}),
    );
    let result = audit(viewer.path(), true, 0);
    let journey = &result["requirements"][0]["journeys"][0];
    assert_eq!(journey["overflowPx"], 0);
    assert_eq!(journey["accessibility"], json!([]));
}

#[test]
#[ignore = "uses the pinned browser image"]
fn performance_budgets_expose_costly_layout_and_an_unnamed_control() {
    let dir = performance_project();
    let root = dir.path();
    let mut spec = contract(root);
    spec["requirements"][0]["journeys"][0]["performance"]["maxInteractionMs"] = json!(50);
    save(root, &spec);
    let report = audit(root, true, 1);
    let result = &report["requirements"][0]["journeys"][0];
    assert_eq!(result["mismatches"], json!([]));
    let sample = &result["performance"]["sample"];
    assert_eq!(
        sample["assetBytes"],
        fs::metadata(root.join("index.html")).unwrap().len()
            + fs::metadata(root.join("stock.css")).unwrap().len()
    );
    assert!(sample["layoutCount"].as_u64().unwrap() >= 80);
    assert!(sample["layoutMs"].is_number());
    assert!(sample["scriptMs"].as_u64().unwrap() >= 150);
    assert_eq!(sample["blockingResources"], 1);
    for rule in [
        "axe.button-name",
        "budget.layout-count",
        "budget.script-ms",
        "budget.blocking-resources",
        "budget.asset-bytes",
        "budget.interaction-ms",
    ] {
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["rule"] == rule),
            "{rule} {result}"
        );
    }
    let j = &mut spec["requirements"][0]["journeys"][0];
    j["performance"]
        .as_object_mut()
        .unwrap()
        .remove("maxInteractionMs");
    j["page"] = json!("fixed.html");
    save(root, &spec);
    let fixed = audit(root, true, 0);
    let j = &fixed["requirements"][0]["journeys"][0];
    assert_eq!(j["status"], "passed");
    assert_eq!(j["accessibility"], json!([]));
    assert_eq!(j["performance"]["sample"]["blockingResources"], 0);
    assert_eq!(
        j["performance"]["sample"]["assetBytes"],
        fs::metadata(root.join("fixed.html")).unwrap().len()
    );
}
