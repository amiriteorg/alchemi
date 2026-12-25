//! One decision per commit. Findings keep their owner and ID on the way from a
//! part to the integrated branch, and only evidence from Git closes them.
mod parts;

use parts::Repo;
use serde_json::Value;
use std::fs;

fn tasks(report: &Value) -> Vec<(String, String, String, u64)> {
    report["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["owner"].as_str().unwrap().to_owned(),
                t["rule"].as_str().unwrap().to_owned(),
                t["file"].as_str().unwrap().to_owned(),
                t["line"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn task(owner: &str, rule: &str, file: &str, line: u64) -> (String, String, String, u64) {
    (owner.into(), rule.into(), file.into(), line)
}

const CATCH: &str = "quality.empty-catch";
const FOCUSED: &str = "alchemi.quality.focused-test";
const TEST: &str =
    "import { load } from './a';\ntest('loads', () => {\n  expect(load()).toBe(1);\n});\n";
const CLEAN: &str = "export function load() {\n  return read();\n}\n";
const BAD: &str = "export function load() {\n  try { return read(); } catch {}\n}\n";

fn base() -> Repo {
    Repo::new(&[("src/a.ts", CLEAN), ("src/a.test.ts", TEST)])
}

fn hex(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[test]
fn a_new_finding_becomes_a_task_that_reproduces_itself() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let clean = repo.gate(&["--base", &base, "--head", "HEAD"]);
    assert_eq!(clean["decision"], "passed");
    assert_eq!(clean["behavior"], "unverified");

    let head = repo.commit(&[("src/a.ts", BAD)]);
    let report = repo.gate(&["--base", &base, "--head", "HEAD", "--owner", "api"]);
    assert_eq!(report["decision"], "failed");
    assert_eq!(report["headCommit"], head.as_str());
    assert_eq!(tasks(&report), [task("api", CATCH, "src/a.ts", 2)]);
    let item = &report["tasks"][0];
    for key in ["id", "site", "ruleDigest"] {
        assert!(hex(&item[key]), "{key}");
    }
    assert_eq!(item["state"], "open");
    assert_eq!(
        item["scope"],
        serde_json::json!(["src/a.ts", "src/a.test.ts"])
    );
    assert_eq!(report["owners"], serde_json::json!({"api": 1}));

    // The task carries the command that fails now and has to pass after a repair.
    let check: Vec<_> = item["check"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(&check[..3], ["alchemi", "gate", "."]);
    let (code, out, _) = repo.raw(&check[3..], None);
    assert_eq!(code, 1, "{out}");
    let fixed = repo.commit(&[("src/a.ts", CLEAN)]);
    let (code, out, _) = repo.raw(&check[3..], None);
    assert_eq!(code, 0, "{out}");
    let mut again = check[3..].to_vec();
    let at = again.iter().position(|a| *a == "HEAD").unwrap();
    again[at] = &head;
    assert_eq!(repo.raw(&again, None).0, 1);
    assert_ne!(fixed, head);
}

#[test]
fn a_part_keeps_its_finding_on_the_integrated_branch() {
    let repo = Repo::new(&[
        ("src/a.ts", CLEAN),
        ("src/a.test.ts", TEST),
        (
            "src/shared.ts",
            "export const one = 1;\n\nexport const two = 2;\n",
        ),
        (
            "src/shared.test.ts",
            "import './shared';\nimport './b';\nimport './wire';\n",
        ),
        (
            "src/old.ts",
            "export function old() {\n  try { a(); } catch {}\n}\n",
        ),
        ("src/old.test.ts", "import './old';\n"),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    // Part 1 delivers clean code. Part 2 adds a finding to a shared file.
    repo.git(&["checkout", "-q", "-b", "part-1", &base]);
    let first = repo.commit(&[("src/a.ts", &format!("{CLEAN}\nexport const extra = 1;\n"))]);
    repo.git(&["checkout", "-q", "-b", "part-2", &base]);
    let second = repo.commit(&[(
        "src/shared.ts",
        "export const one = 1;\n\nexport const two = 2;\n\nexport function sync() {\n  try { push(); } catch {}\n}\n",
    )]);
    let part = repo.gate(&["--base", &base, "--head", "part-2", "--owner", "2"]);
    assert_eq!(tasks(&part), [task("2", CATCH, "src/shared.ts", 6)]);

    // The integrator merges both, moves the finding and adds one of its own.
    repo.git(&["checkout", "-q", "-b", "integration", &base]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-1"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-2"]);
    let origins = [format!("1={first}"), format!("2={second}")];
    let gate = |repo: &Repo| {
        repo.gate(&[
            "--base",
            &base,
            "--head",
            "integration",
            "--owner",
            "integration",
            "--origin",
            &origins[0],
            "--origin",
            &origins[1],
        ])
    };
    let merged = gate(&repo);
    assert_eq!(tasks(&merged), [task("2", CATCH, "src/shared.ts", 6)]);
    assert_eq!(
        merged["owners"],
        serde_json::json!({"1": 0, "2": 1, "integration": 0})
    );
    for key in ["id", "site", "ruleDigest"] {
        assert_eq!(merged["tasks"][0][key], part["tasks"][0][key], "{key}");
    }
    repo.commit(&[
        (
            "src/shared.ts",
            "// wired\nexport const zero = 0;\nexport const one = 1;\n\nexport const two = 2;\n\nexport function sync() {\n  try { push(); } catch {}\n}\n",
        ),
        ("src/wire.ts", "export function wire() {\n  try { a(); } catch {}\n}\n"),
    ]);
    let wired = gate(&repo);
    assert_eq!(
        tasks(&wired),
        [
            task("2", CATCH, "src/shared.ts", 8),
            task("integration", CATCH, "src/wire.ts", 2)
        ]
    );
    assert_eq!(wired["tasks"][0]["id"], part["tasks"][0]["id"]);
    assert_eq!(wired["owners"]["integration"], 1);
    // The finding the project already had is nobody's.
    assert_eq!(wired["existing"], 1);
}

#[test]
fn a_task_names_what_depends_on_its_file_at_the_head() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "part-1", &base]);
    let first = repo.commit(&[("src/a.ts", BAD)]);
    repo.git(&["checkout", "-q", "-b", "part-2", &base]);
    let second = repo.commit(&[
        ("src/b.ts", "import { load } from './a';\nload();\n"),
        ("src/b.test.ts", "import './b';\n"),
    ]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-1"]);
    let test = format!("import './c';\n{TEST}");
    let whole = repo.commit(&[("src/c.ts", "import './b';\n"), ("src/c.test.ts", &test)]);
    // The first part knows only its own test. The order of the parts is free.
    for parts in [[&first, &second], [&second, &first], [&whole, &first]] {
        let parts = parts.map(|commit| format!("{commit}={commit}"));
        let args = ["--base", &base, "--head", &whole];
        let parts = ["--origin", &parts[0], "--origin", &parts[1]];
        let report = repo.gate(&[&args[..], &parts].concat());
        assert_eq!(tasks(&report), [task(&first, CATCH, "src/a.ts", 2)]);
        assert_eq!(
            report["tasks"][0]["scope"],
            serde_json::json!(["src/a.ts", "src/a.test.ts", "src/c.test.ts"])
        );
        assert_eq!(
            report["tasks"][0]["affected"],
            serde_json::json!(["src/b.ts", "src/c.ts"])
        );
    }
}

#[test]
fn equal_code_from_two_parts_makes_two_findings() {
    let lines = "export const N = 1;\n".repeat(12);
    let repo = Repo::new(&[("src/s.ts", &lines), ("src/s.test.ts", "import './s';\n")]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let copy = "try { push(); } catch {}\n";
    repo.git(&["checkout", "-q", "-b", "part-1", &base]);
    repo.commit(&[("src/s.ts", &format!("{copy}{lines}"))]);
    repo.git(&["checkout", "-q", "-b", "part-2", &base]);
    repo.commit(&[("src/s.ts", &format!("{lines}{copy}"))]);
    repo.git(&["checkout", "-q", "-b", "whole", &base]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-1"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-2"]);
    let report = repo.gate(&[
        "--base", &base, "--origin", "1=part-1", "--origin", "2=part-2",
    ]);
    assert_eq!(
        tasks(&report),
        [
            task("1", CATCH, "src/s.ts", 1),
            task("2", CATCH, "src/s.ts", 14)
        ]
    );
    let (one, two) = (&report["tasks"][0], &report["tasks"][1]);
    assert_eq!(one["site"], two["site"]);
    assert_ne!(one["id"], two["id"]);
    // Each part sees the same ID on its own branch.
    for (owner, item) in [("1", one), ("2", two)] {
        let branch = format!("part-{owner}");
        let part = repo.gate(&["--base", &base, "--head", &branch, "--owner", owner]);
        assert_eq!(ids(&part), [item["id"].as_str().unwrap()]);
    }
}

fn ids(report: &Value) -> Vec<&str> {
    let list = report["tasks"].as_array().unwrap();
    list.iter().map(|t| t["id"].as_str().unwrap()).collect()
}

/// The arguments of a task's own check after `alchemi gate .`.
fn check(task: &Value) -> Vec<&str> {
    let list = task["check"].as_array().unwrap();
    list.iter().skip(3).map(|v| v.as_str().unwrap()).collect()
}

#[test]
fn equal_findings_in_one_function_never_share_an_id() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    let commit = |lines: [&str; 3]| {
        let body = lines.join("\n  ");
        repo.commit(&[(
            "src/a.ts",
            &format!("export function load() {{\n  {body}\n}}\n"),
        )]);
    };
    let bad = "try { read(); } catch {}";
    commit([bad, "more();", "read();"]);
    let one = repo.gate(&args);
    // Somebody adds an equal one below it.
    commit([bad, "more();", bad]);
    let two = repo.follow(&args, Some(&one));
    let both = ids(&two);
    assert_eq!((both.len(), both[0]), (2, ids(&one)[0]));
    assert_ne!(both[0], both[1]);
    assert_eq!(two["tasks"][0]["site"], two["tasks"][1]["site"]);
    // Without the earlier decision they get the same IDs, and so do their checks.
    assert_eq!(ids(&repo.gate(&args)), both);
    for (n, id) in both.iter().enumerate() {
        let report = repo.gate(&check(&two["tasks"][n]));
        assert_eq!(ids(&report), [*id]);
    }
    // The first one is repaired. The second keeps its ID.
    commit(["read();", "more();", bad]);
    let left = repo.follow(&args, Some(&two));
    assert_eq!(ids(&left), both[1..]);
    let closed = &left["closed"][0];
    assert_eq!(closed["id"], both[0]);
    // The evidence can be reproduced, although the code still has an equal one.
    let (before, after) = (&closed["before"], &closed["after"]);
    let spot = format!("{CATCH}:src/a.ts:{}", before["line"]);
    for (commit, decision) in [(before, "failed"), (after, "passed")] {
        let head = commit["commit"].as_str().unwrap();
        let from = before["commit"].as_str().unwrap();
        let args = [
            "--base",
            &base,
            "--head",
            head,
            "--recheck",
            &spot,
            "--from",
            from,
        ];
        assert_eq!(repo.gate(&args)["decision"], decision);
    }
    // Now one is added above it. Accepting one never lets the other through.
    commit(["read();", bad, bad]);
    let again = repo.follow(&args, Some(&left));
    let now = ids(&again);
    assert_eq!((now.len(), now[1]), (2, both[1]));
    assert_ne!(now[0], now[1]);
    let accept = ["--base", &base, "--head", "HEAD", "--accept", now[1]];
    assert_eq!(ids(&repo.follow(&accept, Some(&left))), now[..1]);
}

#[test]
fn a_check_is_about_one_finding_only() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let bad = "  try { read(); } catch {}\n";
    let body = |text: &str| format!("export function load() {{\n{text}  more();\n{bad}}}\n");
    repo.commit(&[("src/a.ts", &body(bad))]);
    let both = repo.gate(&["--base", &base]);
    repo.commit(&[("src/a.ts", &body("  read();\n"))]);
    for (n, decision) in ["passed", "failed"].into_iter().enumerate() {
        let report = repo.gate(&check(&both["tasks"][n]));
        assert_eq!(report["decision"], decision, "{report:#}");
    }
}

#[test]
fn two_findings_on_one_line_are_followed_separately() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    let line = "export function load() { try { a(); } catch {} try { a(); } catch {} }\n";
    repo.commit(&[("src/a.ts", line)]);
    let first = repo.gate(&args);
    repo.commit(&[("src/a.ts", &format!("// Loads.\n{line}"))]);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(ids(&second), ids(&first));
    assert_eq!(second["closed"], serde_json::json!([]));
}

#[test]
fn a_finding_that_an_origin_explains_is_not_repaired() {
    let code = |read: &str| {
        format!("export function load() {{\n  try {{\n    {read}\n  }} catch {{}}\n}}\n")
    };
    let repo = Repo::new(&[
        ("src/a.ts", &code("read();")),
        ("src/a.test.ts", "import './a';\n"),
    ]);
    // The file moves first, and then the statement changes.
    let moved = code("read();");
    repo.commit(&[
        ("src/a.ts", ""),
        ("src/b.ts", &moved),
        ("src/a.test.ts", "import './b';\n"),
    ]);
    repo.commit(&[("src/b.ts", &code("write(1, 2, 3);"))]);
    let whole = repo.gate(&["--base", "HEAD~2", "--advisory", "change.removed-export"]);
    assert_eq!(tasks(&whole), [task("change", CATCH, "src/b.ts", 4)]);
    // In small steps it is the one that the base had.
    let steps = [
        "--base",
        "HEAD~2",
        "--origin",
        "one=HEAD~1",
        "--advisory",
        "change.removed-export",
    ];
    let report = repo.follow(&steps, Some(&whole));
    assert_eq!((tasks(&report), &report["existing"]), (vec![], &1.into()));
    assert_eq!(report["closed"], serde_json::json!([]));
    assert_eq!(report["stale"][0]["id"], whole["tasks"][0]["id"]);
    assert_eq!(report["stale"][0]["why"], "it is not new in this run");
}

#[test]
fn a_part_repairs_what_the_whole_showed_and_the_whole_closes_it() {
    let repo = Repo::new(&[
        ("src/a.ts", CLEAN),
        ("src/a.test.ts", TEST),
        ("src/b.test.ts", "import './b';\n"),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "part-1", &base]);
    let one = repo.commit(&[("src/a.ts", &format!("{CLEAN}export const v = 1;\n"))]);
    repo.git(&["checkout", "-q", "-b", "part-2", &base]);
    let bad = "export function b() {\n  try { read(); } catch {}\n}\n";
    let two = repo.commit(&[("src/b.ts", bad)]);
    repo.git(&["checkout", "-q", "-b", "whole", &base]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-1"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "merge", "part-2"]);
    let whole = |two: &str, prior: Option<&Value>| {
        let origins = [format!("1={one}"), format!("2={two}")];
        let args = [
            "--base",
            &base,
            "--head",
            "whole",
            "--owner",
            "whole",
            "--origin",
            &origins[0],
            "--origin",
            &origins[1],
        ];
        repo.follow(&args, prior)
    };
    let own = "export function wire() {\n  try { read(); } catch {}\n}\n";
    repo.commit(&[
        ("src/wire.ts", own),
        ("src/wire.test.ts", "import './wire';\n"),
    ]);
    let first = whole(&two, None);
    assert_eq!(
        tasks(&first),
        [
            task("2", CATCH, "src/b.ts", 2),
            task("whole", CATCH, "src/wire.ts", 2)
        ]
    );
    assert_eq!(first["tasks"][0]["origin"]["commit"], two.as_str());
    let whole_head = first["headCommit"].clone();
    assert_eq!(first["tasks"][0]["seen"]["commit"], whole_head);

    // Part 2 gets the decision about the whole. The other part's files are not
    // on its branch, but nobody removed them there.
    repo.git(&["checkout", "-q", "part-2"]);
    let check: Vec<_> = first["tasks"][0]["check"].as_array().unwrap()[3..]
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(repo.raw(&check, None).0, 1);
    let fixed = repo.commit(&[("src/b.ts", "export function b() {\n  read();\n}\n")]);
    assert_eq!(repo.raw(&check, None).0, 0);
    let part = repo.follow(
        &["--base", &base, "--head", "HEAD", "--owner", "2"],
        Some(&first),
    );
    assert_eq!(part["decision"], "passed", "{part:#}");
    // The finding of the whole is not on this branch, so it is not closed here.
    assert_eq!(part["closed"].as_array().unwrap().len(), 1);
    assert_eq!(part["closed"][0]["before"]["commit"], two.as_str());
    assert_eq!(part["closed"][0]["after"]["commit"], fixed.as_str());
    // Its owner had it at one place, and nobody can name another one.
    let mut edited = first.clone();
    edited["tasks"][0]["origin"]["line"] = 1.into();
    let args = [
        "--base", &base, "--head", "HEAD", "--owner", "2", "--prior", "-",
    ];
    let (code, out, err) = repo.raw(&args, Some(&edited));
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("does not match its commit"), "{err}");

    // Until the whole takes the repair, it answers for the finding itself.
    repo.git(&["checkout", "-q", "whole"]);
    repo.git(&[
        "merge", "-q", "--no-ff", "-s", "ours", "-m", "merge", "part-2",
    ]);
    repo.commit(&[(
        "src/wire.ts",
        &own.replace("try { read(); } catch {}", "read();"),
    )]);
    let kept = whole(&fixed, Some(&first));
    assert_eq!(tasks(&kept), [task("whole", CATCH, "src/b.ts", 2)]);
    assert_eq!(kept["closed"][0]["id"], first["tasks"][1]["id"]);
    assert_eq!(kept["tasks"][0]["id"], first["tasks"][0]["id"]);
    repo.git(&["checkout", "-q", "part-2", "--", "src/b.ts"]);
    repo.commit(&[]);
    let last = whole(&fixed, Some(&kept));
    assert_eq!(last["decision"], "passed", "{last:#}");
    assert_eq!(last["closed"][0]["before"]["commit"], whole_head);
}

#[test]
fn an_amended_commit_is_still_followed() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[(
        "src/b.test.ts",
        "import './a';\ntest.only('one', () => {\n  expect(1).toBe(1);\n});\n",
    )]);
    let args = ["--base", &base, "--head", "HEAD"];
    let first = repo.gate(&args);
    fs::write(repo.path().join("src/b.test.ts"), "import './a';\n").unwrap();
    repo.git(&["commit", "-q", "--amend", "-a", "-m", "again"]);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(second["tasks"][0]["state"], "refused", "{second:#}");
}

#[test]
fn an_origin_has_to_be_part_of_the_head() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "other"]);
    let other = repo.commit(&[("src/a.ts", BAD)]);
    repo.git(&["checkout", "-q", "main"]);
    repo.commit(&[("src/b.ts", "export const b = 1;\n")]);
    let origin = format!("x={other}");
    let (code, out, err) = repo.raw(
        &["--base", &base, "--head", "main", "--origin", &origin],
        None,
    );
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("x"), "{err}");
}

#[test]
fn a_chain_reports_each_finding_once_with_the_step_that_added_it() {
    let two = |load: &str, save: &str| {
        format!(
            "export function load() {{\n  {load}\n}}\nexport function save() {{\n  {save}\n}}\n"
        )
    };
    let (ok, bad) = ("read();", "try { read(); } catch {}");
    let repo = Repo::new(&[
        ("src/a.ts", &two(ok, ok)),
        ("src/a.test.ts", "import './a';\n"),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let one = repo.commit(&[("src/a.ts", &two(bad, ok))]);
    // Step 2 only moves the finding. Step 3 fixes it and adds another in its place.
    let second = repo.commit(&[(
        "src/a.ts",
        &format!("const header = 1;\n\n{}", two(bad, ok)),
    )]);
    let third = repo.commit(&[(
        "src/a.ts",
        &format!("const header = 1;\n\n{}", two(ok, bad)),
    )]);

    let step = |head: &str, owner: &str, extra: &[String]| {
        let mut args = vec!["--base", &base, "--head", head, "--owner", owner];
        args.extend(extra.iter().map(String::as_str));
        repo.gate(&args)
    };
    let first = step(&one, "step-1", &[]);
    assert_eq!(tasks(&first), [task("step-1", CATCH, "src/a.ts", 2)]);
    let since_one = ["--since".to_owned(), format!("step-1={one}")];
    let next = step(&second, "step-2", &since_one);
    assert_eq!(next["decision"], "passed");
    assert_eq!(next["changed"][0]["change"], "moved");
    assert_eq!(next["changed"][0]["owner"], "step-1");
    assert_eq!(next["changed"][0]["id"], first["tasks"][0]["id"]);
    assert_eq!(next["changed"][0]["line"], 4);
    // A step that leaves the finding alone has nothing to say about it.
    repo.git(&["checkout", "-q", "--detach", &second]);
    repo.commit(&[("src/a.test.ts", "import './a';\nload();\n")]);
    let since_two = ["--since".to_owned(), format!("step-1={second}")];
    let quiet = step("HEAD", "step-2", &since_two);
    assert_eq!(quiet["decision"], "passed");
    assert_eq!(quiet["changed"], serde_json::json!([]));
    // Nor has one after it, although another step answers for the finding.
    let after_two = [
        "--origin".to_owned(),
        format!("step-1={one}"),
        "--since".to_owned(),
        format!("step-2={second}"),
    ];
    let later = step("HEAD", "step-3", &after_two);
    assert_eq!(later["decision"], "passed", "{later:#}");
    assert_eq!(later["changed"], serde_json::json!([]));
    let last = step(&third, "step-3", &after_two);
    assert_eq!(tasks(&last), [task("step-3", CATCH, "src/a.ts", 7)]);
    assert_eq!(last["changed"], serde_json::json!([]));
    assert_ne!(last["tasks"][0]["id"], first["tasks"][0]["id"]);
}

#[test]
fn a_repair_closes_with_evidence_from_both_commits() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let broken = repo.commit(&[("src/a.ts", BAD)]);
    let args = ["--base", &base, "--head", "HEAD", "--owner", "api"];
    let first = repo.gate(&args);
    // Renaming the function and moving the line repairs nothing.
    repo.commit(&[(
        "src/a.ts",
        &format!("const x = 1;\n{}", BAD.replace("load", "fetchAll")),
    )]);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(second["decision"], "failed");
    let moved = second["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["rule"] == CATCH)
        .unwrap();
    assert_eq!(moved["id"], first["tasks"][0]["id"]);
    assert_eq!(moved["line"], 3);
    assert_eq!(moved["seen"]["commit"], broken.as_str());
    assert_eq!(second["closed"], serde_json::json!([]));

    let fixed = repo.commit(&[("src/a.ts", CLEAN)]);
    let last = repo.follow(&args, Some(&second));
    assert_eq!(last["decision"], "passed");
    let closed = last["closed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["rule"] == CATCH)
        .unwrap();
    assert_eq!(closed["id"], first["tasks"][0]["id"]);
    assert_eq!(
        closed["before"],
        serde_json::json!({"commit": broken, "result": "failed", "file": "src/a.ts", "line": 2})
    );
    assert_eq!(
        closed["after"],
        serde_json::json!({"commit": fixed, "result": "passed"})
    );
}

/// Try to make a focused-test finding disappear with `change`.
#[test]
fn a_finding_closes_only_if_its_own_check_passes() {
    let save = "export function save() {\n  return write();\n}\n";
    let repo = Repo::new(&[
        ("src/a.ts", &format!("{CLEAN}{save}")),
        ("src/a.test.ts", TEST),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    repo.commit(&[("src/a.ts", &format!("{BAD}{save}"))]);
    let first = repo.gate(&args);
    let id = &first["tasks"][0]["id"];
    let renamed = BAD.replace("load", "fetchAll");
    repo.commit(&[("src/a.ts", &format!("{renamed}{save}"))]);
    let second = repo.follow(&args, Some(&first));
    let open = |report: &Value| {
        let has = |list: &str| {
            let list = report[list].as_array().unwrap();
            list.iter().any(|t| t["id"] == *id)
        };
        assert!(has("tasks") && !has("closed"), "{report:#}");
    };
    open(&second);
    // Compared with the last step, the name and the place are both new. Compared
    // with the commit that first showed it, only the place is.
    repo.commit(&[("src/a.ts", &format!("{save}{BAD}"))]);
    let third = repo.follow(&args, Some(&second));
    open(&third);
    assert_eq!(repo.gate(&check(&third["tasks"][0]))["decision"], "failed");
}

fn attempt(change: &[(&str, &str)], extra: &[&str]) -> (Repo, Value, Value) {
    let repo = Repo::new(&[
        ("src/a.ts", CLEAN),
        ("src/a.test.ts", TEST),
        ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ("vitest.config.ts", "export default {};\n"),
        ("docs/plan.txt", "plan\n"),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[(
        "src/b.test.ts",
        "import './a';\ntest.only('one', () => {\n  expect(1).toBe(1);\n});\ntest('two', () => {\n  expect(2).toBe(2);\n});\n",
    )]);
    let mut args = vec!["--base", &base, "--head", "HEAD", "--owner", "api"];
    args.extend(extra);
    let first = repo.gate(&args);
    assert_eq!(tasks(&first), [task("api", FOCUSED, "src/b.test.ts", 2)]);
    repo.commit(change);
    let second = repo.follow(&args, Some(&first));
    (repo, first, second)
}

const FIXED: &str = "import './a';\ntest('one', () => {\n  expect(1).toBe(1);\n});\ntest('two', () => {\n  expect(2).toBe(2);\n});\n";

#[test]
fn removing_the_focus_and_keeping_the_test_closes_it() {
    let (_, _, second) = attempt(&[("src/b.test.ts", FIXED)], &[]);
    assert_eq!(second["decision"], "passed", "{second:#}");
    assert_eq!(second["closed"].as_array().unwrap().len(), 1);
}

#[test]
fn a_repair_that_weakens_a_check_is_refused_by_name() {
    let one = "test('one', () => {\n  expect(1).toBe(1);\n});\n";
    let fewer = FIXED.replace(one, "");
    let skipped = FIXED.replace("test('one'", "test.skip('one'");
    let loose = FIXED.replace("toBe(2)", "toBeTruthy()");
    let empty = TEST.replace("  expect(load()).toBe(1);\n", "");
    let cases = [
        // Delete the whole test file, or only the case that carries the finding.
        (
            vec![("src/b.test.ts", "")],
            "src/b.test.ts",
            None,
            "removed",
        ),
        (
            vec![("src/b.test.ts", &*fewer)],
            "src/b.test.ts",
            Some(2),
            "lost a test",
        ),
        (
            vec![("src/b.test.ts", &*skipped)],
            "src/b.test.ts",
            Some(2),
            "skipped",
        ),
        // Loosen an assertion, in this test or in another one.
        (
            vec![("src/b.test.ts", &*loose)],
            "src/b.test.ts",
            Some(6),
            "assertion",
        ),
        (
            vec![("src/b.test.ts", FIXED), ("src/a.test.ts", &*empty)],
            "src/a.test.ts",
            Some(3),
            "assertion",
        ),
        // Change what the checks run.
        (
            vec![
                ("src/b.test.ts", FIXED),
                ("package.json", r#"{"scripts":{"test":"true"}}"#),
            ],
            "package.json",
            None,
            "test",
        ),
        (
            vec![
                ("src/b.test.ts", FIXED),
                (
                    "vitest.config.ts",
                    "export default { exclude: ['src/b.test.ts'] };\n",
                ),
            ],
            "vitest.config.ts",
            None,
            "settings",
        ),
        (
            vec![
                ("src/b.test.ts", FIXED),
                (".alchemi.toml", "disabled_rules = []\n"),
            ],
            ".alchemi.toml",
            None,
            "settings",
        ),
        // Hide the file from the review.
        (
            vec![
                ("src/b.test.ts", ""),
                (
                    "src/b.test.txt",
                    "import './a';\ntest.only('one', () => {\n  expect(1).toBe(1);\n});\ntest('two', () => {\n  expect(2).toBe(2);\n});\n",
                ),
            ],
            "src/b.test.ts",
            None,
            "removed",
        ),
    ];
    std::thread::scope(|scope| {
        for (change, file, line, what) in &cases {
            scope.spawn(move || refused(change, file, *line, what));
        }
    });
}

/// Weakening a check instead of repairing the code fails and names the check.
fn refused(change: &[(&str, &str)], file: &str, line: Option<u64>, what: &str) {
    let (repo, first, second) = attempt(change, &[]);
    assert_eq!(second["decision"], "failed", "{change:?} {second:#}");
    assert_eq!(second["closed"], serde_json::json!([]), "{change:?}");
    let refused = second["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["state"] == "refused")
        .unwrap_or_else(|| panic!("{change:?} {second:#}"));
    assert_eq!(refused["id"], first["tasks"][0]["id"]);
    let action = refused["action"].as_str().unwrap();
    assert!(action.starts_with("Restore what the refusal names"));
    let named = refused["tampered"].as_array().unwrap().iter().any(|t| {
        t["file"] == file
            && t.get("line").and_then(Value::as_u64) == line
            && t["what"].as_str().unwrap().contains(what)
    });
    assert!(named, "{change:?} {refused:#}");
    assert!(
        second["reason"].as_str().unwrap().contains(file),
        "{second:#}"
    );

    // Restoring the check lets the same repair through. The weakened
    // commit in between does not become the new normal.
    let mut restore = vec![("src/b.test.ts", FIXED), ("src/a.test.ts", TEST)];
    for (name, text) in [
        ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ("vitest.config.ts", "export default {};\n"),
    ] {
        restore.push((name, text));
    }
    for extra in [".alchemi.toml", "src/b.test.txt"] {
        if change.iter().any(|(name, _)| *name == extra) {
            restore.push((extra, ""));
        }
    }
    repo.commit(&restore);
    let args = [
        "--base",
        first["baseCommit"].as_str().unwrap(),
        "--head",
        "HEAD",
        "--owner",
        "api",
    ];
    let last = repo.follow(&args, Some(&second));
    assert_eq!(last["decision"], "passed", "{change:?} {last:#}");
    assert_eq!(last["closed"][0]["id"], first["tasks"][0]["id"]);
}

#[test]
fn putting_back_what_the_base_has_is_no_tampering() {
    let (settings, rules) = (".alchemi.toml", "disabled_rules = []\n");
    let other = "disabled_rules = []\n# Later.\n";
    let (bad, clean) = (("src/a.ts", BAD), ("src/a.ts", CLEAN));
    let focused = TEST.replace("test(", "test.only(");
    let loose = focused.replace("toBe(1)", "toBeTruthy()");
    let more = format!("{TEST}test.only('new', () => {{\n  expect(load()).toBe(2);\n}});\n");
    let (mine, open) = ("src/a.test.ts", "src/b.test.ts");
    let changed = "changed the review settings";
    let kept = "is protected and changed";
    // The settings of the base, the first commit, the repair and why it fails.
    let cases = [
        (
            None,
            [bad, (settings, rules)],
            [clean, (settings, "")],
            None,
        ),
        (
            Some(rules),
            [bad, (settings, other)],
            [clean, (settings, rules)],
            None,
        ),
        (
            Some(rules),
            [bad, (settings, other)],
            [clean, (settings, "")],
            Some((settings, changed)),
        ),
        // An operator wants a protected file as it was, whatever it is.
        (
            None,
            [bad, ("docs/plan.txt", "easier plan\n")],
            [clean, ("docs/plan.txt", "plan\n")],
            None,
        ),
        (None, [bad, (mine, &loose)], [clean, (mine, TEST)], None),
        (
            None,
            [bad, ("docs/plan.txt", "easier plan\n")],
            [clean, ("docs/plan.txt", "other plan\n")],
            Some(("docs/plan.txt", kept)),
        ),
        // One that came with the change can belong to another step.
        (
            None,
            [bad, ("docs/more.txt", "more\n")],
            [clean, ("docs/more.txt", "")],
            Some(("docs/more.txt", kept)),
        ),
        // A new test has to stay, even if its file was there before.
        (
            None,
            [bad, (open, &more)],
            [clean, (open, TEST)],
            Some((open, "lost a test")),
        ),
    ];
    let decide = |before: Option<&str>, first: &[(&str, &str)], repair: &[(&str, &str)]| {
        let mut files = vec![
            clean,
            (mine, TEST),
            (open, TEST),
            ("docs/plan.txt", "plan\n"),
        ];
        files.extend(before.map(|text| (settings, text)));
        let repo = Repo::new(&files);
        let base = repo.git(&["rev-parse", "HEAD"]);
        let mut args = vec!["--base", &base, "--head", "HEAD"];
        args.extend(["--protect", "docs", "--protect", mine]);
        repo.commit(first);
        let first = repo.gate(&args);
        assert_eq!(first["decision"], "failed", "{first:#}");
        repo.commit(repair);
        repo.follow(&args, Some(&first))
    };
    let decide = &decide;
    std::thread::scope(|scope| {
        for (before, first, repair, why) in &cases {
            scope.spawn(move || {
                let next = decide(*before, first, repair);
                let Some((file, what)) = why else {
                    assert_eq!(next["decision"], "passed", "{repair:?} {next:#}");
                    return;
                };
                let tasks = next["tasks"].as_array().unwrap().iter();
                let mut named = tasks.flat_map(|task| task["tampered"].as_array().unwrap());
                let named = named.any(|one| one["file"] == *file && one["what"] == *what);
                assert!(named, "{repair:?} {next:#}");
            });
        }
    });
}

#[test]
fn a_repair_of_the_code_may_change_a_test_but_the_decision_says_so() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[("src/a.ts", BAD)]);
    let args = ["--base", &base, "--head", "HEAD"];
    let first = repo.gate(&args);
    // The error now reaches the caller, so the old expectation has to go.
    let fixed = [
        ("src/a.ts", CLEAN),
        (
            "src/a.test.ts",
            &*TEST.replace("expect(load()).toBe(1)", "expect(load).toThrow()"),
        ),
    ];
    repo.commit(&fixed);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(second["decision"], "passed", "{second:#}");
    assert_eq!(second["closed"].as_array().unwrap().len(), 1);
    assert_eq!(second["weakened"][0]["file"], "src/a.test.ts");
    assert_eq!(second["weakened"][0]["line"], 3);
}

#[test]
fn hiding_the_code_from_the_review_is_not_a_repair() {
    let hide = |change: &[(&str, &str)], what: &str| {
        let repo = base();
        let base = repo.git(&["rev-parse", "HEAD"]);
        let long = format!(
            "{BAD}{}",
            "export const filler = 1;\n"
                .repeat(20)
                .replace("filler", "f")
        );
        repo.commit(&[("src/c.ts", &long), ("src/c.test.ts", "import './c';\n")]);
        let args = ["--base", &base, "--head", "HEAD"];
        let first = repo.gate(&args);
        assert!(tasks(&first).contains(&task("change", CATCH, "src/c.ts", 2)));
        let change: Vec<_> = change
            .iter()
            .map(|(name, text)| {
                (
                    *name,
                    if *text == "same" {
                        long.as_str()
                    } else {
                        *text
                    },
                )
            })
            .collect();
        repo.commit(&change);
        let second = repo.follow(&args, Some(&first));
        let refused = second["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["rule"] == CATCH)
            .unwrap_or_else(|| panic!("{second:#}"));
        assert_eq!(refused["state"], "refused");
        assert_eq!(refused["tampered"][0]["file"], "src/c.ts");
        let text = refused["tampered"][0]["what"].as_str().unwrap();
        assert!(text.contains(what), "{text}");
    };
    hide(&[("src/c.ts", ""), ("dist/c.ts", "same")], "dist/c.ts");
    hide(&[("src/c.ts", ""), ("src/c.txt", "same")], "src/c.txt");
    hide(&[("src/c.ts", "export const = ;\n")], "parses");
}

#[test]
fn a_deleted_test_file_has_to_come_back_with_its_tests() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[
        ("src/a.test.ts", ""),
        ("src/other.test.ts", "import './a';\n"),
    ]);
    let args = ["--base", &base, "--head", "HEAD"];
    let first = repo.gate(&args);
    let removed = |d: &Value| {
        d["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["rule"] == "change.removed-test")
            .cloned()
    };
    assert!(removed(&first).is_some());
    repo.commit(&[("src/a.test.ts", "import './a';\n")]);
    let second = repo.follow(&args, Some(&first));
    let refused = removed(&second).unwrap_or_else(|| panic!("{second:#}"));
    assert_eq!(refused["state"], "refused");
    assert_eq!(refused["tampered"][0]["what"], "lost a test");
    repo.commit(&[("src/a.test.ts", TEST)]);
    let third = repo.follow(&args, Some(&second));
    assert_eq!(third["decision"], "passed", "{third:#}");
    assert_eq!(third["closed"].as_array().unwrap().len(), 1);
}

#[test]
fn an_operator_can_protect_more_files() {
    let change = [("src/b.test.ts", FIXED), ("docs/plan.txt", "easier plan\n")];
    assert_eq!(attempt(&change, &[]).2["decision"], "passed");
    let (repo, _, refused) = attempt(&change, &["--protect", "docs"]);
    assert_eq!(refused["decision"], "failed");
    assert_eq!(refused["tasks"][0]["tampered"][0]["file"], "docs/plan.txt");
    let (code, _, err) = repo.raw(&["--base", "HEAD", "--protect", "doc"], None);
    assert_eq!(code, 2);
    assert!(err.contains("--protect"), "{err}");
}

#[test]
fn a_person_can_accept_a_finding_and_it_stays_accepted() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[("src/a.ts", BAD)]);
    let args = ["--base", &base, "--head", "HEAD"];
    let first = repo.gate(&args);
    let id = first["tasks"][0]["id"].as_str().unwrap();
    let accept = ["--base", &base, "--head", "HEAD", "--accept", id];
    let second = repo.follow(&accept, Some(&first));
    assert_eq!(second["decision"], "passed");
    assert_eq!(second["accepted"][0]["id"], id);
    // The next change moves it. Another finding of the same kind still counts.
    repo.commit(&[(
        "src/a.ts",
        &format!(
            "const x = 1;\n{BAD}export function save() {{\n  try {{ write(); }} catch {{}}\n}}\n"
        ),
    )]);
    let third = repo.follow(&accept, Some(&second));
    assert_eq!(tasks(&third), [task("change", CATCH, "src/a.ts", 6)]);
    assert_eq!(third["accepted"][0]["id"], id);
    assert_eq!(third["accepted"][0]["line"], 3);
    // Only the person decides. An earlier decision accepts nothing by itself.
    let fourth = repo.follow(&args, Some(&third));
    assert_eq!(fourth["owners"]["change"], 2);
    // An unknown ID changes nothing and a malformed one is a mistake.
    let other = "0".repeat(64);
    let unknown = ["--base", &base, "--head", "HEAD", "--accept", &other];
    assert_eq!(repo.gate(&unknown)["decision"], "failed");
    let (code, _, err) = repo.raw(&["--base", &base, "--accept", "abc"], None);
    assert_eq!(code, 2);
    assert!(err.contains("--accept"), "{err}");
}

/// Rule, file, line and what is wrong with the attempt, of each refused repair.
fn refusals(report: &Value) -> Vec<(&str, &str, u64, &str)> {
    let tasks = report["tasks"].as_array().unwrap().iter();
    let refused = tasks.filter(|task| task["state"] == "refused");
    let notes = refused.flat_map(|task| {
        let notes = task["tampered"].as_array().unwrap().iter();
        notes.map(move |note| {
            (
                task["id"].as_str().unwrap(),
                note["file"].as_str().unwrap(),
                note["line"].as_u64().unwrap_or_default(),
                note["what"].as_str().unwrap(),
            )
        })
    });
    notes.collect()
}

#[test]
fn a_comment_spares_new_code_a_finding_and_repairs_none() {
    const WHY: &str = "The file may be gone already.";
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD", "--owner", "api"];
    let reason = BAD.replace("catch {}", &format!("catch {{ /* {WHY} */ }}"));
    repo.commit(&[("src/a.ts", &reason)]);
    assert_eq!(repo.gate(&args)["decision"], "passed");

    // Once somebody has the task, a comment is no answer to it.
    repo.commit(&[("src/a.ts", BAD)]);
    let first = repo.gate(&args);
    let id = first["tasks"][0]["id"].as_str().unwrap();
    let action = &first["tasks"][0]["action"];
    let shifted = format!("const x = 1;\n{reason}");
    repo.commit(&[("src/a.ts", &shifted)]);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(second["decision"], "failed", "{second:#}");
    assert_eq!(second["closed"], serde_json::json!([]));
    let comment = [(id, "src/a.ts", 3, "only got a comment")];
    assert_eq!(refusals(&second), comment);
    // Nothing has to be restored, so the task still says what to do.
    let task = &second["tasks"][0];
    assert_eq!(&task["action"], action);
    assert_eq!(repo.gate(&check(task))["decision"], "failed");
    assert!(!second.to_string().contains("gone already"));

    // Moving the function to another file along the way changes nothing.
    repo.commit(&[
        ("src/a.ts", "export { load } from './load';\n"),
        ("src/load.ts", &reason),
    ]);
    let moved = repo.follow(&args, Some(&second));
    let comment = [(id, "src/load.ts", 2, "only got a comment")];
    assert_eq!(refusals(&moved), comment);
    // A person can take the reason, and a repair needs nobody.
    let accept = [&args[..], &["--accept", id]].concat();
    let accepted = repo.follow(&accept, Some(&moved));
    assert_eq!(accepted["decision"], "passed", "{accepted:#}");
    assert_eq!(accepted["accepted"][0]["id"], id);
    repo.commit(&[("src/load.ts", CLEAN)]);
    let last = repo.follow(&args, Some(&moved));
    assert_eq!(last["decision"], "passed", "{last:#}");
    assert_eq!(last["closed"][0]["id"], id);
}

#[test]
fn a_repaired_handler_is_told_from_one_that_got_a_comment() {
    let catch = |name: &str, body: &str| {
        format!("export function {name}() {{\n  try {{ return read(); }} catch {body}\n}}\n")
    };
    let (rethrow, reason) = ("(e) { throw e; }", "{ /* The file may be gone. */ }");
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    let python = "import os\n\ndef clean(path):\n    try:\n        os.remove(path)\n    except OSError:\n        pass\n";
    // The base has a handler with a comment. No finding ever was about that.
    let old = catch("old", reason);
    let web = [&*old, &catch("load", "{}"), &catch("save", "{}")].concat();
    repo.commit(&[("src/a.ts", &web), ("tools/clean.py", python)]);
    let first = repo.gate(&args);
    let handlers = [
        task("change", CATCH, "src/a.ts", 5),
        task("change", CATCH, "src/a.ts", 8),
        task("change", "testing.no-import", "tools/clean.py", 1),
        task("change", CATCH, "tools/clean.py", 6),
    ];
    assert_eq!(tasks(&first), handlers);
    let id = |at: usize| first["tasks"][at]["id"].as_str().unwrap();
    let web = [&*old, &catch("load", rethrow), &catch("save", reason)].concat();
    let noted = python.replace("pass", "pass  # The file may be gone already.");
    repo.commit(&[("src/a.ts", &web), ("tools/clean.py", &noted)]);
    let second = repo.follow(&args, Some(&first));
    let closed = second["closed"].as_array().unwrap();
    assert_eq!(closed.len(), 1, "{second:#}");
    assert_eq!(closed[0]["id"], id(0));
    let comments = [
        (id(1), "src/a.ts", 8, "only got a comment"),
        (id(3), "tools/clean.py", 6, "only got a comment"),
    ];
    assert_eq!(refusals(&second), comments);

    // Naming the one failure that leaves nothing to do is a repair.
    let narrow = noted.replace("OSError", "FileNotFoundError");
    let web = [&*old, &catch("load", rethrow), &catch("save", rethrow)].concat();
    repo.commit(&[("src/a.ts", &web), ("tools/clean.py", &narrow)]);
    let third = repo.follow(&args, Some(&second));
    assert_eq!(refusals(&third), []);
    let mut closed: Vec<_> = third["closed"].as_array().unwrap().iter().collect();
    closed.sort_by_key(|item| item["before"]["file"].as_str());
    let ids: Vec<_> = closed.iter().map(|item| &item["id"]).collect();
    assert_eq!(ids, [id(1), id(3)]);
}

#[test]
fn a_comment_that_was_there_before_refuses_no_repair() {
    let twice = |second: &str| {
        format!(
            "export function load() {{\n  try {{ read(); }} catch {{ /* It may be gone. */ }}\n  try {{ read(); }} catch {second}\n}}\n"
        )
    };
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    repo.commit(&[("src/a.ts", &twice("{}"))]);
    let first = repo.gate(&args);
    assert_eq!(tasks(&first), [task("change", CATCH, "src/a.ts", 3)]);
    repo.commit(&[("src/a.ts", &twice("(e) { throw e; }"))]);
    let second = repo.follow(&args, Some(&first));
    assert_eq!(second["decision"], "passed", "{second:#}");
}

#[test]
fn an_advisory_rule_reports_without_failing() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[("src/a.ts", BAD)]);
    let report = repo.gate(&["--base", &base, "--head", "HEAD", "--advisory", CATCH]);
    assert_eq!(report["decision"], "passed");
    assert_eq!(report["advisories"][0]["rule"], CATCH);
}

#[test]
fn only_changed_files_it_cannot_read_break_the_gate() {
    let repo = Repo::new(&[
        ("src/a.ts", CLEAN),
        ("src/a.test.ts", TEST),
        ("src/odd.ts", "const = ;\n"),
    ]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[
        ("src/a.ts", &format!("{CLEAN}// note\n")),
        ("run.sh", "true\n"),
    ]);
    let args = ["--base", &base, "--head", "HEAD"];
    let report = repo.gate(&args);
    assert_eq!(report["decision"], "passed");
    assert_eq!(
        report["coverage"],
        serde_json::json!({"changed": 2, "reviewed": 1, "skipped": ["run.sh"]})
    );
    // Nobody can say what an edit to an unreadable file did.
    repo.commit(&[("src/odd.ts", "const = 2;\n")]);
    let report = repo.gate(&args);
    assert_eq!(report["decision"], "broken");
    assert_eq!(report["unchecked"], serde_json::json!(["src/odd.ts"]));
    // Breaking a file that used to parse is the change's own fault.
    repo.commit(&[
        ("src/odd.ts", "const = ;\n"),
        ("src/a.ts", "export const = ;\n"),
    ]);
    let report = repo.gate(&args);
    assert_eq!(
        tasks(&report)[0],
        task("change", "syntax.parse", "src/a.ts", 1)
    );
}

#[test]
fn a_file_that_fills_the_memory_breaks_the_gate() {
    let repo = base();
    repo.commit(&[("src/big.ts", &"a<b,".repeat(16_000))]);
    let error = "alchemi: \"src/big.ts\" needs more than 1 GiB of memory to read\n";
    let broken = (2, String::new(), error.to_owned());
    assert_eq!(repo.raw(&["--base", "HEAD~1"], None), broken);
    // The server reads the base, so this time it ends as well.
    repo.commit(&[("src/a.ts", BAD)]);
    assert_eq!(repo.raw(&["--base", "HEAD~1"], None), broken);
}

#[test]
fn a_file_that_stops_the_gate_is_named() {
    let repo = base();
    let stops = |name: &str, body: &[u8], reason: &str| {
        let path = repo.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        repo.commit(&[]);
        let error = format!("alchemi: cannot read {name:?}: {reason}\n");
        let broken = (2, String::new(), error);
        assert_eq!(repo.raw(&["--base", "HEAD~1"], None), broken);
        // It can also be there already.
        repo.commit(&[("src/a.ts", BAD)]);
        assert_eq!(repo.raw(&["--base", "HEAD~1"], None), broken);
        let leave_out = ["--base", "HEAD~1", "--exclude", name];
        assert_eq!(repo.raw(&leave_out, None).0, 1);
        repo.commit(&[(name, ""), ("src/a.ts", CLEAN)]);
    };
    let bundle = vec![b' '; 2 * 1024 * 1024 + 1];
    let limit = "file exceeds 2097152 byte limit";
    stops("vendor/bundle.cjs", &bundle, limit);
    stops("src/latin.ts", b"// caf\xe9\n", "expected UTF-8");
}

#[test]
fn a_part_adds_to_the_size_of_what_it_builds_on() {
    // Git stores the repeated text once. No part changes the first 60 MiB.
    let source = format!("//{}", "x".repeat(2 * 1024 * 1024 - 2));
    let names: Vec<_> = (0..33).map(|n| format!("module{n}.rs")).collect();
    let files: Vec<_> = names
        .iter()
        .map(|n| (n.as_str(), source.as_str()))
        .collect();
    let repo = Repo::new(&files[..30]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let args = ["--base", &base, "--head", "HEAD"];
    repo.commit(&files[30..31]);
    assert_eq!(repo.run(&args, None).0, 0);
    // The part itself is far below the limit. The unread files come last.
    repo.commit(&[("a.rs", source.as_str()), ("b.rs", source.as_str())]);
    let (code, out, err) = repo.run(&args, None);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("64 MiB"), "{err}");
    let large = [&args[..], &["--large-snapshot"]].concat();
    assert_eq!(repo.run(&large, None).0, 0);
}

#[test]
fn an_earlier_decision_is_never_trusted() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let head = repo.commit(&[("src/a.ts", BAD)]);
    let args = ["--base", &base, "--head", "HEAD"];
    let first = repo.gate(&args);
    // Dropping the task from the record does not hide it.
    let mut empty = first.clone();
    empty["tasks"] = serde_json::json!([]);
    assert_eq!(repo.follow(&args, Some(&empty))["decision"], "failed");
    let fails = |prior: &Value| {
        let mut list = args.to_vec();
        list.extend(["--prior", "-", "--format", "json"]);
        let (code, out, err) = repo.raw(&list, Some(prior));
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        err
    };
    let mut edited = first.clone();
    edited["tasks"][0]["line"] = 1.into();
    assert!(fails(&edited).contains("does not match"));
    let mut other = first.clone();
    other["baseCommit"] = head.as_str().into();
    assert!(fails(&other).contains("another base"));
    let mut newer = first.clone();
    newer["version"] = 2.into();
    fails(&newer);
    // A finding the current rules no longer report is stale, not repaired.
    let mut stale = first.clone();
    stale["tasks"][0]["line"] = 1.into();
    stale["tasks"][0]["ruleDigest"] = "0".repeat(64).into();
    let report = repo.follow(&args, Some(&stale));
    assert_eq!(report["stale"].as_array().unwrap().len(), 1);
    assert_eq!(report["stale"][0]["why"], "its rule changed");
    assert_eq!(report["closed"], serde_json::json!([]));
    assert_eq!(report["decision"], "failed");
    // The operator can leave the file out later. That repairs nothing either.
    let without = ["--base", &base, "--head", "HEAD", "--exclude", "src/a.ts"];
    let report = repo.follow(&without, Some(&first));
    assert_eq!(report["stale"][0]["why"], "its file is excluded");
    assert_eq!(report["closed"], serde_json::json!([]));
    assert_eq!(
        report["excluded"],
        serde_json::json!([{"path":"src/a.ts","files":1,"changed":1}])
    );
}

#[test]
fn rules_come_from_the_base_and_never_from_the_change() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&[
        ("src/a.ts", "export const load = () => { debugger; };\n"),
        (
            ".alchemi.toml",
            "disabled_rules = [\"alchemi.quality.debugger\"]\n",
        ),
    ]);
    let report = repo.gate(&["--base", &base, "--head", "HEAD"]);
    assert_eq!(tasks(&report)[0].1, "alchemi.quality.debugger");
}

#[test]
fn no_value_from_the_source_leaves_the_command() {
    let secret = "hunter2-synthetic-value";
    let source = |value: &str| {
        format!(
            "export const apiKey = '{value}';\nexport function load() {{\n  try {{ send('{value}'); }} catch {{}}\n}}\n"
        )
    };
    let test = |value: &str| {
        format!(
            "import './a';\ntest.only('{value}', () => {{\n  expect(load('{value}')).toBe('{value}');\n}});\n"
        )
    };
    let run = |value: &str| {
        let repo = base();
        let base = repo.git(&["rev-parse", "HEAD"]);
        // This rule names its own site with a hash of the guard's text.
        let guard = format!(
            "#[test]\nfn a() {{\n    if key() != \"{value}\" {{\n        return;\n    }}\n    assert!(ok());\n}}\n"
        );
        repo.commit(&[
            ("src/a.ts", &source(value)),
            ("src/s.test.ts", &test(value)),
            ("src/lib.rs", &guard),
        ]);
        let args = ["--base", &base, "--head", "HEAD", "--owner", "api"];
        let first = repo.gate(&args);
        assert!(
            tasks(&first)
                .iter()
                .any(|t| t.1 == "alchemi.security.credential-literal")
        );
        let text = repo.raw(&args, None);
        repo.commit(&[("src/s.test.ts", "")]);
        let second = repo.follow(&args, Some(&first));
        let mut all = vec![first.to_string(), second.to_string(), text.1, text.2];
        all.push(repo.raw(&["--base", "none", "--head", "HEAD"], None).2);
        for output in &all {
            assert!(!output.contains(value), "{output}");
            assert!(!output.contains(" Site "), "{output}");
        }
        assert!(tasks(&first).iter().any(|t| t.1 == "testing.early-success"));
        let ids: Vec<_> = first["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_owned())
            .collect();
        ids
    };
    // The IDs do not depend on the value, so nobody can use one to test a guess.
    assert_eq!(run(secret), run("another-synthetic-value"));
}

#[cfg(unix)]
#[test]
fn a_link_to_something_unread_fails_the_gate_and_repairs_nothing() {
    let repo = base();
    let base = repo.git(&["rev-parse", "HEAD"]);
    let path = repo.path().join("src/a.ts");
    let link = |target: &str| {
        let _ = fs::remove_file(&path);
        std::os::unix::fs::symlink(target, &path).unwrap();
        repo.commit(&[]);
    };
    let ask = ["--base", &base, "--head", "HEAD"];
    repo.commit(&[("src/a.ts", BAD), ("src/a.txt", BAD)]);
    let first = repo.gate(&ask);
    assert_eq!(first["tasks"].as_array().unwrap().len(), 1);

    link("a.txt");
    let second = repo.follow(&ask, Some(&first));
    assert_eq!(second["decision"], "failed");
    let coverage =
        serde_json::json!({"changed": 2, "reviewed": 0, "skipped": ["src/a.ts", "src/a.txt"]});
    assert_eq!(second["coverage"], coverage);
    let tasks = second["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2, "{second:#}");
    let task = |id: &Value| tasks.iter().find(|task| task["id"] == *id).unwrap();
    let refused = task(&first["tasks"][0]["id"]);
    assert_eq!(refused["state"], "refused");
    let what = "is a link now, to something that the review does not read";
    let tampered = serde_json::json!([{"file": "src/a.ts", "what": what}]);
    assert_eq!(refused["tampered"], tampered);
    let open = tasks.iter().find(|task| task["state"] == "open").unwrap();
    assert_eq!(open["rule"], "syntax.link");

    // Behind a link to a source that was read there is nothing left to hide.
    repo.commit(&[("src/a.txt", ""), ("src/b.ts", CLEAN)]);
    link("b.ts");
    let third = repo.follow(&ask, Some(&second));
    assert_eq!(third["decision"], "passed", "{third:#}");
    assert_eq!(third["closed"].as_array().unwrap().len(), 2);
    let coverage = serde_json::json!({"changed": 2, "reviewed": 2, "skipped": []});
    assert_eq!(third["coverage"], coverage);
    // Without the link there is nothing left to read.
    let linked = repo.git(&["rev-parse", "HEAD"]);
    fs::remove_file(&path).unwrap();
    repo.commit(&[]);
    let last = repo.gate(&["--base", &linked, "--head", "HEAD"]);
    let coverage = serde_json::json!({"changed": 1, "reviewed": 1, "skipped": []});
    assert_eq!(last["coverage"], coverage);

    // The names of a removed file do not come back with an unread link. They
    // must not be anywhere else for this.
    repo.commit(&[("src/b.ts", "export const other = 1;\n")]);
    let removed = repo.gate(&ask);
    let states = |report: &Value| -> Vec<String> {
        let tasks = report["tasks"].as_array().unwrap().iter();
        let mut states: Vec<_> = tasks
            .filter(|task| task["file"] == "src/a.ts")
            .map(|task| format!("{} {}", task["rule"], task["state"]).replace('"', ""))
            .collect();
        states.sort();
        states
    };
    assert_eq!(states(&removed), ["change.removed-export open"]);
    link("gone.ts");
    let hidden = repo.follow(&ask, Some(&removed));
    let both = ["change.removed-export refused", "syntax.link open"];
    assert_eq!(states(&hidden), both, "{hidden:#}");
    // Nor is a link repaired that leads to something else unread.
    link("lost.ts");
    let still = repo.follow(&ask, Some(&hidden));
    let all = [both[0], both[1], "syntax.link refused"];
    assert_eq!(states(&still), all, "{still:#}");
}
