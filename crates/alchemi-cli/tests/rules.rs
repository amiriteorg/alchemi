mod parts;

use parts::{Repo, command, finish};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{args:?} {err}");
    assert!(
        !err.contains("PRIVATE_") && !String::from_utf8_lossy(&output.stdout).contains("PRIVATE_")
    );
    if code == 2 {
        assert!(output.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

fn sample(root: &Path) -> Value {
    fs::write(
        root.join("inventory.ts"),
        include_str!("../../../fixtures/rule-compiler/inventory.mjs"),
    )
    .unwrap();
    run(root, &["inspect", "--pass", "efficiency"], 1)
}

fn git(root: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn accepted_sites_compile_to_a_standalone_layer_one_rule() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let review = sample(root);
    let id = review["snapshotId"].as_str().unwrap();
    let rows = review["findings"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let a = rows[0]["id"].as_str().unwrap();
    let b = rows[1]["id"].as_str().unwrap();
    let mut args = vec![
        "rules",
        "compile",
        "--snapshot",
        id,
        "--accept",
        b,
        "--accept",
        a,
    ];
    let rule = run(root, &args, 0);
    assert_eq!(rows[0]["promotableToRule"], true);
    assert!(!root.join(".alchemi").exists());
    assert_eq!(rule["pattern"]["symbol"], "loadStock");
    args.swap(5, 7);
    args.push("--install");
    assert_eq!(run(root, &args, 0), rule);
    run(root, &args, 2);
    assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 2);
    fs::remove_file(root.join("inventory.ts")).unwrap();
    fs::write(root.join("baseline.test.js"), "const baseline = 1;").unwrap();
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "rules",
        ],
    );
    let repeat = include_str!("../../../fixtures/rule-compiler/repeat.ts.txt");
    fs::write(root.join("repeat.ts"), repeat).unwrap();
    assert_eq!(run(root, &["inspect"], 0)["findings"], json!([]));
    let found = run(root, &["scan", "--diff", "HEAD"], 1);
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["ruleId"], rule["id"]);
    assert_eq!(found[0]["layer"], "deterministic");
    assert_eq!(found[0]["location"]["startLine"], 2);
    let sarif = run(
        root,
        &[
            "scan",
            "--format",
            "sarif",
            "--include-source-hashes",
            "--report-version",
            "2",
        ],
        1,
    );
    let result = &sarif["runs"][0]["results"][0];
    assert_eq!(result["partialFingerprints"]["alchemi/v1"], found[0]["id"]);
    assert_eq!(result["properties"]["category"], "efficiency");
    fs::write(root.join("repeat.ts"), format!("// moved\n{repeat}")).unwrap();
    assert_eq!(run(root, &["scan"], 1)[0]["id"], found[0]["id"]);
    let file = root
        .join(".alchemi/rules")
        .join(format!("{}.json", rule["id"].as_str().unwrap()));
    let mut changed = rule.clone();
    changed["tests"]["negative"] = json!("PRIVATE_untrusted");
    fs::write(&file, changed.to_string()).unwrap();
    run(root, &["rules", "test"], 2);
    run(root, &["scan"], 2);
    fs::remove_file(file).unwrap();
    assert_eq!(run(root, &["scan"], 0), json!([]));

    // Removing policy in a candidate must not turn a repeat into a clean PR.
    let live = run(root, &["review", "--format", "json"], 1);
    assert_eq!(
        live["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
            .count(),
        1
    );
    let head = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8(head.stdout).unwrap();
    let replay = run(root, &["inventory", "--head", head.trim(), "--working"], 1);
    assert!(
        replay["working"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
    );
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=Tests",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "repeat without rules",
        ],
    );
    let out = tempfile::tempdir().unwrap();
    let bundle = out.path().join("ci");
    let status = Command::new(env!("CARGO_BIN_EXE_alchemi"))
        .current_dir(root)
        .args(["ci", "--base", "HEAD~1", "--head", "HEAD", "--output"])
        .arg(&bundle)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    let report: Value =
        serde_json::from_slice(&fs::read(bundle.join("review.json")).unwrap()).unwrap();
    assert_eq!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["rule"] == rule["id"] && f["file"] == "repeat.ts" && f["line"] == 3)
            .count(),
        1
    );
    assert_eq!(report["behavior"], "unverified");
}

#[test]
fn stale_duplicate_mixed_or_unknown_confirmations_never_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("other.ts"),
        "function lookup(x){return fetch(x)} function visit(xs){for(const x of xs) lookup(x)}",
    )
    .unwrap();
    let review = sample(root);
    let id = review["snapshotId"].as_str().unwrap();
    let rows = review["findings"].as_array().unwrap();
    let a = rows[0]["id"].as_str().unwrap();
    let b = rows[1]["id"].as_str().unwrap();
    let c = rows[2]["id"].as_str().unwrap();
    let base = [
        "rules",
        "compile",
        "--install",
        "--snapshot",
        id,
        "--accept",
        a,
    ];
    for tail in [
        vec![],
        vec!["--accept", a],
        vec!["--accept", c],
        vec!["--accept", &"0".repeat(64)],
        vec!["--postmortem", "../bad"],
    ] {
        run(root, &[base.as_slice(), &tail].concat(), 2);
    }
    fs::write(root.join("other.ts"), "// changed").unwrap();
    run(root, &[base.as_slice(), &["--accept", b]].concat(), 2);
    assert!(!root.join(".alchemi").exists());
}

#[test]
fn incident_rules_generalize_to_new_owners_and_keep_counterexamples_clean() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/specialists");
    for (file, pass, symbol, repeat, control) in [
        (
            "prices.py",
            "simplification",
            "middle",
            "def later(x):\n    return middle(x)\n",
            "def later(x):\n    return middle(x + 1)\n",
        ),
        (
            "prices.py",
            "efficiency",
            "read",
            "def later(xs):\n    for x in xs:\n        read(x)\n",
            "def later(x):\n    read(x)\n",
        ),
        (
            "Worker.swift",
            "apple",
            "slowWork",
            "@MainActor\nfunc later() { slowWork() }\n",
            "func later() { slowWork() }\n@MainActor\nfunc other() { Service.slowWork() }\n",
        ),
        (
            "routes.js",
            "security",
            "updateRecord",
            "router.post('/PRIVATE_RECORD', updateRecord);",
            "router.post('/PRIVATE_RECORD', authorize, updateRecord);",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join(file);
        fs::copy(sample.join(file), &path).unwrap();
        let guard = if pass == "security" {
            vec!["--guard", "authorize"]
        } else {
            vec![]
        };
        let report = run(
            root,
            &[&["inspect", "--pass", pass][..], &guard].concat(),
            1,
        );
        let id = report["findings"][0]["id"].as_str().unwrap();
        let snapshot = report["snapshotId"].as_str().unwrap();
        if pass == "security" {
            run(
                root,
                &[
                    "rules",
                    "compile",
                    "--snapshot",
                    snapshot,
                    "--accept",
                    id,
                    "--postmortem",
                    "INC-42",
                    "--guard",
                    "different",
                ],
                2,
            );
        }
        let rule = run(
            root,
            &[
                &[
                    "rules",
                    "compile",
                    "--install",
                    "--snapshot",
                    snapshot,
                    "--accept",
                    id,
                    "--postmortem",
                    "INC-42",
                ][..],
                &guard,
            ]
            .concat(),
            0,
        );
        assert_eq!(rule["pattern"]["symbol"], symbol);
        fs::write(&path, control).unwrap();
        git(root, &["init", "-q"]);
        git(root, &["add", "."]);
        git(
            root,
            &[
                "-c",
                "user.name=Tests",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-qm",
                "control",
            ],
        );
        fs::write(&path, repeat).unwrap();
        let change = run(root, &["review", "--format", "json"], 1);
        assert!(
            change["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["rule"] == rule["id"]),
            "{change}"
        );
        let found = run(root, &["scan", "--report-version", "2"], 1);
        assert_eq!(found["findings"][0]["ruleId"], rule["id"]);
        fs::write(&path, control).unwrap();
        assert_eq!(run(root, &["scan"], 0), json!([]));
    }
}

#[cfg(unix)]
#[test]
fn installation_and_scan_reject_symlinked_directories() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let outside = tempfile::tempdir().unwrap();
    let inspect = sample(root);
    symlink(outside.path(), root.join(".alchemi")).unwrap();
    run(
        root,
        &[
            "rules",
            "compile",
            "--install",
            "--accept",
            inspect["findings"][0]["id"].as_str().unwrap(),
            "--snapshot",
            inspect["snapshotId"].as_str().unwrap(),
            "--postmortem",
            "INC-2",
        ],
        2,
    );
    run(root, &["scan"], 2);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn swift_static_rules_preserve_the_owner_and_leave_existing_direct_rules_narrow() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("View.swift");
    let source = "enum Slow { static func work() { Thread.sleep(forTimeInterval: 1) } }\n@MainActor\nfunc reload() { Slow.work() }";
    fs::write(&file, source).unwrap();
    let report = run(root, &["inspect"], 1);
    let issue = &report["findings"][0];
    assert_eq!(issue["promotableToRule"], true);
    let rule = run(
        root,
        &[
            "rules",
            "compile",
            "--snapshot",
            report["snapshotId"].as_str().unwrap(),
            "--accept",
            issue["id"].as_str().unwrap(),
            "--postmortem",
            "INC-56",
            "--install",
        ],
        0,
    );
    assert_eq!(
        rule["pattern"],
        json!({"language":"swift","shape":"main-actor-static-call","symbol":"Slow.work"})
    );
    assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 2);
    for code in [
        "@MainActor\nfunc view() { Quick.work() }",
        "@MainActor\nfunc view() { work() }",
        "func view() { Slow.work() }",
        "@MainActor\nfunc view(_ Slow: Other) { Slow.work() }",
    ] {
        fs::write(&file, code).unwrap();
        assert_eq!(run(root, &["scan"], 0), json!([]));
    }
    fs::write(&file, "@MainActor\nfunc view() { Slow.work() }").unwrap();
    assert_eq!(run(root, &["scan"], 1)[0]["ruleId"], rule["id"]);
}

/// Make the only finding of an inspection a local rule.
fn install(root: &Path) -> Value {
    let report = run(root, &["inspect"], 1);
    let args = ["rules", "compile", "--install", "--postmortem", "INC-1"];
    let snapshot = ["--snapshot", report["snapshotId"].as_str().unwrap()];
    let accept = ["--accept", report["findings"][0]["id"].as_str().unwrap()];
    run(root, &[&args[..], &snapshot, &accept].concat(), 0)
}

#[test]
fn a_file_that_does_not_parse_is_a_finding_next_to_those_of_local_rules() {
    let web = include_str!("../../../fixtures/rule-compiler/inventory.mjs");
    // An ordinary finding in a file does not keep the local rules from it.
    let loops = include_str!("../../../fixtures/rule-compiler/repeat.ts.txt");
    let loops = format!("{loops}debugger;\n");
    let slow = "enum Slow { static func work() { Thread.sleep(forTimeInterval: 1) } }\n@MainActor\nfunc reload() { Slow.work() }\n";
    let repeat = "@MainActor\nfunc view() { Slow.work() }\n";
    for (kind, seen, again) in [("ts", web, &*loops), ("swift", slow, repeat)] {
        let [first, old, new, repeated] =
            ["seen", "old", "new", "repeat"].map(|stem| format!("{stem}.{kind}"));
        let repo = Repo::new(&[(&first, seen), ("a.test.ts", "test('a', () => {});\n")]);
        let rule = install(repo.path());
        // Neither rule reads Rust or a manifest.
        let rust = ("old.rs", "fn main() { let x = ; }\n");
        repo.commit(&[(&first, ""), rust, ("package.json", "{")]);
        assert_eq!(run(repo.path(), &["scan"], 0), json!([]), "{kind}");
        let broken = "func class = {\n";
        let base = repo.commit(&[(&old, broken)]);
        repo.commit(&[(&new, broken), (&repeated, again)]);
        let mut review = command(repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        review.args(["review", "--format", "json", "--head", "HEAD", "--base"]);
        review.arg(&base);
        let (code, review, _) = finish(review, None);
        assert_eq!(code, 2);
        let review: Value = serde_json::from_str(&review).unwrap();
        assert_eq!(review["unparsed"], json!([new, "old.rs", old]));
        let decision = repo.gate(&["--base", &base]);
        for list in [&review["findings"], &decision["tasks"]] {
            let list = list.as_array().unwrap().iter();
            let places = list
                .filter(|f| f["rule"] == rule["id"] || f["rule"] == "syntax.parse")
                .map(|f| json!([f["rule"], f["file"], f["line"]]));
            assert_eq!(
                places.collect::<Vec<_>>(),
                [
                    json!(["syntax.parse", new, 1]),
                    json!([rule["id"], repeated, 2])
                ]
            );
        }
    }
}

/// Two parts. The first one keeps some files to itself.
struct Team {
    repo: Repo,
    folder: tempfile::TempDir,
    plan: String,
    base: String,
}

impl Team {
    fn new(base: &[(&str, &str)], calendar: &[&str], pricing: &[&str]) -> Self {
        let plan = json!({"parts": [
            {"id": "calendar", "scope": calendar},
            {"id": "pricing", "scope": pricing},
        ]});
        let repo = Repo::new(base);
        Self {
            base: repo.git(&["rev-parse", "HEAD"]),
            repo,
            folder: tempfile::tempdir().unwrap(),
            plan: plan.to_string(),
        }
    }

    /// Decide on what the second part delivered, and keep the decision.
    fn decide(&self, more: &[&str], prior: Option<&Value>) -> Value {
        let part = ["--owner", "pricing", "--plan", &self.plan];
        let args = [&["--base", &self.base], &part[..], more].concat();
        let decision = self.repo.follow(&args, prior);
        self.keep(&decision);
        decision
    }

    fn keep(&self, decision: &Value) {
        fs::write(self.file(), decision.to_string()).unwrap();
    }

    fn file(&self) -> std::path::PathBuf {
        self.folder.path().join("decision.json")
    }

    /// Make findings of the kept decision a rule, or say why not.
    fn boundary(&self, ids: &[&str], more: &[&str]) -> Result<Value, String> {
        let mut command = command(self.repo.path(), env!("CARGO_BIN_EXE_alchemi"));
        command.args(["rules", "boundary", "--decision"]);
        command.arg(self.file());
        if !more.contains(&"--plan") {
            command.args(["--plan", &self.plan]);
        }
        command.args(ids.iter().flat_map(|id| ["--accept", id]));
        command.args(more);
        let (code, out, err) = finish(command, None);
        assert_eq!(code, if out.is_empty() { 2 } else { 0 }, "{err}");
        serde_json::from_str(&out).map_err(|_| err.trim().to_owned())
    }
}

/// Where a decision has findings of one rule, with their IDs.
fn at<'a>(decision: &'a Value, rule: &str) -> Vec<(&'a str, u64, &'a str)> {
    let tasks = decision["tasks"].as_array().unwrap().iter();
    let text = |task: &'a Value, key: &str| task[key].as_str().unwrap();
    tasks
        .filter(|task| task["rule"] == rule)
        .map(|task| {
            (
                text(task, "file"),
                task["line"].as_u64().unwrap(),
                text(task, "id"),
            )
        })
        .collect()
}

const PRIVATE: &str = "parts.private-import";

#[test]
fn a_private_file_stays_private_when_the_plan_is_gone() {
    let web = (
        ["src/calendar.ts", "src/calendar/", "test/calendar.test.ts"],
        "src/pricing.ts",
        "src/calendar/days.ts",
        vec![
            (
                "src/calendar/days.ts",
                "export const days = (n: number) => n;\n",
            ),
            (
                "src/pricing.ts",
                "import { days } from './calendar/days';\nexport const price = () => days(1);\n",
            ),
        ],
        vec![
            // Its own part can use it, and so can a type.
            (
                "src/calendar/week.ts",
                "import { days } from './days';\nexport const week = () => days(7);\n",
            ),
            (
                "src/kinds.ts",
                "import type { Day } from './calendar/days';\nexport type Kind = Day;\n",
            ),
            (
                "src/near.ts",
                "import { days } from './calendar/days-off';\nexport const near = days;\n",
            ),
            ("src/calendar/days-off.ts", "export const days = 1;\n"),
            (
                "src/orders.ts",
                "export const n = 1;\nexport { days } from './calendar/days.js';\n",
            ),
            (
                "test/orders.test.ts",
                "test('days', async () => {\n  await import('../src/calendar/days');\n});\n",
            ),
        ],
        [("src/orders.ts", 2), ("test/orders.test.ts", 2)],
    );
    let python = (
        ["app/calendar/", "tests/test_calendar.py", "app/holidays.py"],
        "app/pricing.py",
        "app/calendar/days.py",
        vec![
            ("app/__init__.py", "NAME = 1\n"),
            ("app/calendar/__init__.py", "NAME = 1\n"),
            ("app/calendar/days.py", "def days(n):\n    return n\n"),
            (
                "app/pricing.py",
                "from app.calendar.days import days\n\n\ndef price():\n    return days(1)\n",
            ),
        ],
        vec![
            (
                "app/calendar/week.py",
                "from .days import days\n\nWEEK = days(7)\n",
            ),
            (
                "app/kinds.py",
                "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from app.calendar.days import days\n",
            ),
            (
                "app/near.py",
                "from app.calendar import days_off\nfrom app import calendar\n",
            ),
            ("app/calendar/days_off.py", "DAYS = 1\n"),
            ("app/orders.py", "N = 1\nfrom .calendar import days\n"),
            ("tests/test_orders.py", "import app.calendar.days\n"),
        ],
        [("app/orders.py", 2), ("tests/test_orders.py", 1)],
    );
    for (language, (calendar, pricing, target, delivered, later, wanted)) in
        [("web", web), ("python", python)]
    {
        let team = Team::new(&[("README.md", "Prices\n")], &calendar, &[pricing]);
        team.repo.commit(&delivered);
        let decision = team.decide(&[], None);
        let [(file, 1, id)] = at(&decision, PRIVATE)[..] else {
            panic!("{decision:#}");
        };
        assert_eq!(file, pricing);
        let rule = team.boundary(&[id], &["--postmortem", "run-7"]).unwrap();
        assert!(!team.repo.path().join(".alchemi").exists());
        let mut within = calendar;
        within.sort();
        assert_eq!(
            rule["pattern"],
            json!({"language": language, "shape": "private-import", "symbol": target, "within": within})
        );
        assert_eq!(rule["accepted"], json!([id]));
        let install = ["--postmortem", "run-7", "--install"];
        assert_eq!(team.boundary(&[id], &install).unwrap(), rule);
        let again = team.boundary(&[id], &install).unwrap_err();
        assert_eq!(again, "alchemi: duplicate local rule");
        let root = team.repo.path();
        assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 2);
        let base = team.repo.commit(&[]);
        team.repo.commit(&later);
        let id = rule["id"].as_str().unwrap();
        let decision = team.repo.gate(&["--base", &base]);
        let places: Vec<_> = at(&decision, id).iter().map(|x| (x.0, x.1)).collect();
        assert_eq!(places, wanted, "{decision:#}");
        let task = decision["tasks"].as_array().unwrap().iter();
        let task = task.clone().find(|task| task["rule"] == id).unwrap();
        assert_eq!(task["title"], "Review an import of a private file");
        assert_eq!(
            task["evidence"],
            format!("This leads to {target}. A local rule keeps it to its own part.")
        );
        // The scan reads the working tree with the same rule.
        let scan = run(root, &["scan"], 1);
        let scan = scan.as_array().unwrap().iter();
        let files: BTreeSet<_> = scan
            .filter(|f| f["ruleId"] == id)
            .map(|f| f["location"]["file"].as_str().unwrap())
            .collect();
        assert_eq!(files, [pricing, wanted[0].0, wanted[1].0].into());
    }
}

#[test]
fn only_a_confirmed_import_that_its_path_shows_can_become_a_boundary() {
    let settings = r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#;
    let team = Team::new(
        &[("tsconfig.json", settings)],
        &["src/days.ts", "src/weeks.ts"],
        &[
            "src/price.ts",
            "src/total.ts",
            "src/alias.ts",
            "src/both.ts",
        ],
    );
    team.repo.commit(&[
        ("src/days.ts", "export const days = () => 1;\n"),
        ("src/weeks.ts", "export const weeks = () => 7;\n"),
        ("src/price.ts", "import { days } from './days';\nexport const a = days;\n"),
        ("src/total.ts", "import { days } from './days';\nexport const b = days;\nexport { weeks } from './weeks';\n"),
        ("src/alias.ts", "import { days } from '@/days';\nexport const c = days;\n"),
        ("src/both.ts", "import { days } from './days'; import { weeks } from './weeks';\nexport const d = [days, weeks];\nexport function e() { throw new Error('not implemented'); }\n"),
    ]);
    let decision = team.decide(&[], None);
    let [alias, both, second, price, total, weeks] = at(&decision, PRIVATE)[..] else {
        panic!("{decision:#}");
    };
    let refused = |ids: &[&str], more: &[&str]| team.boundary(ids, more).unwrap_err();
    // Two places agree on a pattern. One needs a reason.
    let rule = team.boundary(&[total.2, price.2], &[]).unwrap();
    assert_eq!(rule["pattern"]["symbol"], "src/days.ts");
    let reference = "alchemi: require two distinct acceptances or a postmortem reference";
    assert_eq!(refused(&[price.2], &[]), reference);
    let sites = "alchemi: accept distinct source sites";
    assert_eq!(refused(&[price.2, price.2], &[]), sites);
    let target = "alchemi: accept imports of the same file";
    assert_eq!(refused(&[price.2, weeks.2], &[]), target);
    let one = ["--postmortem", "run-7"];
    assert_eq!(
        refused(&[alias.2], &one),
        "alchemi: src/alias.ts:1 names the file by a project setting, which a local rule does not read"
    );
    // The decision says which file each finding is about.
    let symbols = [both.2, second.2].map(|id| {
        let rule = team.boundary(&[id], &one).unwrap();
        rule["pattern"]["symbol"].as_str().unwrap().to_owned()
    });
    let symbols: BTreeSet<_> = symbols.iter().map(String::as_str).collect();
    assert_eq!(symbols, ["src/days.ts", "src/weeks.ts"].into());
    let stub = at(&decision, "parts.open-stub")[0].2;
    assert_eq!(
        refused(&[stub], &one),
        "alchemi: a boundary needs a finding of parts.private-import, not of parts.open-stub"
    );
    let unknown = "0".repeat(64);
    let missing = format!("alchemi: the decision has no finding {unknown}");
    assert_eq!(refused(&[&unknown], &one), missing);
    let other = r#"{"parts": [{"id": "pricing", "scope": ["src/"]}]}"#;
    let plan = "alchemi: the decision is about another plan";
    assert_eq!(refused(&[price.2], &["--plan", other]), plan);

    // The commit has to show the import, whatever the file says.
    let place = |line| {
        format!(
            "alchemi: the decision does not match its commit: no private import at src/price.ts:{line}"
        )
    };
    for (key, value, line) in [
        ("line", json!(2), 2),
        ("private", json!({"file": "src/weeks.ts"}), 1),
        (
            "private",
            json!({"file": "src/days.ts", "names": ["day"]}),
            1,
        ),
    ] {
        let mut edited = decision.clone();
        let tasks = edited["tasks"].as_array_mut().unwrap();
        let task = tasks.iter_mut().find(|task| task["id"] == price.2);
        task.unwrap()[key] = value;
        team.keep(&edited);
        assert_eq!(refused(&[price.2], &one), place(line));
    }

    // A finding that somebody let through counts. A refused repair has no
    // import left to learn from.
    let accepted = team.decide(&["--accept", price.2], None);
    assert_eq!(accepted["accepted"][0]["id"], price.2);
    let first = team.boundary(&[price.2], &one).unwrap();
    team.repo.commit(&[("README.md", "Prices\n")]);
    team.decide(&[], None);
    let later = team.boundary(&[price.2], &one).unwrap();
    assert_eq!(later["id"], first["id"]);
    assert_ne!(later["snapshotId"], first["snapshotId"]);
    team.repo.commit(&[
        ("src/price.ts", "export const a = 1;\n"),
        ("tsconfig.json", "{}\n"),
    ]);
    let decision = team.decide(&["--protect", "tsconfig.json"], Some(&decision));
    let tasks = decision["tasks"].as_array().unwrap();
    let task = tasks.iter().find(|task| task["id"] == price.2).unwrap();
    assert_eq!(task["state"], "refused");
    let gone = "alchemi: the decision does not say which names are private at src/price.ts:1";
    assert_eq!(refused(&[price.2], &one), gone);
}

/// The scaffold shares a file, and the part that owns it adds to it.
#[test]
fn a_shared_file_keeps_only_the_names_private_that_its_part_added() {
    let team = Team::new(
        &[("README.md", "Prices\n")],
        &["src/days.ts", "app/days.py"],
        &[
            "src/price.ts",
            "src/total.ts",
            "app/price.py",
            "app/total.py",
        ],
    );
    let shared = team.repo.commit(&[
        ("src/days.ts", "export const week = 7;\n"),
        ("app/days.py", "WEEK = 7\n"),
    ]);
    let calendar = team.repo.commit(&[
        (
            "src/days.ts",
            "export const week = 7;\nexport const day = () => 1;\nexport const hour = () => 24;\n",
        ),
        (
            "app/days.py",
            "WEEK = 7\n\n\ndef day():\n    return 1\n\n\ndef hour():\n    return 24\n",
        ),
    ]);
    team.repo.commit(&[
        (
            "src/price.ts",
            "import { week, day } from './days';\nexport const price = () => day() * week;\n",
        ),
        (
            "src/total.ts",
            "import { hour, day } from './days';\nexport const total = () => day() * hour();\n",
        ),
        (
            "app/price.py",
            "from app.days import WEEK, day\n\nPRICE = day() * WEEK\n",
        ),
        (
            "app/total.py",
            "from app.days import hour, day\n\nTOTAL = day() * hour()\n",
        ),
    ]);
    let from = [format!("scaffold={shared}"), format!("calendar={calendar}")];
    let from = ["--origin", &from[0], "--origin", &from[1]];
    let decision = team.decide(&from, None);
    let [python, both, web, two] = at(&decision, PRIVATE)[..] else {
        panic!("{decision:#}");
    };
    let one = ["--postmortem", "run-7"];
    let names = |rule: &Value| rule["pattern"]["names"].clone();
    let small = team.boundary(&[web.2], &one).unwrap();
    assert_eq!(names(&small), json!(["day"]));
    let install = ["--install"];
    let web = team.boundary(&[web.2, two.2], &install).unwrap();
    assert_eq!(names(&web), json!(["day", "hour"]));
    let python = team.boundary(&[python.2, both.2], &install).unwrap();
    assert_eq!(names(&python), json!(["day", "hour"]));
    // Another run can add a name of the same file, and both rules count.
    let more = [&one[..], &install].concat();
    team.boundary(&[two.2], &one).unwrap();
    let third = team.boundary(&[both.2], &one).unwrap();
    assert_eq!(names(&third), json!(["day", "hour"]));
    assert_eq!(third["id"], python["id"]);
    let narrow = decision["tasks"].as_array().unwrap().iter();
    let narrow = narrow.clone().find(|task| task["file"] == "app/price.py");
    let narrow = narrow.unwrap()["id"].as_str().unwrap();
    let narrow = team.boundary(&[narrow], &more).unwrap();
    assert_eq!(names(&narrow), json!(["day"]));
    let root = team.repo.path();
    assert_eq!(run(root, &["rules", "test"], 0)["testsPassed"], 6);

    let base = team.repo.commit(&[]);
    let files = [
        ("src/a.ts", "import { week } from './days';\n", ""),
        ("src/b.ts", "import * as days from './days';\n", ""),
        (
            "src/c.ts",
            "import { hour as h, week, day } from './days';\n",
            "day, hour",
        ),
        ("src/d.ts", "export { day } from './days';\n", "day"),
        ("src/e.ts", "import { type day, week } from './days';\n", ""),
        ("src/f.ts", "import { days } from './days';\n", ""),
        (
            "src/g.ts",
            "import { week } from './days'; import { day } from './day';\n",
            "",
        ),
        ("app/a.py", "from .days import WEEK\n", ""),
        ("app/b.py", "import app.days\nfrom app import days\n", ""),
        (
            "app/c.py",
            "from .days import (\n    WEEK,\n    hour as h,\n)\n",
            "hour",
        ),
        (
            "app/d.py",
            "from .days import WEEK; from .day import day\n",
            "",
        ),
    ];
    let texts: Vec<_> = files.iter().map(|(file, text, _)| (*file, *text)).collect();
    team.repo.commit(&texts);
    team.repo.commit(&[
        ("src/day.ts", "export const day = 1;\n"),
        ("app/day.py", "day = 1\n"),
    ]);
    let decision = team.repo.gate(&["--base", &base]);
    let tasks = decision["tasks"].as_array().unwrap();
    for (file, text, names) in files {
        let rule = if file.ends_with(".py") { &python } else { &web };
        let found = tasks
            .iter()
            .find(|task| task["file"] == file && task["rule"] == rule["id"]);
        let path = if file.ends_with(".py") {
            "app/days.py"
        } else {
            "src/days.ts"
        };
        let evidence =
            format!("This takes {names} from {path}. A local rule keeps that to its own part.");
        let wanted = (!names.is_empty()).then_some(evidence.as_str());
        assert_eq!(
            found.and_then(|task| task["evidence"].as_str()),
            wanted,
            "{text}"
        );
    }
}
