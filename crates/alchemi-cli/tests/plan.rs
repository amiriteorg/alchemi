//! With the plan of a team, the gate also checks what its parts agreed on.
mod parts;

use parts::Repo;
use serde_json::{Value, json};
use std::fs;

const PRIVATE: &str = "parts.private-import";
const STUB: &str = "parts.open-stub";
const UNTESTED: &str = "parts.untested-contract";

const ROUTES: &str = "import type { Item } from '../item';\n\nexport function listRoutes(): Item[] {\n  throw new Error('listRoutes: not implemented, part api does this');\n}\n";
const ROUTES_DONE: &str = "import type { Item } from '../item';\nimport { save } from '../db/store';\n\nexport function listRoutes(): Item[] {\n  save({ id: 'a' });\n  return [{ id: 'a' }];\n}\n";
const ROUTES_TEST: &str = "import { listRoutes } from './routes';\n\ntest('lists', () => {\n  expect(listRoutes()).toHaveLength(1);\n});\n";
const STORE: &str = "import type { Item } from '../item';\n\nexport function save(item: Item): void {\n  throw new Error('Not implemented');\n}\n";
const STORE_DONE: &str = "import type { Item } from '../item';\nimport { pool } from './pool';\n\nexport function save(item: Item): void {\n  pool().push(item);\n}\n";
const STORE_TEST: &str = "import { save } from './store';\n\ntest('saves', () => {\n  expect(save({ id: 'a' })).toBe(undefined);\n});\n";

/// What a planner returns. The gate reads only what it needs from it.
fn plan() -> Value {
    json!({
        "split": true,
        "reason": "The parts share two functions and a type.",
        "contracts": [
            {"name": "Routes", "kind": "api", "files": ["src/api/routes.ts"], "shape": "listRoutes(): Item[]", "owner": "api"},
            {"name": "Store", "kind": "api", "files": ["src/db/store.ts"], "shape": "save(item: Item): void", "owner": "db"},
            {"name": "Item", "kind": "type", "files": ["src/item.ts"], "shape": "{ id: string }", "owner": "scaffold"}
        ],
        "parts": [
            {"id": "api", "title": "Routes", "scope": ["src/api/"], "provides": ["Routes"], "uses": ["Store", "Item"],
             "acceptance": ["It lists every route."], "tests": {"files": ["src/api/routes.test.ts"], "command": "npm test"}},
            {"id": "db", "title": "Store", "scope": ["src/db/"], "provides": ["Store"], "uses": ["Item"],
             "acceptance": ["It keeps an item."], "tests": {"files": ["src/db/store.test.ts"]}}
        ]
    })
}

struct Team {
    repo: Repo,
    base: String,
    scaffold: String,
}

impl Team {
    /// A base and what a scaffold adds to it.
    fn with(base: &[(&str, &str)], scaffold: &[(&str, &str)]) -> Self {
        let repo = Repo::new(base);
        let base = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["checkout", "-q", "-b", "scaffold"]);
        let scaffold = repo.commit(scaffold);
        Self {
            repo,
            base,
            scaffold,
        }
    }

    fn new() -> Self {
        let base = [
            (
                "src/db/pool.ts",
                "export function pool(): unknown[] {\n  return [];\n}\n",
            ),
            (
                "src/db/index.ts",
                "import { pool } from './pool';\n\nexport function open() {\n  return pool();\n}\n",
            ),
            ("src/db/index.test.ts", "import './index';\n"),
            (
                "src/app.ts",
                "import { open } from './db/index';\n\nexport function start() {\n  return open();\n}\n",
            ),
            ("src/app.test.ts", "import './app';\n"),
        ];
        let scaffold = [
            ("src/item.ts", "export interface Item {\n  id: string;\n}\n"),
            ("src/api/routes.ts", ROUTES),
            ("src/db/store.ts", STORE),
        ];
        Self::with(&base, &scaffold)
    }

    /// Put a part's work on its own branch, on top of what is there.
    fn deliver(&self, id: &str, files: &[(&str, &str)]) -> String {
        let list = self.repo.git(&["branch", "--list", id]);
        if list.is_empty() {
            self.repo.git(&["checkout", "-q", "-b", id, &self.scaffold]);
        } else {
            self.repo.git(&["checkout", "-q", id]);
        }
        self.repo.commit(files)
    }

    /// The question about one part.
    fn part(&self, id: &str, plan: &Value, prior: Option<&Value>) -> Value {
        let since = format!("scaffold={}", self.scaffold);
        let plan = plan.to_string();
        let mut args = vec!["--base", &self.base, "--head", id, "--owner", id];
        args.extend(["--since", &since, "--plan", &plan]);
        self.repo.follow(&args, prior)
    }

    /// Merge the parts and ask about the result.
    fn whole(&self, parts: &[&str], plan: &Value) -> Value {
        self.repo
            .git(&["checkout", "-q", "-B", "whole", &self.scaffold]);
        for part in parts {
            self.repo
                .git(&["merge", "-q", "--no-ff", "-m", "merge", part]);
        }
        self.ask(parts, plan)
    }

    fn ask(&self, parts: &[&str], plan: &Value) -> Value {
        self.again(parts, plan, None)
    }

    fn again(&self, parts: &[&str], plan: &Value, prior: Option<&Value>) -> Value {
        let mut origins = vec![format!("scaffold={}", self.scaffold)];
        origins.extend(parts.iter().map(|part| format!("{part}={part}")));
        let plan = plan.to_string();
        let mut args = vec!["--base", &self.base, "--head", "whole"];
        args.extend(["--owner", "integration", "--plan", &plan]);
        args.extend(origins.iter().flat_map(|origin| ["--origin", origin]));
        self.repo.follow(&args, prior)
    }
}

fn tasks(report: &Value) -> Vec<(&str, &str, &str, u64)> {
    let list = report["tasks"].as_array().unwrap().iter();
    list.map(|task| {
        let text = |key: &str| task[key].as_str().unwrap();
        let line = task["line"].as_u64().unwrap();
        (text("owner"), text("rule"), text("file"), line)
    })
    .collect()
}

/// The contracts that the tests of their part never run.
fn untested(report: &Value) -> Vec<(&str, &str)> {
    let list = tasks(report).into_iter().filter(|task| task.1 == UNTESTED);
    list.map(|(owner, _, file, _)| (owner, file)).collect()
}

/// The plan that the check of a task carries.
fn carried(task: &Value) -> Value {
    let words = task["check"].as_array().unwrap();
    let at = words.iter().position(|word| word == "--plan").unwrap();
    serde_json::from_str(words[at + 1].as_str().unwrap()).unwrap()
}

/// Run the command that a task names. It starts with "alchemi gate .".
fn check(team: &Team, task: &Value) -> i32 {
    let words: Vec<_> = task["check"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap())
        .collect();
    assert_eq!(&words[..3], ["alchemi", "gate", "."]);
    team.repo.raw(&words[3..], None).0
}

#[test]
fn a_team_that_keeps_to_its_plan_passes() {
    let team = Team::new();
    let plan = plan();
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
        ],
    );
    for id in ["api", "db"] {
        let report = team.part(id, &plan, None);
        assert_eq!(tasks(&report), [], "{report:#}");
    }
    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(whole["decision"], "passed", "{whole:#}");
    assert_eq!(whole["plan"].as_str().unwrap().len(), 64);
}

#[test]
fn a_part_that_reaches_into_another_one_is_told_so() {
    let team = Team::new();
    let plan = plan();
    // pool.ts is a file that only the other part ever used.
    let reaches = ROUTES_DONE.replace("{ save } from '../db/store'", "{ pool } from '../db/pool'");
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", &reaches),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", PRIVATE, "src/api/routes.ts", 2)]);
    let task = &report["tasks"][0];
    let evidence = task["evidence"].as_str().unwrap();
    assert!(evidence.contains("src/db/pool.ts"), "{evidence}");
    assert!(evidence.contains("`db`"), "{evidence}");
    assert_eq!(task["private"], json!({"file": "src/db/pool.ts"}));
    let action = task["action"].as_str().unwrap();
    assert!(action.starts_with("Use a contract"), "{action}");
    assert_eq!(check(&team, task), 1);

    // The whole shows the same finding, still as the part's own.
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
        ],
    );
    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(tasks(&whole), [("api", PRIVATE, "src/api/routes.ts", 2)]);
    assert_eq!(whole["tasks"][0]["id"], task["id"]);

    // The contract is the way in, and the evidence is kept.
    team.deliver("api", &[("src/api/routes.ts", ROUTES_DONE)]);
    let repaired = team.part("api", &plan, Some(&report));
    assert_eq!(repaired["decision"], "passed", "{repaired:#}");
    assert_eq!(repaired["closed"][0]["id"], task["id"]);
    assert_eq!(check(&team, task), 0);
}

#[test]
fn only_a_private_file_and_a_new_import_count() {
    let team = Team::new();
    let plan = plan();
    let import = |line: &str| format!("{line}\n{ROUTES_DONE}");
    for allowed in [
        // Others already used it before this change.
        "import { open } from '../db/index';",
        // Only a compiler reads this one, and it checks it.
        "import type { pool } from '../db/pool';",
        // Its own files and those that belong to nobody.
        "import { start } from '../app';",
    ] {
        team.deliver(
            "api",
            &[
                ("src/api/routes.ts", &import(allowed)),
                ("src/api/routes.test.ts", ROUTES_TEST),
            ],
        );
        let report = team.part("api", &plan, None);
        assert_eq!(tasks(&report), [], "{allowed}");
    }
    // A test may read what a test read before. Other code may not.
    let pool = "import { pool } from '../db/pool';";
    let base = [
        (
            "src/db/pool.ts",
            "export function pool() {\n  return [];\n}\n",
        ),
        ("src/db/store.ts", "export function save() {}\n"),
        ("test/pool.test.ts", "import '../src/db/pool';\n"),
    ];
    let old = Team::with(
        &base,
        &[
            ("src/item.ts", "export interface Item {}\n"),
            ("src/api/routes.ts", ROUTES),
        ],
    );
    old.deliver(
        "api",
        &[
            ("src/api/routes.ts", &import(pool)),
            ("src/api/routes.test.ts", &format!("{pool}\n{ROUTES_TEST}")),
        ],
    );
    // The base has the contract, so no scaffold made it common.
    let report = old.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", PRIVATE, "src/api/routes.ts", 1)]);
    let mut open = plan.clone();
    open["contracts"].as_array_mut().unwrap().remove(1);
    let report = old.part("api", &open, None);
    assert_eq!(tasks(&report).len(), 2, "{report:#}");

    // The same import of the owner itself, and the one the base already has.
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
            ("src/db/index.ts", "import { pool } from './pool';\n\nexport function open() {\n  return pool().length;\n}\n"),
        ],
    );
    assert_eq!(tasks(&team.part("db", &plan, None)), []);
}

#[test]
fn a_name_that_is_only_a_type_calls_nothing() {
    let rows = "export interface Row {\n  id: string;\n}\ntype Key = string;\nexport type { Key };\nexport class Table {}\nexport interface Table {}\nexport const first = 1;\nexport default interface Main {}\n";
    let team = Team::with(
        &[("src/db/rows.ts", rows)],
        &[
            ("src/item.ts", "export interface Item {}\n"),
            ("src/api/routes.ts", ROUTES),
        ],
    );
    let flagged = [("api", PRIVATE, "src/api/routes.ts", 1)];
    for (import, found) in [
        ("import { Row, Key as K } from '../db/rows';", &[][..]),
        ("export { Row } from '../db/rows';", &[]),
        ("import { Row, first } from '../db/rows';", &flagged),
        ("import { type Key, Row } from '../db/rows';", &[]),
        ("import { Table } from '../db/rows';", &flagged),
        ("import { gone } from '../db/rows';", &flagged),
        ("import * as rows from '../db/rows';", &flagged),
        ("import rows, { Row } from '../db/rows';", &flagged),
        ("export * from '../db/rows';", &flagged),
        ("import '../db/rows';", &flagged),
        ("import {} from '../db/rows';", &flagged),
        ("const rows = await import('../db/rows');", &flagged),
    ] {
        team.deliver(
            "api",
            &[
                (
                    "src/api/routes.ts",
                    &format!("{import}\nexport function listRoutes() {{\n  return [1];\n}}\n"),
                ),
                ("src/api/routes.test.ts", ROUTES_TEST),
            ],
        );
        assert_eq!(tasks(&team.part("api", &plan(), None)), found, "{import}");
    }
}

#[test]
fn tests_may_share_a_test_kit() {
    let kit = "export function store() {\n  return [];\n}\n";
    // No path says that this one helps tests, but its runner does.
    let start = "import { vi } from 'vitest';\n\nexport function start() {\n  return vi.fn();\n}\n";
    let team = Team::with(
        &[
            ("src/db/start.ts", start),
            ("src/db/testkit/store.ts", kit),
            ("src/db/store.ts", "export function save() {}\n"),
        ],
        &[("src/item.ts", "export interface Item {}\n")],
    );
    let import = "import { store } from '../db/testkit/store';\n";
    team.deliver(
        "api",
        &[
            (
                "src/api/routes.ts",
                "export function listRoutes() {\n  return [1];\n}\n",
            ),
            ("src/api/routes.test.ts", &format!("{import}{ROUTES_TEST}")),
            (
                "src/api/start.test.ts",
                "import { start } from '../db/start';\n\ntest('starts', start);\n",
            ),
            ("src/api/fakeRoutes.ts", import),
        ],
    );
    let report = team.part("api", &plan(), None);
    assert!(
        tasks(&report).iter().all(|task| task.1 != PRIVATE),
        "{report:#}"
    );
    // The application has no business there.
    team.deliver(
        "api",
        &[(
            "src/api/routes.ts",
            &format!("{import}\nexport const listRoutes = () => store();\n"),
        )],
    );
    let report = team.part("api", &plan(), None);
    assert!(
        tasks(&report).contains(&("api", PRIVATE, "src/api/routes.ts", 1)),
        "{report:#}"
    );
}

#[test]
fn what_a_package_exports_is_not_private() {
    let store = "export function save() {\n  return 1;\n}\n";
    let team = Team::with(
        &[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            (
                "packages/api/package.json",
                r#"{"name":"@s/api","dependencies":{"@s/db":"workspace:*"}}"#,
            ),
            (
                "packages/db/package.json",
                r#"{"name":"@s/db","exports":{".":"./src/store.ts","./pool":"./src/pool.ts"}}"#,
            ),
            (
                "packages/db/src/pool.ts",
                "export function pool() {\n  return [];\n}\n",
            ),
        ],
        &[("docs/a.ts", "export const a = 1;\n")],
    );
    let plan = json!({
        "contracts": [{"files": ["packages/db/src/store.ts"], "owner": "db"}],
        "parts": [
            {"id": "api", "scope": ["packages/api/"]},
            {"id": "db", "scope": ["packages/db/"], "tests": {"files": ["packages/db/test/store.test.ts"]}}
        ]
    });
    // The name of the package leads to the contract, so this test runs it.
    team.deliver("db", &[
        ("packages/db/src/store.ts", store),
        ("packages/db/package.json", r#"{"name":"@s/db","exports":{".":"./src/store.ts","./pool":"./src/pool.ts"},"devDependencies":{"@s/db":"workspace:*"}}"#),
        ("packages/db/test/store.test.ts", "import { save } from '@s/db';\n\ntest('saves', () => {\n  expect(save()).toBe(1);\n});\n"),
    ]);
    assert_eq!(tasks(&team.part("db", &plan, None)), []);
    let test = ("packages/api/src/a.test.ts", "import './a';\n");
    for (import, found) in [
        ("@s/db/pool", vec![]),
        (
            "../../db/src/pool",
            vec![("api", PRIVATE, "packages/api/src/a.ts", 1)],
        ),
    ] {
        let code =
            format!("import {{ pool }} from '{import}';\n\nexport const a = () => pool();\n");
        team.deliver("api", &[("packages/api/src/a.ts", &code), test]);
        assert_eq!(tasks(&team.part("api", &plan, None)), found, "{import}");
    }
}

#[test]
fn a_private_file_stays_private_under_another_name() {
    let store = |name: &str| format!("export function {name}() {{\n  return 1;\n}}\n");
    let settings = r#"{"compilerOptions":{"baseUrl":".","paths":{
        "@/*":["./packages/*"],
        "pool":["./packages/db/src/pool.ts"]
    }}}"#;
    let team = Team::with(
        &[
            ("tsconfig.json", settings),
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            (
                "packages/api/package.json",
                r#"{"name":"api","dependencies":{"db":"workspace:*","log":"workspace:*"}}"#,
            ),
            (
                "packages/db/package.json",
                r#"{"name":"db","exports":{".":"./src/pool.ts","./*":"./src/*.ts"}}"#,
            ),
            ("packages/db/src/pool.ts", &store("pool")),
            (
                "packages/log/package.json",
                r#"{"name":"log","main":"src/log.ts"}"#,
            ),
            ("packages/log/src/log.ts", &store("log")),
        ],
        &[("docs/a.ts", "export const a = 1;\n")],
    );
    let plan = json!({
        "contracts": [{"files": ["packages/api/src/a.ts"], "owner": "api"}],
        "parts": [
            {"id": "api", "scope": ["packages/api/"]},
            {"id": "db", "scope": ["packages/db/", "packages/log/"]}
        ]
    });
    let test = ("packages/api/src/a.test.ts", "import './a';\n");
    for (import, private) in [
        // Each of these is only another way to write a path.
        ("import { pool } from '@/db/src/pool';", true),
        ("import { pool } from 'packages/db/src/pool';", true),
        ("import { pool } from 'db/pool';", true),
        ("import { log } from 'log/src/log';", true),
        // Here somebody chose this one file for everybody.
        ("import { pool } from 'pool';", false),
        ("import { pool } from 'db';", false),
        ("import { log } from 'log';", false),
        // Types call nothing, and nobody knows what else this is.
        ("import type { pool } from '@/db/src/pool';", false),
        ("import { pool } from '@/db/src/gone';", false),
        ("import { pool } from 'react';", false),
    ] {
        let code = format!("{import}\n\nexport function a() {{\n  return 1;\n}}\n");
        team.deliver("api", &[("packages/api/src/a.ts", &code), test]);
        let report = team.part("api", &plan, None);
        let expected = [("api", PRIVATE, "packages/api/src/a.ts", 1)];
        let expected = &expected[..usize::from(private)];
        assert_eq!(tasks(&report), expected, "{import}");
    }
}

#[test]
fn the_integration_may_join_the_parts() {
    let team = Team::new();
    let plan = plan();
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
            (
                "src/db/metrics.ts",
                "export function measure() {\n  return 1;\n}\n",
            ),
            ("src/db/metrics.test.ts", "import './metrics';\n"),
        ],
    );
    team.whole(&["api", "db"], &plan);
    team.repo.commit(&[(
        "src/api/routes.ts",
        &format!("import {{ measure }} from '../db/metrics';\n{ROUTES_DONE}\nmeasure();\n"),
    )]);
    let report = team.ask(&["api", "db"], &plan);
    assert_eq!(tasks(&report), [], "{report:#}");
}

#[test]
fn a_stub_belongs_to_the_part_that_promised_it() {
    let team = Team::new();
    let plan = plan();
    // The scaffold is meant to hold stubs. Nobody has delivered yet.
    let args = [
        "--base", &team.base, "--head", "scaffold", "--owner", "scaffold",
    ];
    let plain = team.repo.gate(&args);
    let stubs = |report: &Value| {
        let rules = tasks(report).into_iter().map(|task| task.1.to_owned());
        rules
            .filter(|rule| rule.contains("stub"))
            .collect::<Vec<_>>()
    };
    assert_eq!(stubs(&plain), ["quality.stub"]);
    let text = plan.to_string();
    let planned = [&args[..], &["--plan", &text]].concat();
    let planned = team.repo.gate(&planned);
    assert!(stubs(&planned).is_empty());
    // It stays visible that this is not finished.
    assert_eq!(planned["waiting"], json!({"api": 1, "db": 1}));
    let reason = planned["reason"].as_str().unwrap();
    assert!(reason.contains("2 left to other parts"), "{reason}");

    // One part delivers its tests and forgets the function.
    team.deliver("api", &[("src/api/routes.test.ts", ROUTES_TEST)]);
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
        ],
    );
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", STUB, "src/api/routes.ts", 4)]);
    let task = &report["tasks"][0];
    assert_eq!(check(&team, task), 1);
    // It is not the other part's problem, though the file is on its branch.
    let other = team.part("db", &plan, None);
    assert_eq!(tasks(&other), []);
    assert_eq!(other["waiting"], json!({"api": 1}));
    // On the whole it still is the first part's, not the scaffold's.
    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(tasks(&whole), [("api", STUB, "src/api/routes.ts", 4)]);
    assert_eq!(whole["tasks"][0]["id"], task["id"]);
    assert_eq!(whole["owners"]["api"], 1);
    assert_eq!(whole["owners"]["scaffold"], 0);

    team.deliver("api", &[("src/api/routes.ts", ROUTES_DONE)]);
    let repaired = team.part("api", &plan, Some(&whole));
    assert_eq!(repaired["decision"], "passed", "{repaired:#}");
    assert_eq!(repaired["closed"][0]["id"], task["id"]);
    assert_eq!(check(&team, task), 0);
}

#[test]
fn a_part_that_was_asked_about_its_stub_is_not_asked_again() {
    let team = Team::new();
    let plan = plan();
    let first = team.deliver("api", &[("src/api/routes.test.ts", ROUTES_TEST)]);
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", STUB, "src/api/routes.ts", 4)]);
    // The next step only answers for what is new since then.
    team.deliver("api", &[("src/api/routes.test.ts", "import './routes';\n")]);
    let plan = plan.to_string();
    let since = format!("api={first}");
    let origin = format!("scaffold={}", team.scaffold);
    let report = team.repo.gate(&[
        "--base", &team.base, "--head", "api", "--owner", "next", "--plan", &plan, "--origin",
        &origin, "--since", &since,
    ]);
    assert_eq!(report["decision"], "passed", "{report:#}");
    assert_eq!(report["changed"], json!([]));
    assert_eq!(report["waiting"], json!({"db": 1}));
}

#[test]
fn a_part_that_stands_in_for_its_own_contract_did_not_test_it() {
    let team = Team::new();
    let plan = plan();
    let mocked = "import { page } from './page';\n\nvi.mock('./routes', () => ({ listRoutes: () => [] }));\n\ntest('shows a page', () => {\n  expect(page()).toBe(0);\n});\n";
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/page.ts", "import { listRoutes } from './routes';\n\nexport function page() {\n  return listRoutes().length;\n}\n"),
            ("src/api/routes.test.ts", mocked),
        ],
    );
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", UNTESTED, "src/api/routes.ts", 1)]);
    let task = &report["tasks"][0];
    assert_eq!(check(&team, task), 1);
    // Another part that tests against a stand-in says nothing about this one.
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
        ],
    );
    assert_eq!(tasks(&team.part("db", &plan, None)), []);
    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(tasks(&whole), [("api", UNTESTED, "src/api/routes.ts", 1)]);
    assert_eq!(whole["tasks"][0]["id"], task["id"]);

    // It is the same finding when the first line of the file changes.
    team.deliver(
        "api",
        &[("src/api/routes.ts", &format!("// Routes\n{ROUTES_DONE}"))],
    );
    let moved = team.part("api", &plan, Some(&report));
    assert_eq!(tasks(&moved), [("api", UNTESTED, "src/api/routes.ts", 1)]);
    assert_eq!(moved["tasks"][0]["id"], task["id"]);
    assert_eq!(moved["closed"], json!([]));

    // Any test of the part will do, wherever it is in its scope.
    team.deliver("api", &[("src/api/more.spec.ts", ROUTES_TEST)]);
    let repaired = team.part("api", &plan, Some(&report));
    assert_eq!(repaired["decision"], "passed", "{repaired:#}");
    assert_eq!(repaired["closed"][0]["id"], task["id"]);
}

#[test]
fn a_contract_without_any_test_is_one_finding() {
    let app = [("src/app.ts", "export const app = 1;\n")];
    let team = Team::with(&app, &[("docs/store.md", "How to store an item.\n")]);
    team.deliver(
        "db",
        &[(
            "src/db/store.ts",
            "export function save() {\n  return 1;\n}\n",
        )],
    );
    let args = ["--base", &team.base, "--head", "db", "--owner", "db"];
    let plain = team.repo.gate(&args);
    assert_eq!(
        tasks(&plain),
        [("db", "testing.no-import", "src/db/store.ts", 1)]
    );
    let report = team.part("db", &plan(), None);
    assert_eq!(tasks(&report), [("db", UNTESTED, "src/db/store.ts", 1)]);

    // Vitest can also run tests that are in the file itself.
    let inside = "export function save() {\n  return 1;\n}\n\nif (import.meta.vitest) {\n  import.meta.vitest.test('saves', () => {});\n}\n";
    team.deliver("db", &[("src/db/store.ts", inside)]);
    let report = team.part("db", &plan(), None);
    let rules: Vec<_> = tasks(&report).into_iter().map(|task| task.1).collect();
    assert!(!rules.contains(&UNTESTED), "{rules:?}");
    let alone = "export function save() {\n  return 1;\n}\n";
    team.deliver("db", &[("src/db/store.ts", alone)]);

    // A contract can have more than one file. It is still one contract.
    let mut wide = plan();
    wide["contracts"][1]["files"] = json!(["src/db/store.ts", "src/db/disk.ts"]);
    let disk = "export function write() {\n  return 2;\n}\n";
    team.deliver("db", &[("src/db/disk.ts", disk)]);
    let report = team.part("db", &wide, None);
    assert_eq!(tasks(&report), [("db", UNTESTED, "src/db/disk.ts", 1)]);
    // A test of one half leaves the other to the ordinary rule.
    team.deliver("db", &[("src/db/store.test.ts", STORE_TEST)]);
    let report = team.part("db", &wide, None);
    assert_eq!(
        tasks(&report),
        [("db", "testing.no-import", "src/db/disk.ts", 1)]
    );
}

#[test]
fn a_plan_changes_nothing_but_its_own_rules() {
    let team = Team::new();
    let other = json!({"parts": [{"id": "docs", "scope": ["docs/"]}]});
    let page = "export const page = () => {\n  debugger;\n};\n";
    team.deliver(
        "api",
        &[
            ("src/api/routes.test.ts", ROUTES_TEST),
            ("src/api/page.ts", page),
        ],
    );
    let since = format!("scaffold={}", team.scaffold);
    let args = [
        "--base", &team.base, "--head", "api", "--owner", "api", "--since", &since,
    ];
    let mut plain = team.repo.gate(&args);
    let text = other.to_string();
    let mut planned = team.repo.gate(&[&args[..], &["--plan", &text]].concat());
    assert!(plain.get("plan").is_none());
    let digest = planned.as_object_mut().unwrap().remove("plan");
    assert!(digest.is_some());
    // This plan has nobody for the two placeholders of the scaffold.
    let waiting = planned.as_object_mut().unwrap().remove("waiting");
    assert_eq!(waiting, Some(json!({"scaffold": 2})));
    let reason = planned["reason"].as_str().unwrap();
    planned["reason"] = json!(reason.replace(", 2 left to other parts", ""));
    // The rules that a plan can overrule ask again with the same one.
    for task in planned["tasks"].as_array_mut().unwrap() {
        if task["rule"] == "alchemi.quality.debugger" {
            continue;
        }
        let check = task["check"].as_array_mut().unwrap();
        let given: Value = serde_json::from_str(check.pop().unwrap().as_str().unwrap()).unwrap();
        assert_eq!(
            (check.pop().unwrap(), given),
            (json!("--plan"), other.clone())
        );
    }
    assert_eq!(plain.take(), planned);
}

#[test]
fn a_check_asks_with_the_plan_that_found_it() {
    let team = Team::with(
        &[("src/db/store.ts", STORE)],
        &[("docs/a.md", "How to store an item.\n")],
    );
    let plan = plan();
    // The stub moves into a fake. Without the plan it is the old one.
    let done = "export function save() {\n  return 1;\n}\n";
    for store in [&STORE.replace("save(", "load("), done] {
        let moved = [("src/db/fakeStore.ts", STORE), ("src/db/store.ts", store)];
        team.deliver("db", &moved);
        let report = team.part("db", &plan, None);
        let fake = ("db", "quality.stub", "src/db/fakeStore.ts", 4);
        let at = tasks(&report).iter().position(|task| *task == fake);
        let task = &report["tasks"][at.unwrap_or_else(|| panic!("{report:#}"))];
        assert_eq!(check(&team, task), 1, "{store}");
        team.deliver("db", &[("src/db/fakeStore.ts", "")]);
        assert_eq!(check(&team, task), 0, "{store}");
    }
}

#[test]
fn a_plan_can_be_a_file_that_nobody_can_change_from_inside() {
    let team = Team::new();
    let plan = plan();
    team.deliver("api", &[("src/api/routes.test.ts", ROUTES_TEST)]);
    let args = ["--base", &team.base, "--head", "api", "--owner", "api"];
    let ask = |plan: &str| {
        team.repo
            .raw(&[&args[..], &["--plan", plan]].concat(), None)
    };
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("plan.json");
    fs::write(&file, format!("{plan:#}\n")).unwrap();
    let inline = ask(&plan.to_string());
    assert_eq!(inline.0, 1);
    assert_eq!(ask(file.to_str().unwrap()), inline);

    let inside = team.repo.path().join("plan.json");
    fs::write(&inside, plan.to_string()).unwrap();
    let refused = |plan: &str, why: &str| {
        let (code, out, err) = ask(plan);
        assert_eq!((code, out.as_str()), (2, ""), "{why}");
        assert!(err.contains(why), "{why}: {err}");
    };
    refused(inside.to_str().unwrap(), "inside the project");
    refused("missing.json", "cannot open the plan");
    refused("{", "the plan is not valid");
    for (change, why) in [
        (json!({"parts": []}), "no parts"),
        (json!({"parts": [{"id": "a"}]}), "scope"),
        (json!({"parts": [{"id": "a b", "scope": ["x/"]}]}), "owner"),
        (json!({"parts": [{"id": "a", "scope": ["../x"]}]}), "path"),
        (json!({"parts": [{"id": "a", "scope": ["/x"]}]}), "path"),
        (
            json!({"parts": [{"id": "a", "scope": ["x/"]}], "contracts": [{"files": ["../y.ts"], "owner": "a"}]}),
            "path",
        ),
        (
            json!({"parts": [{"id": "a", "scope": ["x/"]}], "contracts": [{"files": ["y.ts"], "owner": "?"}]}),
            "contract of",
        ),
        (
            json!({"parts": [{"id": "a", "scope": ["x/"]}, {"id": "a", "scope": ["y/"]}]}),
            "twice",
        ),
        (
            json!({"parts": [{"id": "a", "scope": ["x/"]}, {"id": "b", "scope": ["x/y.ts"]}]}),
            "both",
        ),
        (
            json!({"parts": [{"id": "a", "scope": ["x/y/"]}, {"id": "b", "scope": ["x/"]}]}),
            "both",
        ),
        (
            json!({"parts": [{"id": "a", "scope": ["x/"]}], "contracts": [{"files": ["x/y.ts"], "owner": "a"}, {"files": ["z.ts", "x/"], "owner": "b"}]}),
            r#""x/y.ts" in contracts of both "a" and "b""#,
        ),
    ] {
        refused(&change.to_string(), why);
    }
    // One owner can promise a file twice.
    let twice = json!({"parts": plan["parts"], "contracts": [{"files": ["src/item.ts", "src/api/"], "owner": "api"}, {"files": ["src/item.ts"], "owner": "api"}]});
    assert_eq!(ask(&twice.to_string()).0, 1);
}

#[test]
fn an_earlier_finding_of_another_plan_is_not_followed() {
    let team = Team::new();
    let plan = plan();
    team.deliver("api", &[("src/api/routes.test.ts", ROUTES_TEST)]);
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report).len(), 1);
    // Now nobody promised that file.
    let mut other = plan.clone();
    other["contracts"].as_array_mut().unwrap().remove(0);
    other["parts"][0]["scope"] = json!(["src/web/"]);
    let stale = |next: &Value, prior: &Value| {
        assert_eq!(next["closed"], json!([]), "{next:#}");
        assert_eq!(next["stale"][0]["id"], prior["tasks"][0]["id"]);
        assert_eq!(next["stale"][0]["why"], "the plan changed");
    };
    stale(&team.part("api", &other, Some(&report)), &report);
    // The same without any plan, and with the first one.
    let args = ["--base", &team.base, "--head", "api", "--owner", "api"];
    let plain = team.repo.follow(&args, Some(&report));
    stale(&plain, &report);
    let placeholder = plain["tasks"].as_array().unwrap().iter();
    let ordinary = placeholder.filter(|task| task["rule"] == "quality.stub");
    let prior = json!({"version": 1, "baseCommit": plain["baseCommit"], "headCommit": plain["headCommit"],
        "tasks": ordinary.collect::<Vec<_>>(), "accepted": []});
    stale(&team.part("api", &plan, Some(&prior)), &prior);
    // Another plan explains nothing about any other rule.
    team.deliver(
        "api",
        &[(
            "src/api/log.ts",
            "export function log() {\n  debugger;\n}\n",
        )],
    );
    let mut prior = team.repo.gate(&args);
    let mut list = prior["tasks"].as_array().unwrap().clone();
    list.retain(|task| task["rule"] == "alchemi.quality.debugger");
    assert_eq!(list.len(), 1);
    list[0]["seen"]["line"] = json!(1);
    list[0].as_object_mut().unwrap().remove("origin");
    prior["tasks"] = json!(list);
    let text = plan.to_string();
    let words = [&args[..], &["--plan", &text, "--prior", "-"]].concat();
    let (code, out, err) = team.repo.raw(&words, Some(&prior));
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("does not match its commit"), "{err}");
}

#[test]
fn whoever_writes_a_placeholder_answers_for_it() {
    let team = Team::new();
    let plan = plan();
    let stub = "\nexport function later() {\n  throw new Error('TODO: later');\n}\n";
    // One part puts a placeholder into the contract of another one.
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
            ("src/api/routes.ts", &format!("{ROUTES}{stub}")),
        ],
    );
    let report = team.part("db", &plan, None);
    assert_eq!(tasks(&report), [("db", STUB, "src/api/routes.ts", 8)]);
    assert_eq!(check(&team, &report["tasks"][0]), 1);
    // So does whoever joins them, but only for what is new there.
    team.deliver("db", &[("src/api/routes.ts", ROUTES)]);
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(tasks(&whole), [], "{whole:#}");
    team.repo
        .commit(&[("src/api/routes.ts", &format!("{ROUTES_DONE}{stub}"))]);
    let whole = team.ask(&["api", "db"], &plan);
    assert_eq!(
        tasks(&whole),
        [("integration", STUB, "src/api/routes.ts", 10)]
    );
    assert_eq!(check(&team, &whole["tasks"][0]), 1);
}

#[test]
fn whoever_joins_the_parts_finishes_what_no_part_has_to_write() {
    let item = "export interface Item {\n  id: string;\n}\n\nexport function show(item: Item): string {\n  throw new Error('show is not implemented');\n}\n";
    let start = "import { listRoutes } from './api/routes';\n\nexport function start() {\n  throw new Error('start is not implemented yet');\n}\n\nexport function stop() {\n  throw new Error('This server never stops');\n}\n";
    let pool = "export function pool(): unknown[] {\n  return [];\n}\n";
    let team = Team::with(
        &[("src/db/pool.ts", pool)],
        &[
            ("src/item.ts", item),
            ("src/item.test.ts", "import './item';\n"),
            ("src/start.ts", start),
            ("src/start.test.ts", "import './start';\n"),
            ("src/api/routes.ts", ROUTES),
            ("src/db/store.ts", STORE),
        ],
    );
    let plan = plan();
    let text = plan.to_string();
    let args = [
        "--base", &team.base, "--head", "scaffold", "--owner", "scaffold", "--plan", &text,
    ];
    let scaffold = team.repo.gate(&args);
    let stubs = |report: &Value| {
        let stubs = tasks(report).into_iter().filter(|task| task.1 == STUB);
        stubs.count()
    };
    assert_eq!(stubs(&scaffold), 0, "{scaffold:#}");
    let open = json!({"api": 1, "db": 1, "scaffold": 2});
    assert_eq!(scaffold["waiting"], open);

    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
        ],
    );
    let part = team.part("api", &plan, None);
    assert_eq!(tasks(&part), [], "{part:#}");
    assert_eq!(part["waiting"], json!({"db": 1, "scaffold": 2}));
    // One of the parts is still missing.
    let half = team.whole(&["api"], &plan);
    assert_eq!(stubs(&half), 0, "{half:#}");
    assert_eq!(half["waiting"], json!({"db": 1, "scaffold": 2}));

    let whole = team.whole(&["api", "db"], &plan);
    assert_eq!(
        tasks(&whole),
        [
            ("integration", STUB, "src/item.ts", 6),
            ("integration", STUB, "src/start.ts", 4)
        ]
    );
    assert!(whole.get("waiting").is_none(), "{whole:#}");
    for task in whole["tasks"].as_array().unwrap() {
        assert_eq!(task["title"], "Nobody finished a placeholder");
        assert_eq!(check(&team, task), 1);
    }
    let nobody = json!([{"id": "api", "scope": []}]);
    assert_eq!(
        carried(&whole["tasks"][0]),
        json!({"contracts": [{"files": ["src/item.ts"], "owner": "scaffold"}], "parts": nobody})
    );
    assert_eq!(carried(&whole["tasks"][1]), json!({"parts": nobody}));

    let from = format!("scaffold={}", team.scaffold);
    let args = [
        "--base",
        &team.base,
        "--head",
        "whole",
        "--owner",
        "integration",
        "--plan",
        &text,
        "--origin",
        &from,
        "--origin",
        "api=api",
        "--origin",
        "db=db",
    ];
    // The last part does not join the others, even on top of them.
    let last = [&args[..4], &["--owner", "db"], &args[6..args.len() - 2]].concat();
    let last = team.repo.gate(&last);
    assert_eq!(tasks(&last), [], "{last:#}");
    assert_eq!(last["waiting"], json!({"scaffold": 2}));
    // A run that lists only one part has to leave them open again.
    let less = team.repo.follow(&args[..args.len() - 2], Some(&whole));
    assert_eq!(less["closed"], json!([]), "{less:#}");
    for n in [0, 1] {
        assert_eq!(less["stale"][n]["id"], whole["tasks"][n]["id"]);
        let why = less["stale"][n]["why"].as_str().unwrap();
        assert!(why.starts_with("it waits for a part"), "{why}");
    }

    // The others were promised the first one.
    team.repo.commit(&[
        ("src/item.ts", "export interface Item {\n  id: string;\n}\n"),
        ("src/start.ts", "export const started = 1;\n"),
    ]);
    let after = team.repo.follow(&args, Some(&whole));
    assert_eq!(tasks(&after), [("integration", STUB, "src/item.ts", 6)]);
    assert_eq!(after["tasks"][0]["state"], "refused");
    assert_eq!(after["closed"][0]["id"], whole["tasks"][1]["id"]);
    team.repo.commit(&[("src/item.ts", "export interface Item {\n  id: string;\n}\n\nexport function show(item: Item): string {\n  return item.id;\n}\n")]);
    let done = team.repo.follow(&args, Some(&after));
    assert_eq!(done["decision"], "passed", "{done:#}");
    assert_eq!(check(&team, &whole["tasks"][0]), 0);
}

#[test]
fn a_part_answers_for_a_placeholder_outside_of_its_scope() {
    let team = Team::new();
    let plan = plan();
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
            // It may use its own files wherever it works.
            ("src/db/own.ts", "export const own = 1;\n"),
            (
                "src/tools.ts",
                "import { own } from './db/own';\n\nexport function later() {\n  own.toFixed();\n  throw new Error('later is not implemented');\n}\n",
            ),
            ("src/tools.test.ts", "import './tools';\n"),
        ],
    );
    let report = team.part("db", &plan, None);
    assert_eq!(tasks(&report), [("db", STUB, "src/tools.ts", 5)]);
    assert_eq!(check(&team, &report["tasks"][0]), 1);
    let whole = team.whole(&["db"], &plan);
    assert_eq!(tasks(&whole)[1], ("db", STUB, "src/tools.ts", 5));
    assert_eq!(whole["tasks"][1]["id"], report["tasks"][0]["id"]);
}

#[test]
fn a_function_that_only_fails_counts_as_long_as_the_scaffold_wrote_it() {
    let quiet = ROUTES.replace(
        "listRoutes: not implemented, part api does this",
        "the api part writes this",
    );
    let team = Team::with(
        &[("src/app.ts", "export const app = 1;\n")],
        &[
            ("src/item.ts", "export interface Item {\n  id: string;\n}\n"),
            ("src/api/routes.ts", &quiet),
        ],
    );
    let plan = plan();
    let own = "import type { Item } from '../item';\n\nexport function listRoutes(): Item[] {\n  throw new Error('Routes are not part of this edition');\n}\n";
    team.deliver("api", &[("src/api/routes.test.ts", ROUTES_TEST)]);
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", STUB, "src/api/routes.ts", 4)]);
    let evidence = report["tasks"][0]["evidence"].as_str().unwrap();
    assert!(evidence.contains("only fails"), "{evidence}");
    assert_eq!(check(&team, &report["tasks"][0]), 1);
    assert_eq!(
        carried(&report["tasks"][0]),
        json!({"contracts": [{"files": ["src/api/routes.ts"], "owner": "api"}],
            "parts": [{"id": "api", "scope": []}]})
    );
    // The part decided that this is what it should do.
    team.deliver("api", &[("src/api/routes.ts", own)]);
    let decided = team.part("api", &plan, Some(&report));
    assert_eq!(decided["decision"], "passed", "{decided:#}");
    assert_eq!(decided["closed"][0]["id"], report["tasks"][0]["id"]);
    assert_eq!(check(&team, &report["tasks"][0]), 0);
}

#[test]
fn a_check_finds_a_failing_function_that_no_contract_names() {
    let quiet = "export function size(): number {\n  throw new Error('db writes this');\n}\n";
    let team = Team::with(
        &[("src/app.ts", "export const app = 1;\n")],
        &[("src/db/size.ts", quiet)],
    );
    let plan = plan();
    team.deliver("db", &[("src/db/size.test.ts", "import './size';\n")]);
    let report = team.part("db", &plan, None);
    assert_eq!(tasks(&report), [("db", STUB, "src/db/size.ts", 2)]);
    let task = &report["tasks"][0];
    assert_eq!(
        carried(task),
        json!({"parts": [{"id": "db", "scope": ["src/db/size.ts"]}]})
    );
    assert_eq!(check(&team, task), 1);
}

#[test]
fn deleting_a_promised_function_does_not_finish_it() {
    let team = Team::new();
    let plan = plan();
    team.deliver("api", &[("src/api/routes.test.ts", "import { all } from './routes';\n\ntest('all', () => {\n  expect(all()).toEqual([]);\n});\n")]);
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [("api", STUB, "src/api/routes.ts", 4)]);
    team.deliver(
        "api",
        &[(
            "src/api/routes.ts",
            "export function all() {\n  return [];\n}\n",
        )],
    );
    let refused = team.part("api", &plan, Some(&report));
    let task = &refused["tasks"][0];
    assert_eq!(
        (&task["id"], &task["state"]),
        (&report["tasks"][0]["id"], &json!("refused"))
    );
    assert_eq!(
        task["tampered"],
        json!([{"file": "src/api/routes.ts", "line": 3, "what": "lost a name that other parts rely on"}])
    );
    assert_eq!(check(&team, task), 1);
    // Another file can hold the code.
    team.deliver("api", &[
        ("src/api/list.ts", "export function listRoutes() {\n  return [{ id: 'a' }];\n}\n"),
        ("src/api/routes.ts", "export { listRoutes } from './list';\n\nexport function all() {\n  return [];\n}\n"),
    ]);
    let closed = team.part("api", &plan, Some(&refused));
    assert_eq!(closed["decision"], "passed", "{closed:#}");
    assert_eq!(check(&team, task), 0);
}

#[test]
fn a_part_may_delete_a_placeholder_that_nobody_was_promised() {
    let team = Team::new();
    let plan = plan();
    let helper = "export function later() {\n  throw new Error('TODO');\n}\n";
    team.deliver(
        "db",
        &[
            ("src/db/store.ts", STORE_DONE),
            ("src/db/store.test.ts", STORE_TEST),
            ("src/db/helper.ts", helper),
            ("src/db/helper.test.ts", "import './helper';\n"),
        ],
    );
    let report = team.part("db", &plan, None);
    assert_eq!(tasks(&report), [("db", STUB, "src/db/helper.ts", 2)]);
    team.deliver("db", &[("src/db/helper.ts", "export const limit = 1;\n")]);
    let closed = team.part("db", &plan, Some(&report));
    assert_eq!(closed["decision"], "passed", "{closed:#}");
}

#[test]
fn a_stand_in_inside_a_test_is_no_placeholder() {
    let team = Team::new();
    let fake = format!(
        "{ROUTES_TEST}\nconst store = {{\n  save() {{\n    throw new Error('not implemented');\n  }},\n}};\n"
    );
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", &fake),
        ],
    );
    let report = team.part("api", &plan(), None);
    assert!(
        tasks(&report).iter().all(|task| task.1 != STUB),
        "{report:#}"
    );
}

#[test]
fn a_test_kit_can_hold_functions_that_nobody_wrote() {
    let team = Team::new();
    let fake = "export const store = {\n  save() {\n    throw new Error('not implemented in this fake');\n  },\n};\n";
    let files = [
        "src/db/testkit/store.ts",
        "src/db/fakeStore.ts",
        "src/db/store.mock.ts",
    ];
    let done = [
        ("src/db/store.ts", STORE_DONE),
        ("src/db/store.test.ts", STORE_TEST),
    ];
    team.deliver("db", &done);
    for file in files {
        team.deliver("db", &[(file, fake)]);
    }
    let report = team.part("db", &plan(), None);
    assert!(
        tasks(&report).iter().all(|task| !task.1.contains("stub")),
        "{report:#}"
    );
    // Unless the others were promised this one.
    let mut other = plan();
    let promised = json!({"files": [files[1]], "owner": "db"});
    other["contracts"].as_array_mut().unwrap().push(promised);
    let report = team.part("db", &other, None);
    let found = tasks(&report);
    assert!(found.contains(&("db", STUB, files[1], 3)), "{found:?}");
    // It needs no tests of its own when it is finished.
    let done = "export const store = {\n  save() {\n    return 1;\n  },\n};\n";
    team.deliver("db", &[(files[1], done)]);
    let report = team.part("db", &other, None);
    let rules: Vec<_> = tasks(&report).into_iter().map(|task| task.1).collect();
    assert!(
        !rules.contains(&STUB) && !rules.contains(&UNTESTED),
        "{rules:?}"
    );
}

#[test]
fn an_abstract_class_is_a_contract_and_not_a_placeholder() {
    let base =
        "export class Store {\n  save(): void {\n    throw new Error('not implemented');\n  }\n}\n";
    let team = Team::with(
        &[("src/app.ts", "export const app = 1;\n")],
        &[("src/db/store.ts", base)],
    );
    let plan = plan();
    // Nobody extends it yet, so it still waits for its part.
    let args = [
        "--base",
        &team.base,
        "--head",
        "scaffold",
        "--owner",
        "scaffold",
        "--plan",
        &plan.to_string(),
    ];
    assert_eq!(team.repo.gate(&args)["waiting"], json!({"db": 1}));
    team.deliver("db", &[
        ("src/db/list.ts", "import { Store } from './store';\n\nexport const all = (one: Store) => [one];\n"),
        ("src/db/list.test.ts", "import './list';\n"),
        ("src/db/memory.ts", "import { Store } from './store';\n\nexport class Memory extends Store {\n  items = 0;\n  override save() {\n    this.items += 1;\n  }\n}\n"),
        ("src/db/store.test.ts", "import { Memory } from './memory';\n\ntest('saves', () => {\n  const store = new Memory();\n  store.save();\n  expect(store.items).toBe(1);\n});\n"),
    ]);
    let report = team.part("db", &plan, None);
    assert_eq!(tasks(&report), [], "{report:#}");
    // One that says so itself needs no other class.
    let team = Team::with(
        &[("src/app.ts", "export const app = 1;\n")],
        &[(
            "src/db/store.ts",
            &base.replace("export class", "export abstract class"),
        )],
    );
    let args = [
        "--base",
        &team.base,
        "--head",
        "scaffold",
        "--owner",
        "scaffold",
        "--plan",
        &plan.to_string(),
    ];
    let report = team.repo.gate(&args);
    assert!(report.get("waiting").is_none(), "{report:#}");
    assert!(
        tasks(&report).iter().all(|task| !task.1.contains("stub")),
        "{report:#}"
    );
}

#[test]
fn an_old_placeholder_is_not_new_because_there_is_a_plan() {
    let old = [
        ("src/item.ts", "export interface Item {\n  id: string;\n}\n"),
        ("src/api/routes.ts", ROUTES),
    ];
    let team = Team::with(&old, &[("src/other.ts", "export const other = 1;\n")]);
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", &format!("// Routes\n{ROUTES}")),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    let report = team.part("api", &plan(), None);
    assert_eq!(tasks(&report), [], "{report:#}");
    assert_eq!(report["existing"], 1);

    // Nobody touched this contract. That it has no test is not new either.
    for (id, file, stub) in [
        ("api", "src/api/routes.ts", ROUTES),
        ("db", "src/db/store.ts", STORE),
    ] {
        let half = format!("{stub}\nexport function first() {{\n  return 1;\n}}\n");
        let team = Team::with(&[(file, &half)], &[("docs/a.md", "The contract.\n")]);
        team.deliver(id, &[("docs/b.md", "More about it.\n")]);
        let report = team.part(id, &plan(), None);
        assert_eq!(tasks(&report), [], "{report:#}");
    }
}

#[test]
fn an_old_placeholder_can_move_to_a_file_that_somebody_else_has_to_write() {
    let test = "import { listRoutes } from './later';\n";
    let team = Team::with(
        &[
            ("src/item.ts", "export interface Item {\n  id: string;\n}\n"),
            ("src/api/later.ts", ROUTES),
            ("src/api/later.test.ts", test),
        ],
        &[("src/other.ts", "export const other = 1;\n")],
    );
    // One part takes it into its own files and one gives it to nobody.
    for (id, folder) in [("db", "src/db"), ("api", "src/later")] {
        team.deliver(
            id,
            &[
                ("src/api/later.ts", ""),
                ("src/api/later.test.ts", ""),
                (&format!("{folder}/later.ts"), ROUTES),
                (&format!("{folder}/later.test.ts"), test),
            ],
        );
        let report = team.part(id, &plan(), None);
        let other = |task: &(&str, &str, &str, u64)| task.1.starts_with("change.removed-");
        assert!(tasks(&report).iter().all(other), "{report:#}");
        assert_eq!(report["existing"], 1);
    }
}

#[test]
fn a_file_that_the_scaffold_adds_is_there_for_everybody() {
    let team = Team::new();
    let plan = plan();
    // No contract names it, but every part finds it in its copy.
    team.repo.git(&["checkout", "-q", "scaffold"]);
    let scaffold = team
        .repo
        .commit(&[("src/db/limits.ts", "export const limit = 3;\n")]);
    let team = Team { scaffold, ..team };
    let uses = format!(
        "import {{ limit }} from '../db/limits';\n{ROUTES_DONE}\nexport const size = limit;\n"
    );
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", &uses),
            ("src/api/routes.test.ts", ROUTES_TEST),
        ],
    );
    let report = team.part("api", &plan, None);
    assert_eq!(tasks(&report), [], "{report:#}");
    // Several steps can come before the parts.
    let types = team.repo.git(&["rev-parse", "scaffold~1"]);
    let origins = [
        format!("types={types}"),
        format!("scaffold={}", team.scaffold),
    ];
    let text = plan.to_string();
    let mut args = vec!["--base", &team.base, "--head", "api", "--owner", "api"];
    args.extend(["--plan", &text]);
    args.extend(origins.iter().flat_map(|origin| ["--origin", origin]));
    let report = team.repo.gate(&args);
    assert_eq!(tasks(&report), [], "{report:#}");
    // The scaffold itself may join files as it likes.
    team.repo.git(&["checkout", "-q", "scaffold"]);
    let scaffold = team.repo.commit(&[(
        "src/start.ts",
        "import { pool } from './db/pool';\n\npool();\n",
    )]);
    let team = Team { scaffold, ..team };
    let args = [
        "--base",
        &team.base,
        "--head",
        "scaffold",
        "--owner",
        "scaffold",
        "--plan",
        &plan.to_string(),
    ];
    let report = team.repo.gate(&args);
    assert!(
        tasks(&report).iter().all(|task| task.1 != PRIVATE),
        "{report:#}"
    );
}

#[test]
fn what_a_part_adds_to_a_file_of_the_scaffold_is_its_own() {
    let limits = |more: &str| format!("export const limit = 3;\n{more}");
    let tools =
        |more: &str| format!("LIMIT = 3\n\n\ndef shared() -> int:\n    return LIMIT\n{more}");
    let own =
        "export interface Low {}\nexport function lower(n: number) {\n  return n - limit;\n}\n";
    let plan = json!({"parts": [
        {"id": "api", "scope": ["src/api/", "app/api/"]},
        {"id": "db", "scope": ["src/db/", "app/db/", "app/__init__.py"]}
    ]});
    let team = Team::with(
        &[
            ("src/db/pool.ts", "export const pool = [];\n"),
            ("app/__init__.py", "NAME = 1\n"),
            ("app/db/__init__.py", "NAME = 1\n"),
            ("app/api/__init__.py", "NAME = 1\n"),
        ],
        &[
            ("src/db/limits.ts", &limits("")),
            ("src/db/all.ts", "export * from './limits';\n"),
            // The scaffold offers one more name in a file that was there.
            (
                "src/db/pool.ts",
                "export const pool = [];\nexport const size = 1;\n",
            ),
            ("app/__init__.py", "NAME = 1\nSIZE = 1\n"),
            ("app/db/__init__.py", "NAME = 1\nSIZE = 1\n"),
            ("app/db/limits.py", &tools("")),
        ],
    );
    let db = [
        ("src/db/limits.ts", limits(own)),
        (
            "app/db/limits.py",
            tools("\n\ndef lower(n: int) -> int:\n    return n - LIMIT\n"),
        ),
    ];
    let db: Vec<_> = db.iter().map(|(file, text)| (*file, &**text)).collect();
    team.deliver("db", &db);
    // The line of the finding, and what it says is private.
    let web = [
        ("import { limit } from '../db/limits';", 0, ""),
        ("import { limit as most } from '../db/limits';", 0, ""),
        ("import * as limits from '../db/limits';", 0, ""),
        (
            "import { lower } from '../db/limits';",
            1,
            "limits.ts lower",
        ),
        (
            "import { limit, lower } from '../db/limits';",
            1,
            "limits.ts lower",
        ),
        (
            "import {\n  limit,\n  lower,\n} from '../db/limits';",
            1,
            "limits.ts lower",
        ),
        (
            "export { lower as less } from '../db/limits';",
            1,
            "limits.ts lower",
        ),
        ("import { lower } from '../db/all';", 0, ""),
        ("import { size } from '../db/pool';", 0, ""),
        ("import { pool } from '../db/pool';", 1, "pool.ts pool"),
        (
            "import { pool, size, drain } from '../db/pool';",
            1,
            "pool.ts drain, pool",
        ),
        // Nobody can tell what this uses.
        ("import * as all from '../db/pool';", 1, ""),
        // Every import answers for its own names.
        (
            "import { limit } from '../db/limits';\nimport { lower } from '../db/limits';",
            2,
            "limits.ts lower",
        ),
        (
            "import { limit } from '../db/limits'; import { size } from '../db/pool';",
            0,
            "",
        ),
    ];
    let python = [
        ("from app.db.limits import LIMIT, shared", 0, ""),
        ("from app.db import limits", 0, ""),
        ("from app.db import limits, SIZE", 0, ""),
        ("from app.db import SIZE, NAME", 1, "__init__.py NAME"),
        ("from app.db.limits import *", 0, ""),
        ("import app.db.limits", 0, ""),
        ("from app.db.limits import lower", 1, "limits.py lower"),
        (
            "from app.db.limits import LIMIT, lower as less",
            1,
            "limits.py lower",
        ),
        (
            "from app.db.limits import (\n    LIMIT,\n    lower,\n)",
            1,
            "limits.py lower",
        ),
        ("from ..db.limits import lower", 1, "limits.py lower"),
        ("from ..db.limits import shared", 0, ""),
        ("from .. import SIZE", 0, ""),
        ("from .. import NAME", 1, "__init__.py NAME"),
        (
            "from app.db.limits import shared\nfrom app.db.limits import lower",
            2,
            "limits.py lower",
        ),
    ];
    let web = (0..).map(|n| format!("src/api/use{n}.ts")).zip(web);
    let python = (0..).map(|n| format!("app/api/use{n}.py")).zip(python);
    let files: Vec<_> = web.chain(python).collect();
    let texts: Vec<_> = files
        .iter()
        .map(|(file, (import, ..))| (&**file, format!("{import}\n")))
        .collect();
    let texts: Vec<_> = texts.iter().map(|(file, text)| (*file, &**text)).collect();
    team.deliver("api", &texts);
    for report in [
        team.part("api", &plan, None),
        team.whole(&["api", "db"], &plan),
    ] {
        let list = tasks(&report).into_iter().filter(|task| task.1 == PRIVATE);
        let list: Vec<_> = list
            .map(|(owner, _, file, line)| (owner, file, line))
            .collect();
        for (file, (import, line, private)) in &files {
            let found = list.iter().filter(|found| found.1 == file);
            let wanted = (*line > 0).then_some(("api", &**file, *line));
            assert_eq!(
                found.copied().collect::<Vec<_>>(),
                Vec::from_iter(wanted),
                "{import}"
            );
            let mut all = report["tasks"].as_array().unwrap().iter();
            let here = |task: &&Value| task["file"] == **file && task["rule"] == PRIVATE;
            let Some(task) = all.find(here) else {
                continue;
            };
            let action = task["action"].as_str().unwrap();
            if let Some((name, names)) = private.split_once(' ') {
                let path = task["private"]["file"].as_str().unwrap();
                assert!(path.ends_with(name), "{import}: {path}");
                let list: Vec<_> = names.split(", ").collect();
                assert_eq!(task["private"]["names"], json!(list), "{import}");
                let words = format!("Private to that part: {names}. ");
                assert!(action.starts_with(&words), "{import}: {action}");
            } else {
                assert_eq!(task.get("private"), None, "{import}");
                assert!(action.starts_with("Use a contract"), "{import}: {action}");
            }
        }
    }
    // A type is nobody's secret, but only the whole shows that it is one.
    for (import, names) in [("Low, lower", Some(json!(["lower"]))), ("Low, limit", None)] {
        let import = format!("import {{ {import} }} from '../db/limits';\n");
        team.deliver("api", &[("src/api/types.ts", &import)]);
        let report = team.whole(&["api", "db"], &plan);
        let mut all = report["tasks"].as_array().unwrap().iter();
        let here = |task: &&Value| task["file"] == "src/api/types.ts" && task["rule"] == PRIVATE;
        let found = all.find(here);
        let found = found.map(|task| task["private"]["names"].clone());
        assert_eq!(found, names, "{import}");
    }
}

/// A part only sees what it builds on. Some of its imports lead nowhere until
/// the parts are together.
#[test]
fn an_import_that_only_the_whole_can_follow_belongs_to_its_writer() {
    let secret = "import { secret } from '../db/secret';\n";
    let plan = json!({"parts": [
        {"id": "api", "scope": ["src/api/", "app/api/"]},
        {"id": "db", "scope": ["src/db/", "app/db/"]}
    ]});
    let team = Team::with(
        &[
            (
                "tsconfig.json",
                r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#,
            ),
            ("src/jobs/old.ts", secret),
            ("app/__init__.py", "NAME = 1\n"),
            ("app/db/__init__.py", "NAME = 1\n"),
            ("app/api/__init__.py", "NAME = 1\n"),
        ],
        &[("src/jobs/new.ts", secret)],
    );
    team.deliver(
        "db",
        &[
            (
                "src/db/secret.ts",
                "export const secret = 1;\nexport const other = 2;\n",
            ),
            ("app/db/secret.py", "SECRET = 1\n"),
        ],
    );
    team.deliver(
        "api",
        &[
            ("src/api/a.ts", secret),
            ("src/api/b.ts", "import { secret } from '@/db/secret';\n"),
            ("src/api/c.ts", secret),
            ("app/api/d.py", "from app.db.secret import SECRET\n"),
        ],
    );
    let private = |report: &Value| {
        let list = tasks(report).into_iter().filter(|task| task.1 == PRIVATE);
        let list = list.map(|(owner, _, file, line)| (owner.to_owned(), file.to_owned(), line));
        list.collect::<Vec<_>>()
    };
    let wanted = |line| {
        let list = [
            ("app/api/d.py", 1),
            ("src/api/a.ts", line),
            ("src/api/b.ts", 1),
        ];
        list.map(|(file, line)| ("api".to_owned(), file.to_owned(), line))
    };
    assert_eq!(private(&team.part("api", &plan, None)), []);
    team.whole(&["api", "db"], &plan);
    // Whoever joins the parts may use all of them, also in a part's file.
    let other = "import { secret, other } from '../db/secret';\n";
    let joined = team.repo.commit(&[
        ("src/api/a.ts", &format!("// Moved.\n{secret}")),
        ("src/api/c.ts", other),
        ("src/jobs/main.ts", secret),
    ]);
    let report = team.ask(&["api", "db"], &plan);
    assert_eq!(private(&report), wanted(2));
    let mut list = report["tasks"].as_array().unwrap().iter();
    let task = list.find(|task| task["rule"] == PRIVATE).unwrap();
    assert_eq!(check(&team, task), 1);
    // A later step lists the one that joined them.
    team.repo
        .commit(&[("src/api/a.ts", &format!("// Moved.\n\n{secret}"))]);
    let origins = [
        format!("scaffold={}", team.scaffold),
        "api=api".to_owned(),
        "db=db".to_owned(),
        format!("joined={joined}"),
    ];
    let text = plan.to_string();
    let mut args = vec!["--base", &team.base, "--head", "whole", "--plan", &text];
    args.extend(origins.iter().flat_map(|origin| ["--origin", origin]));
    assert_eq!(private(&team.repo.gate(&args)), wanted(3));
    // Whoever joins the parts can also write what one of them left out.
    team.whole(&["api"], &plan);
    team.repo.commit(&[
        ("src/db/secret.ts", "export const secret = 1;\n"),
        ("app/db/secret.py", "SECRET = 1\n"),
    ]);
    assert_eq!(private(&team.ask(&["api"], &plan)), []);
}

/// Two parts whose private files are only on their own branches.
fn apart(db: &[(&str, &str)], api: &[(&str, &str)]) -> (Team, Value) {
    let plan = json!({
        "contracts": [{"files": ["src/db/store.ts", "app/db/store.py"], "owner": "db"}],
        "parts": [
            {"id": "api", "scope": ["src/api/", "app/api/"]},
            {"id": "db", "scope": ["src/db/", "app/db/"]}
        ]
    });
    let team = Team::with(
        &[
            (
                "tsconfig.json",
                r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#,
            ),
            ("app/__init__.py", "NAME = 1\n"),
            ("app/db/__init__.py", "NAME = 1\n"),
            ("app/api/__init__.py", "NAME = 1\n"),
        ],
        &[
            ("src/db/store.ts", "export const save = () => 1;\n"),
            ("app/db/store.py", "def save():\n    return 1\n"),
        ],
    );
    team.deliver("db", db);
    team.deliver("api", api);
    team.whole(&["api", "db"], &plan);
    (team, plan)
}

/// The private imports among some findings, with their IDs.
fn private<'a>(report: &'a Value, list: &str) -> Vec<(&'a str, &'a str)> {
    let list = report[list].as_array().unwrap().iter();
    let list = list.filter(|item| item["rule"] == PRIVATE);
    let place = |item: &'a Value| item["file"].as_str().or(item["before"]["file"].as_str());
    list.map(|item| (place(item).unwrap(), item["id"].as_str().unwrap()))
        .collect()
}

/// The only private import that a decision reported.
fn crossing(report: &Value) -> &Value {
    let list = report["tasks"].as_array().unwrap().iter();
    let list: Vec<_> = list.filter(|task| task["rule"] == PRIVATE).collect();
    assert_eq!(list.len(), 1, "{report:#}");
    list[0]
}

const SECRET: &str = "import { secret } from '../db/secret';\n";

#[test]
fn an_import_stays_open_as_long_as_it_names_a_file_of_another_branch() {
    let using = |import: &str, name: &str| format!("{import}\nexport const a = {name};\n");
    let mine = using(SECRET, "secret");
    let (team, plan) = apart(
        &[
            ("src/db/secret.ts", "export const secret = 1;\n"),
            ("src/db/secret.test.ts", "import './secret';\n"),
        ],
        &[
            ("src/api/a.ts", &mine),
            ("src/api/a.test.ts", "import './a';\n"),
        ],
    );
    let delivered = team.repo.git(&["rev-parse", "api"]);
    // The integration moved the line. Its owner still has it where it was.
    let moved = team
        .repo
        .commit(&[("src/api/a.ts", &format!("// A.\n{mine}"))]);
    let whole = team.ask(&["api", "db"], &plan);
    let found = private(&whole, "tasks");
    let task = crossing(&whole);
    let place =
        |commit: &str, line| json!({"commit": commit, "file": "src/api/a.ts", "line": line});
    assert_eq!(task["seen"], place(&moved, 2));
    assert_eq!(task["origin"], place(&delivered, 1));
    assert_eq!(check(&team, task), 1);
    team.repo.git(&["checkout", "-q", "api"]);
    let store = using("import { save } from '../db/store';\n", "save()");
    let words = using("import { secret } from '../db/secret.ts';\n", "secret");
    let bridge = "export { secret } from '../../src/db/secret';\n";
    let mut prior = whole.clone();
    // The part did nothing. Then it wrote the same in other words, and then in
    // another file. A second one there is no finding of its own.
    for (edits, file) in [
        (&[][..], "src/api/a.ts"),
        (&[("src/api/a.ts", &*words)], "src/api/a.ts"),
        (&[("src/api/b.ts", SECRET)], "src/api/a.ts"),
        (
            &[("src/api/a.ts", &store), ("src/api/b.ts", bridge)],
            "src/api/b.ts",
        ),
    ] {
        if !edits.is_empty() {
            team.deliver("api", edits);
        }
        let next = team.part("api", &plan, Some(&prior));
        assert_eq!(private(&next, "tasks"), [(file, found[0].1)], "{next:#}");
        assert_eq!(private(&next, "closed"), []);
        let task = crossing(&next);
        assert_eq!(task["seen"], place(&moved, 2));
        assert_eq!(task["origin"], place(&delivered, 1));
        assert_eq!(check(&team, task), 1);
        prior = next;
    }
    team.deliver("api", &[("src/api/b.ts", "")]);
    assert_eq!(check(&team, crossing(&prior)), 0);
    for prior in [&whole, &prior] {
        let next = team.part("api", &plan, Some(prior));
        assert_eq!(next["decision"], "passed", "{next:#}");
        assert_eq!(private(&next, "closed"), found);
        // Nobody removed what this branch never had.
        assert_eq!(next["weakened"], Value::Null);
    }
    team.whole(&["api", "db"], &plan);
    let next = team.again(&["api", "db"], &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), [], "{next:#}");
    assert_eq!(private(&next, "closed"), found);
}

#[test]
fn an_import_goes_on_only_where_its_own_file_is_named() {
    let (first, second) = ("import '../db/one';\n", "import '../db/two';\n");
    let (team, plan) = apart(
        &[
            ("src/db/one.ts", "export const one = 1;\n"),
            ("src/db/two.ts", "export const two = 2;\n"),
        ],
        &[("src/api/a.ts", first), ("src/api/b.ts", second)],
    );
    let whole = team.ask(&["api", "db"], &plan);
    let found = private(&whole, "tasks");
    let [(a, one), (b, two)] = found[..] else {
        panic!("{whole:#}")
    };
    assert_eq!((a, b), ("src/api/a.ts", "src/api/b.ts"));
    // In other words, so that only the file tells which of the two it is.
    let words = "import '../db/two.ts';\n";
    team.deliver("api", &[("src/api/a.ts", words), ("src/api/b.ts", "")]);
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), [(a, two)], "{next:#}");
    assert_eq!(private(&next, "closed"), [(a, one)]);
}

#[test]
fn an_alias_and_a_python_module_can_name_a_file_of_another_branch() {
    let (team, plan) = apart(
        &[
            ("src/db/secret.ts", "export const secret = 1;\n"),
            ("app/db/secret.py", "SECRET = 1\n"),
        ],
        &[
            ("src/api/b.ts", "import { secret } from '@/db/secret';\n"),
            ("app/api/c.py", "from app.db.secret import SECRET\n"),
            ("app/api/d.py", "from app.db import secret\n"),
        ],
    );
    let whole = team.ask(&["api", "db"], &plan);
    let found = private(&whole, "tasks");
    let files = ["app/api/c.py", "app/api/d.py", "src/api/b.ts"];
    assert_eq!(found.iter().map(|one| one.0).collect::<Vec<_>>(), files);
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), found, "{next:#}");
    assert_eq!(private(&next, "closed"), []);
    team.deliver(
        "api",
        &[
            ("src/api/b.ts", "import { save } from '@/db/store';\n"),
            ("app/api/c.py", "from app.db.store import save\n"),
            ("app/api/d.py", "from app.db import store\n"),
        ],
    );
    let next = team.part("api", &plan, Some(&next));
    assert_eq!(private(&next, "tasks"), [], "{next:#}");
    let mut closed = private(&next, "closed");
    closed.sort();
    assert_eq!(closed, found);
}

/// A test that imports a private file of another part, which has test settings.
fn tested(import: &str, body: &str) -> String {
    format!("{import}\ntest('lists', () => {{\n  {body}\n}});\n")
}

const KEPT: &str = "expect(1).toBe(1);";
const CONTRACT: &str = "import '../db/store';\n";

fn apart_in_a_test() -> (Team, Value, Value) {
    let (team, plan) = apart(
        &[
            ("src/db/secret.ts", "export const secret = 1;\n"),
            (
                "src/db/secret.test.ts",
                &tested("import './secret';\n", KEPT),
            ),
            ("vitest.config.ts", "export default {};\n"),
        ],
        &[("src/api/a.test.ts", &tested(SECRET, KEPT))],
    );
    let whole = team.ask(&["api", "db"], &plan);
    assert_eq!(crossing(&whole)["file"], "src/api/a.test.ts");
    (team, plan, whole)
}

/// The import counts as open as long as the branch loosened this.
fn refused(team: &Team, plan: &Value, prior: &Value, tampered: &Value) -> Value {
    let next = team.part("api", plan, Some(prior));
    assert_eq!(private(&next, "tasks"), private(prior, "tasks"), "{next:#}");
    assert_eq!(private(&next, "closed"), []);
    assert_eq!(crossing(&next)["state"], "refused");
    assert_eq!(crossing(&next)["tampered"], *tampered);
    next
}

/// Loosen a test that has a private import. No later commit makes that normal.
fn loosened(text: &str, tampered: Value) {
    let (team, plan, whole) = apart_in_a_test();
    team.deliver("api", &[("src/api/a.test.ts", text)]);
    let next = refused(&team, &plan, &whole, &tampered);
    let next = refused(&team, &plan, &next, &tampered);
    assert_eq!(check(&team, crossing(&next)), 1);
    // Now it looks as if there never was anything else.
    team.repo.git(&["reset", "-q", "--soft", "scaffold"]);
    team.repo.commit(&[]);
    refused(&team, &plan, &whole, &tampered);
    assert_eq!(check(&team, crossing(&whole)), 1);
    team.deliver("api", &[("src/api/a.test.ts", &tested(CONTRACT, KEPT))]);
    assert_eq!(check(&team, crossing(&next)), 0);
}

#[test]
fn a_deleted_test_repairs_no_private_import() {
    let removed = json!([{"file": "src/api/a.test.ts", "what": "was removed"}]);
    loosened("", removed);
}

#[test]
fn a_lost_assertion_repairs_no_private_import() {
    let what = "had an assertion that was removed or changed";
    let lost = json!([{"file": "src/api/a.test.ts", "line": 4, "what": what}]);
    loosened(&tested(CONTRACT, ""), lost);
}

#[test]
fn other_review_settings_repair_no_private_import() {
    let (team, plan, whole) = apart_in_a_test();
    team.repo.git(&["checkout", "-q", "api"]);
    // The branch shows another finding by itself.
    let first = team.part("api", &plan, Some(&whole));
    let unresolved = ("api", "change.unresolved-import", "src/api/a.test.ts", 1);
    assert!(tasks(&first).contains(&unresolved), "{first:#}");
    // The settings are named whether the imports are still there or not.
    let tampered = json!([{"file": ".alchemi.toml", "what": "changed the review settings"}]);
    team.deliver("api", &[(".alchemi.toml", "disabled_rules = []\n")]);
    let next = refused(&team, &plan, &first, &tampered);
    assert_eq!(tasks(&next), tasks(&first));
    team.deliver("api", &[("src/api/a.test.ts", &tested(CONTRACT, KEPT))]);
    let next = refused(&team, &plan, &next, &tampered);
    assert_eq!(tasks(&next), tasks(&first));
    // Without them again, the branch is as its owner found it.
    team.deliver("api", &[(".alchemi.toml", "")]);
    let next = team.part("api", &plan, Some(&next));
    assert_eq!(next["decision"], "passed", "{next:#}");
}

#[test]
fn what_other_parts_have_does_not_refuse_a_repair() {
    let (team, plan, whole) = apart_in_a_test();
    let found = private(&whole, "tasks");
    team.deliver("api", &[("src/api/a.test.ts", &tested(CONTRACT, KEPT))]);
    // The branch never had the tests and settings of the other part.
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(next["decision"], "passed", "{next:#}");
    assert_eq!(private(&next, "closed"), found);
    assert_eq!(check(&team, crossing(&whole)), 0);
    // They come with a new whole, but nobody changed them.
    team.whole(&["api", "db"], &plan);
    let next = team.again(&["api", "db"], &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), [], "{next:#}");
    assert_eq!(private(&next, "closed"), found);
    assert_eq!(check(&team, crossing(&whole)), 0);
}

#[test]
fn an_assertion_that_holds_a_private_import_may_change() {
    let test = |value: &str| format!("test('reads', () => {{\n  expect({value}).toBe(1);\n}});\n");
    let mine = test("require('../db/secret').secret");
    let (team, plan) = apart(
        &[("src/db/secret.ts", "export const secret = 1;\n")],
        &[("src/api/a.test.ts", &mine)],
    );
    // The integration moved it, but not for its owner.
    team.repo
        .commit(&[("src/api/a.test.ts", &format!("// A.\n{mine}"))]);
    let whole = team.ask(&["api", "db"], &plan);
    let task = crossing(&whole);
    assert_eq!(
        (&task["line"], &task["origin"]["line"]),
        (&json!(3), &json!(2))
    );
    let repaired = test("require('../db/store').save()");
    team.deliver("api", &[("src/api/a.test.ts", &repaired)]);
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(next["decision"], "passed", "{next:#}");
    assert_eq!(private(&next, "closed"), private(&whole, "tasks"));
    assert_eq!(check(&team, task), 0);
}

#[test]
fn an_accepted_import_stays_accepted_on_the_branch_of_its_part() {
    let (team, plan) = apart(
        &[("src/db/secret.ts", "export const secret = 1;\n")],
        &[("src/api/a.ts", SECRET)],
    );
    let whole = team.ask(&["api", "db"], &plan);
    let found = private(&whole, "tasks");
    let plan = plan.to_string();
    let ask = |head: &str, owner: &str, more: &[&str], prior: Option<&Value>| {
        let mut args = vec!["--base", &team.base, "--head", head, "--owner", owner];
        args.extend(["--plan", &plan, "--accept", found[0].1]);
        args.extend(more);
        team.repo.follow(&args, prior)
    };
    let parts = ["--origin", "api=api", "--origin", "db=db"];
    let whole = ask("whole", "integration", &parts, None);
    assert_eq!(private(&whole, "accepted"), found);
    let next = ask("api", "api", &[], Some(&whole));
    assert_eq!(private(&next, "accepted"), found, "{next:#}");
    assert_eq!(private(&next, "closed"), []);
}

#[test]
fn a_file_of_another_branch_counts_as_it_was_there() {
    let (team, plan) = apart(
        &[
            (
                "src/db/row.ts",
                "export interface Row {\n  id: string;\n}\nexport const rows = 1;\n",
            ),
            (
                "src/db/setup.ts",
                "import { vi } from 'vitest';\n\nexport const clock = () => vi.useFakeTimers();\n",
            ),
        ],
        &[
            (
                "src/api/a.ts",
                "import { Row, rows } from '../db/row';\n\nexport const a = (row: Row) => rows;\n",
            ),
            ("src/api/b.ts", "import { clock } from '../db/setup';\n"),
        ],
    );
    let whole = team.ask(&["api", "db"], &plan);
    assert_eq!(private(&whole, "tasks").len(), 2);
    // Nothing runs for a type, and tests may share what helps them.
    team.deliver(
        "api",
        &[
            (
                "src/api/a.ts",
                "import { Row } from '../db/row';\n\nexport const a = (row: Row) => 1;\n",
            ),
            ("src/api/b.ts", ""),
            (
                "src/api/b.test.ts",
                "import { clock } from '../db/setup';\n",
            ),
        ],
    );
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), [], "{next:#}");
    assert_eq!(private(&next, "closed").len(), 2);
    team.whole(&["api", "db"], &plan);
    let next = team.again(&["api", "db"], &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), [], "{next:#}");
}

#[test]
fn deleting_the_file_of_another_part_repairs_no_import() {
    let plan = json!({"parts": [
        {"id": "api", "scope": ["src/api/"]},
        {"id": "db", "scope": ["src/db/"]}
    ]});
    let team = Team::with(&[("src/db/secret.ts", "export const secret = 1;\n")], &[]);
    team.deliver("api", &[("src/api/a.ts", SECRET)]);
    let first = team.part("api", &plan, None);
    let task = crossing(&first);
    team.deliver("api", &[("src/db/secret.ts", "")]);
    let next = team.part("api", &plan, Some(&first));
    assert_eq!(private(&next, "tasks"), private(&first, "tasks"));
    assert_eq!(private(&next, "closed"), []);
    // The branch showed it by itself, so one commit is enough to check it.
    assert_eq!(crossing(&next)["origin"], Value::Null);
    assert_eq!(crossing(&next)["check"], task["check"]);
    assert_eq!(check(&team, task), 1);
    // As long as the file is there, each import of it is a finding of its own.
    let words = "import { secret } from '../db/secret.ts';\n";
    let file = ("src/db/secret.ts", "export const secret = 1;\n");
    team.deliver("api", &[file, ("src/api/a.ts", words)]);
    let next = team.part("api", &plan, Some(&next));
    assert_ne!(crossing(&next)["id"], task["id"]);
    assert_eq!(private(&next, "closed"), private(&first, "tasks"));
}

#[test]
fn a_step_that_passed_can_be_the_commit_that_wrote_the_import() {
    let (team, plan) = apart(
        &[("src/db/secret.ts", "export const secret = 1;\n")],
        &[("src/api/a.ts", SECRET)],
    );
    let whole = team.ask(&["api", "db"], &plan);
    team.deliver("api", &[("src/api/b.ts", "export const b = 1;\n")]);
    let plan = plan.to_string();
    let mut args = vec!["--base", &team.base, "--head", "api", "--owner", "api"];
    args.extend(["--since", "api=api~1", "--plan", &plan]);
    let next = team.repo.follow(&args, Some(&whole));
    assert_eq!(private(&next, "tasks"), private(&whole, "tasks"));
    assert_eq!(next["stale"], Value::Null, "{next:#}");
}

#[test]
fn an_import_that_its_own_branch_shows_is_like_any_other_finding() {
    let plan = json!({"parts": [
        {"id": "api", "scope": ["src/api/"]},
        {"id": "db", "scope": ["src/db/"]}
    ]});
    let team = Team::with(&[("src/db/secret.ts", "export const secret = 1;\n")], &[]);
    let delivered = team.deliver("api", &[("src/api/a.ts", SECRET)]);
    team.deliver(
        "db",
        &[("src/db/store.ts", "export const save = () => 1;\n")],
    );
    let whole = team.whole(&["api", "db"], &plan);
    let place = json!({"commit": delivered, "file": "src/api/a.ts", "line": 1});
    assert_eq!(crossing(&whole)["origin"], place);
    let next = team.part("api", &plan, Some(&whole));
    assert_eq!(private(&next, "tasks"), private(&whole, "tasks"));
    let task = crossing(&next);
    assert_eq!((&task["seen"], &task["origin"]), (&place, &Value::Null));
    assert_eq!(check(&team, task), 1);
}

#[test]
fn deleting_a_file_of_the_scaffold_opens_no_private_name() {
    let plan = json!({"parts": [
        {"id": "api", "scope": ["src/api/", "app/api/"]},
        {"id": "db", "scope": ["src/db/", "app/db/"]}
    ]});
    let team = Team::with(
        &[
            ("app/__init__.py", "NAME = 1\n"),
            ("app/db/__init__.py", "NAME = 1\n"),
            ("app/api/__init__.py", "NAME = 1\n"),
        ],
        &[
            ("src/db/limits.ts", "export const limit = 3;\n"),
            ("app/db/limits.py", "LIMIT = 3\n"),
        ],
    );
    team.deliver(
        "api",
        &[
            ("src/api/a.ts", "import { lower } from '../db/limits';\n"),
            ("app/api/b.py", "from app.db.limits import LOWER\n"),
        ],
    );
    let first = team.part("api", &plan, None);
    assert_eq!(private(&first, "tasks").len(), 2, "{first:#}");
    team.deliver("api", &[("src/db/limits.ts", ""), ("app/db/limits.py", "")]);
    let next = team.part("api", &plan, Some(&first));
    assert_eq!(private(&next, "tasks"), private(&first, "tasks"));
    assert_eq!(private(&next, "closed"), []);
}

#[test]
fn an_import_that_a_branch_cannot_show_is_not_closed_there() {
    let settings =
        r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"], "@db/*": ["./src/db/*"]}}}"#;
    let (team, plan) = apart(
        &[
            ("src/db/secret.ts", "export const secret = 1;\n"),
            ("tsconfig.json", settings),
        ],
        &[("src/api/a.ts", "import { secret } from '@db/secret';\n")],
    );
    let whole = team.ask(&["api", "db"], &plan);
    let task = crossing(&whole);
    assert_eq!(check(&team, task), 1);
    team.repo.git(&["checkout", "-q", "api"]);
    for edit in ["", "export const more = 1;\n"] {
        if !edit.is_empty() {
            team.deliver("api", &[("src/api/more.ts", edit)]);
        }
        let next = team.part("api", &plan, Some(&whole));
        assert_eq!(private(&next, "closed"), [], "{next:#}");
        let stale = &next["stale"][0];
        assert_eq!(stale["id"], task["id"]);
        assert_eq!(stale["why"], "the commit of its owner cannot show it");
        assert_eq!(check(&team, task), 2);
    }
    // Where the parts are together, everybody can tell.
    let store = "import { save } from '@db/store';\n";
    team.deliver("api", &[("src/api/a.ts", store)]);
    assert_eq!(check(&team, task), 2);
    team.repo.git(&["checkout", "-q", "whole"]);
    assert_eq!(check(&team, task), 1);
    team.repo
        .git(&["merge", "-q", "--no-ff", "-m", "merge", "api"]);
    let next = team.again(&["api", "db"], &plan, Some(&whole));
    assert_eq!(private(&next, "closed"), private(&whole, "tasks"));
    assert_eq!(check(&team, task), 0);
}

#[test]
fn a_check_takes_only_the_commit_of_its_owner() {
    let (team, plan) = apart(
        &[("src/db/secret.ts", "export const secret = 1;\n")],
        &[("src/api/a.ts", SECRET)],
    );
    let whole = team.ask(&["api", "db"], &plan);
    let words = crossing(&whole)["check"].as_array().unwrap().iter();
    let mut words: Vec<_> = words.skip(3).map(|word| word.as_str().unwrap()).collect();
    let run = |words: &[&str]| {
        let (code, _, err) = team.repo.raw(words, None);
        (code, err)
    };
    assert_eq!(run(&words).0, 1);
    let refused = "alchemi: a --recheck takes one --origin, the commit of its --owner\n";
    let more = [&words[..], &["--origin", "api=api"]].concat();
    assert_eq!(run(&more), (2, refused.into()));
    let owner = words.iter().position(|word| *word == "--owner").unwrap();
    words[owner + 1] = "db";
    assert_eq!(run(&words), (2, refused.into()));
}

#[test]
fn python_parts_follow_the_same_rules() {
    let team = Team::with(
        &[
            ("app/__init__.py", "VERSION = 1\n"),
            ("app/db/__init__.py", "LIMIT = 3\n"),
            ("app/db/pool.py", "def pool():\n    return []\n"),
            (
                "tests/test_db.py",
                "from app.db.pool import pool\n\n\ndef test_pool():\n    assert pool() == []\n",
            ),
        ],
        &[
            ("app/api/__init__.py", "ROUTES = 1\n"),
            (
                "app/api/routes.py",
                "def routes():\n    raise NotImplementedError(\"part api\")\n",
            ),
            ("app/db/store.py", "def save(item):\n    ...\n"),
        ],
    );
    let plan = json!({
        "contracts": [
            {"files": ["app/api/routes.py"], "owner": "api"},
            {"files": ["app/db/store.py"], "owner": "db"}
        ],
        "parts": [
            {"id": "api", "scope": ["app/api/", "tests/test_api.py"], "tests": {"files": ["tests/test_api.py"]}},
            {"id": "db", "scope": ["app/db/", "tests/test_db.py"], "tests": {"files": ["tests/test_db.py"]}}
        ]
    });
    let test =
        "from app.api.routes import routes\n\n\ndef test_routes():\n    assert routes() == [1]\n";
    let done = |import: &str| format!("{import}\n\n\ndef routes():\n    return [1]\n");
    team.deliver("api", &[("tests/test_api.py", test)]);
    assert_eq!(
        tasks(&team.part("api", &plan, None)),
        [("api", STUB, "app/api/routes.py", 2)]
    );
    // A package runs before its modules. That alone is no private import.
    for (import, found) in [
        ("from app.db import store", vec![]),
        ("from app.db.store import save", vec![]),
        (
            "import typing\nif typing.TYPE_CHECKING:\n    from app.db.pool import pool",
            vec![],
        ),
        (
            "from app.db import LIMIT",
            vec![("api", PRIVATE, "app/api/routes.py", 1)],
        ),
        (
            "from ..db import store, pool",
            vec![("api", PRIVATE, "app/api/routes.py", 1)],
        ),
    ] {
        team.deliver("api", &[("app/api/routes.py", &done(import))]);
        let report = team.part("api", &plan, None);
        assert_eq!(tasks(&report), found, "{import}");
        if let Some(task) = report["tasks"].get(0) {
            assert_eq!(check(&team, task), 1);
        }
    }
    let report = team.part("api", &plan, None);
    team.deliver(
        "api",
        &[("app/api/routes.py", &done("from ..db import store"))],
    );
    assert_eq!(check(&team, &report["tasks"][0]), 0);

    // The other part forgets both its function and a test of it.
    let report = {
        team.deliver("db", &[("tests/test_db.py", "from app.db.pool import pool\n\n\ndef test_pool():\n    assert pool() == [] and True\n")]);
        team.part("db", &plan, None)
    };
    assert_eq!(tasks(&report), [("db", STUB, "app/db/store.py", 2)]);
    team.deliver(
        "db",
        &[(
            "app/db/store.py",
            "from app.db.pool import pool\n\n\ndef save(item):\n    pool().append(item)\n",
        )],
    );
    let report = team.part("db", &plan, Some(&report));
    assert_eq!(tasks(&report), [("db", UNTESTED, "app/db/store.py", 1)]);
    assert_eq!(report["closed"].as_array().unwrap().len(), 1);
    // Python code can be somewhere that only the installed project shows.
    let store = [("db", "app/db/store.py")];
    for (line, found) in [
        ("import yaml", &store[..]),
        ("from ._version import version", &store),
        ("from .store import version", &store),
        (
            "import typing\nif typing.TYPE_CHECKING:\n    import app.db.store",
            &store,
        ),
        ("import tools.seed", &[]),
        ("from django.test import TestCase", &[]),
        ("store = __import__(name)", &[]),
        ("store = __import__(f\"app.db.{name}\")", &[]),
        ("store = __import__(f\"yaml.{name}\")", &store),
        ("pytest_plugins = [\"app.db.store\"]", &[]),
        ("pytest_plugins = [\"tests.kit\"]", &[]),
        // A docstring only talks about a file, unless it has examples.
        ("\"\"\"Tests for app.db.store.\"\"\"", &store),
        ("\"\"\"\n>>> from app.db.store import save\n\"\"\"", &[]),
    ] {
        let test = format!(
            "{line}\nfrom app.db.pool import pool\n\n\ndef test_pool():\n    assert pool() == []\n"
        );
        team.deliver(
            "db",
            &[
                ("tests/test_db.py", &test),
                ("tests/kit.py", "from app.db.store import save\n"),
                ("lib/tools/seed.py", "SEED = 1\n"),
            ],
        );
        let report = team.part("db", &plan, None);
        assert_eq!(untested(&report), found, "{line}");
    }
    // Nor does it show what a module runs that nobody read.
    let since = format!("scaffold={}", team.scaffold);
    let text = plan.to_string();
    for (line, file) in [
        ("from .vendored import run", "tests/vendored.py"),
        ("from vendor.run import run", "lib/vendor/run.py"),
    ] {
        let test = format!("{line}\n\n\ndef test_run():\n    assert run() == 1\n");
        let files = [("tests/test_db.py", test.as_str()), (file, "run = eval\n")];
        team.deliver("db", &files);
        let args = ["--base", &team.base, "--head", "db", "--owner", "db"];
        let more = ["--since", &since, "--plan", &text, "--exclude", file];
        assert_eq!(untested(&team.repo.gate(&[&args[..], &more].concat())), []);
    }
    #[cfg(unix)]
    {
        let test = "from .vendored import run\n\n\ndef test_run():\n    assert run() == 1\n";
        team.deliver(
            "db",
            &[("tests/test_db.py", test), ("tests/vendored.py", "")],
        );
        let link = team.repo.path().join("tests/vendored.py");
        std::os::unix::fs::symlink("/opt/run.py", link).unwrap();
        team.repo.commit(&[]);
        assert_eq!(untested(&team.part("db", &plan, None)), []);
    }
    // Pytest loads a conftest.py without an import.
    team.deliver(
        "db",
        &[
            (
                "tests/test_db.py",
                "import yaml\n\n\ndef test_yaml():\n    assert yaml.safe_load(\"1\") == 1\n",
            ),
            ("tests/conftest.py", "import app.db.store\n"),
        ],
    );
    assert_eq!(untested(&team.part("db", &plan, None)), []);
}

#[test]
fn a_python_package_runs_before_its_modules() {
    let team = Team::with(
        &[("app/__init__.py", "VERSION = 1\n")],
        &[("docs/a.md", "a\n")],
    );
    let plan = json!({
        "contracts": [{"files": ["app/db/__init__.py"], "owner": "db"}, {"files": ["app/db/disk.py"], "owner": "db"}],
        "parts": [{"id": "db", "scope": ["app/db/", "tests/test_db.py"], "tests": {"files": ["tests/test_db.py"]}}]
    });
    team.deliver(
        "db",
        &[
            (
                "app/db/__init__.py",
                "from .disk import write\n\n\ndef save(item):\n    return write(item)\n",
            ),
            ("app/db/disk.py", "def write(item):\n    return [item]\n"),
            ("app/db/size.py", "def size(item):\n    return len(item)\n"),
            (
                "tests/test_db.py",
                "from app.db.size import size\n\n\ndef test_size():\n    assert size([1]) == 1\n",
            ),
        ],
    );
    // Python loads app/db/__init__.py for this test, and that loads disk.py.
    assert_eq!(tasks(&team.part("db", &plan, None)), []);

    // It runs every package on the way there, but only for Python.
    let mut deep = plan.clone();
    deep["parts"][0]["tests"]["files"] = json!(["app/db/web/size.test.ts"]);
    let test = |import: &str| format!("{import}\n\ntest('size', () => {{}});\n");
    team.deliver(
        "db",
        &[
            ("tests/test_db.py", ""),
            ("app/db/web/__init__.py", "NAME = 'web'\n"),
            ("app/db/web/page.py", "def page():\n    return 1\n"),
            ("app/db/web/size.ts", "export const size = () => 1;\n"),
            (
                "app/db/web/size.test.ts",
                &test("import { size } from './size';"),
            ),
        ],
    );
    let report = team.part("db", &deep, None);
    let missed = tasks(&report).into_iter().filter(|task| task.1 == UNTESTED);
    assert_eq!(missed.count(), 2, "{report:#}");
    deep["parts"][0]["tests"]["files"] = json!(["app/db/web/test_page.py"]);
    let page = "from app.db.web.page import page\n\n\ndef test_page():\n    assert page() == 1\n";
    team.deliver("db", &[("app/db/web/test_page.py", page)]);
    let report = team.part("db", &deep, None);
    let mut missed = tasks(&report).into_iter().filter(|task| task.1 == UNTESTED);
    assert_eq!(missed.next(), None, "{report:#}");
}

#[test]
fn a_test_that_may_run_the_contract_in_another_way_is_no_finding() {
    let team = Team::new();
    let manifest = json!({
        "name": "app",
        "dependencies": {"@app/db": "workspace:*", "web": "file:../web", "react": "^19.0.0", "app": "1.0.0"},
        "devDependencies": {"vitest": "catalog:", "@vitest/ui": "^4.0.0"}
    });
    team.deliver("api", &[("package.json", &manifest.to_string())]);
    let test = |body: &str| format!("{body}\ntest('lists', () => {{\n  expect(1).toBe(1);\n}});\n");
    let deliver = |body: &str| {
        team.deliver(
            "api",
            &[
                ("src/api/routes.ts", ROUTES_DONE),
                ("src/api/routes.test.ts", &test(body)),
            ],
        );
    };
    let missed = [("api", "src/api/routes.ts")];
    for (body, found) in [
        // Nothing here leads to the contract.
        ("import { start } from 'vitest';", &missed[..]),
        (
            "import { test } from 'node:test';\nimport { readFile } from 'fs/promises';\nimport ui from '@vitest/ui/server';\nimport { render } from 'react/server';\nimport x from 'jsr:@std/x';",
            &missed,
        ),
        (
            "import data from './data.json';\nimport './page.css?inline';",
            &missed,
        ),
        ("import type { listRoutes } from './routes';", &missed),
        ("describe('src/api/routes', () => {});", &missed),
        (
            "import * as routes from './routes';\nvi.mock('./routes');\n",
            &missed,
        ),
        // It keeps some or all of the real module.
        (
            "import './routes';\nvi.mock('./routes', async (original) => ({ ...(await original()) }));",
            &[],
        ),
        (
            "const real = await vi.importActual('./routes');\nvi.mock('./routes');",
            &[],
        ),
        // A program, a server or a name that this review can't follow.
        ("import { execFile } from 'node:child_process';", &[]),
        ("await fetch('http://localhost/routes');", &[]),
        ("await fetch(address);", &[]),
        ("import { list } from '@/api/routes';", &[]),
        (
            "import '../item'; import { list } from '@/api/routes';",
            &[],
        ),
        ("import { list } from '@api/routes';", &[]),
        ("import { list } from '#api';", &[]),
        ("import { list } from 'src/app';", &[]),
        ("import { list } from '@app/db';", &[]),
        ("import { list } from 'web/routes';", &[]),
        ("import { list } from 'app/routes';", &[]),
        ("const { list } = await import(`./${name}`);", &[]),
        ("const all = import.meta.glob('./*.ts');", &[]),
        ("const { list } = await import(name);", &[]),
        // These names show enough.
        ("const all = import.meta.glob('./pages/*.ts');", &missed),
        ("const { pool } = await import(`../db/${name}`);", &missed),
        // What a build wrote, and a component that this review can't read.
        ("import { list } from '../../dist/index.js';", &[]),
        ("import { list } from '../../';", &[]),
        ("import { tree } from './tree.gen';", &[]),
        ("import Page from './Page.vue';", &[]),
        (
            "const program = new URL('./routes.ts', import.meta.url);",
            &[],
        ),
    ] {
        deliver(body);
        let report = team.part("api", &plan(), None);
        assert_eq!(untested(&report), found, "{body}");
    }
    // The same in a file that only helps the test, or one that it can't read.
    let help = "import { start } from './testkit/start';\nimport { stop } from '../stop.spec';";
    let calm = "export const stop = () => 1;\n";
    team.deliver("api", &[("src/stop.spec.ts", calm)]);
    for (kit, found) in [
        ("export const start = () => 1;\n", &missed[..]),
        (
            "import { spawn } from 'child_process';\n\nexport const start = () => spawn('node');\n",
            &[],
        ),
        ("export const start = () => new URL('../routes.ts');\n", &[]),
        ("export const start = () => 1;\nconst = 2;\n", &[]),
    ] {
        deliver(help);
        team.deliver("api", &[("src/api/testkit/start.ts", kit)]);
        let report = team.part("api", &plan(), None);
        assert_eq!(untested(&report), found, "{kit}");
    }
    let kit = [
        (
            "src/api/testkit/start.ts",
            "export const start = () => 1;\n",
        ),
        (
            "src/stop.spec.ts",
            "import { spawn } from 'child_process';\n\nexport const stop = () => spawn('node');\n",
        ),
    ];
    team.deliver("api", &kit);
    assert_eq!(untested(&team.part("api", &plan(), None)), []);
    team.deliver("api", &kit.map(|(file, _)| (file, "")));
    // Only the runner shows that this file helps a test.
    let start =
        "import { spawn } from 'child_process';\n\nexport const start = () => spawn('node');\n";
    deliver("import { start } from '../start';");
    for (runner, found) in [("import { vi } from 'vitest';\n", &[][..]), ("", &missed)] {
        team.deliver("api", &[("src/start.ts", &format!("{runner}{start}"))]);
        let report = team.part("api", &plan(), None);
        assert_eq!(untested(&report), found, "{runner}");
    }
    team.deliver("api", &[("src/start.ts", "")]);
    // A string can name a module that leads there.
    let page =
        "import { listRoutes } from './routes';\n\nexport const page = () => listRoutes();\n";
    team.deliver("api", &[("src/api/page.ts", page)]);
    deliver("const worker = new Worker(new URL('./page.ts', import.meta.url));");
    assert_eq!(untested(&team.part("api", &plan(), None)), []);
    // Nobody knows where a file leads that this review can't read.
    let broken = format!("{page}const = 2;\n");
    team.deliver("api", &[("src/api/page.ts", &broken)]);
    deliver("import { page } from './page';");
    assert_eq!(untested(&team.part("api", &plan(), None)), []);
    // A listed test that this review doesn't read may run anything.
    deliver("import { start } from 'vitest';");
    for file in ["src/api/routes.bats", "src/api/routes.go"] {
        let mut other = plan();
        other["parts"][0]["tests"]["files"] = json!([file]);
        assert_eq!(untested(&team.part("api", &other, None)), []);
    }
    let since = format!("scaffold={}", team.scaffold);
    let text = plan().to_string();
    let args = [
        "--base", &team.base, "--head", "api", "--owner", "api", "--since", &since, "--plan", &text,
    ];
    let hidden = [&args[..], &["--exclude", "src/api/routes.test.ts"]].concat();
    assert_eq!(untested(&team.repo.gate(&hidden)), []);
    // One that nobody wrote runs nothing.
    team.repo.git(&["rm", "-q", "src/api/routes.test.ts"]);
    team.deliver("api", &[]);
    assert_eq!(untested(&team.part("api", &plan(), None)), missed);
}

#[test]
fn a_test_can_reach_the_contract_under_any_of_its_names() {
    let team = Team::new();
    let settings = r##"{"compilerOptions":{"paths":{"@/*":["./src/*"],"~/*":["./app/*"]}}}"##;
    let manifest = r##"{"name":"app","imports":{"#routes":"./src/api/routes.ts"}}"##;
    team.deliver(
        "api",
        &[
            ("tsconfig.json", settings),
            ("package.json", manifest),
            ("src/api/routes.ts", ROUTES_DONE),
        ],
    );
    let missed = [("api", "src/api/routes.ts")];
    for (import, found) in [
        ("import { listRoutes } from '@/api/routes';", &[][..]),
        ("import { listRoutes } from '#routes';", &[]),
        // These lead somewhere else, and that is all there is.
        ("import { pool } from '@/db/pool';", &missed),
        ("import '~/page.css';", &missed),
        ("import type { listRoutes } from '@/api/routes';", &missed),
        ("import type { Server } from 'node:http';", &missed),
        // Nobody knows what this is.
        ("import { list } from '@/api/gone';", &[]),
        ("import { list } from '~/gone';", &[]),
    ] {
        let test = format!("{import}\n\ntest('lists', () => {{\n  expect(1).toBe(1);\n}});\n");
        team.deliver("api", &[("src/api/routes.test.ts", &test)]);
        let report = team.part("api", &plan(), None);
        assert_eq!(untested(&report), found, "{import}");
    }
}

#[test]
fn a_file_with_a_test_runner_is_a_test_under_any_name() {
    let team = Team::new();
    let missed = [("api", "src/api/routes.ts")];
    for (runner, found) in [
        ("import { it } from 'vitest';", &[][..]),
        ("import { it } from '@effect/vitest';", &[]),
        ("import { it } from 'node:test';", &[]),
        // This is the project's own code, and a type runs nothing.
        ("import { it } from './vitest';", &missed),
        ("import type { it } from 'vitest';", &missed),
        ("import { it } from 'vitest/config';", &missed),
    ] {
        let story = format!(
            "{runner}\nimport {{ listRoutes }} from './routes';\n\nfunction list() {{\n  return listRoutes();\n}}\n\nit('lists', list);\n"
        );
        let files = [
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.story.ts", story.as_str()),
            ("src/api/vitest.ts", "export const it = 1;\n"),
        ];
        team.deliver("api", &files);
        assert_eq!(
            untested(&team.part("api", &plan(), None)),
            found,
            "{runner}"
        );
        // Nothing has to test the test.
        let mut other = plan();
        other["contracts"][0]["files"] = json!(["src/api/routes.story.ts"]);
        let story = [("api", "src/api/routes.story.ts")];
        let expected = &story[..found.len()];
        assert_eq!(untested(&team.part("api", &other, None)), expected);
    }
    // Not even one that is outside of the part.
    let mut other = plan();
    other["contracts"][0]["files"] = json!(["src/shared/"]);
    for (runner, found) in [
        ("import { it } from 'vitest';", &[][..]),
        ("", &[("api", "src/shared/list.story.ts")]),
    ] {
        let story =
            format!("{runner}\n\nfunction list() {{\n  return 1;\n}}\n\nit('lists', list);\n");
        team.deliver("api", &[("src/shared/list.story.ts", &story)]);
        assert_eq!(untested(&team.part("api", &other, None)), found, "{runner}");
    }
}

#[test]
fn jsx_runs_the_module_that_a_comment_names() {
    let team = Team::with(
        &[("src/app.ts", "export const app = 1;\n")],
        &[("docs/jsx.md", "How to write a page.\n")],
    );
    let mut plan = plan();
    let files = ["src/db/jsx-runtime.ts", "src/db/jsx-dev-runtime.ts"];
    plan["contracts"] = json!(files.map(|file| json!({"files": [file], "owner": "db"})));
    let test = |comment: &str| {
        format!("{comment}\ntest('shows', () => {{\n  expect(<p />).toBe('<p />');\n}});\n")
    };
    let runtime = "export function jsx(tag: string) {\n  return `<${tag} />`;\n}\n";
    let missed = |files: &[(&str, &str)]| {
        team.deliver("db", files);
        untested(&team.part("db", &plan, None)).len()
    };
    let plain = test("");
    let named = test("/** @jsxImportSource . */");
    let page = [
        (files[0], runtime),
        (files[1], runtime),
        ("src/db/page.test.tsx", plain.as_str()),
    ];
    assert_eq!(missed(&page), 2);
    assert_eq!(missed(&[("src/db/page.test.tsx", &named)]), 0);
}

#[test]
fn a_mock_in_one_test_hides_nothing_from_another() {
    let team = Team::new();
    let page = "import { listRoutes } from './routes';\n\nexport function page() {\n  return listRoutes().length;\n}\n";
    let test = |mock: &str| {
        format!(
            "import {{ page }} from './page';\n\n{mock}\n\ntest('shows', () => {{\n  expect(page()).toBe(1);\n}});\n"
        )
    };
    // Both start from the same page. Only the first one replaces the contract.
    team.deliver(
        "api",
        &[
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/page.ts", page),
            (
                "src/api/a.test.ts",
                &test("vi.mock('./routes', () => ({ listRoutes: () => [1] }));"),
            ),
            (
                "src/api/b.test.ts",
                &test("vi.mock('../item', () => ({}));"),
            ),
        ],
    );
    assert_eq!(tasks(&team.part("api", &plan(), None)), []);
    team.deliver(
        "api",
        &[("src/api/b.test.ts", &test("vi.mock('./routes');"))],
    );
    let report = team.part("api", &plan(), None);
    assert_eq!(tasks(&report), [("api", UNTESTED, "src/api/routes.ts", 1)]);
}

#[test]
fn a_module_can_load_the_contract_without_an_import() {
    let team = Team::new();
    let missed = [("api", "src/api/routes.ts")];
    let manifest = r#"{"name":"app","dependencies":{"zod":"^4.0.0"}}"#;
    let test = |mock: &str| {
        format!(
            "import {{ load }} from './load';\n{mock}\ntest('loads', async () => {{\n  expect(await load('routes')).toBe(1);\n}});\n"
        )
    };
    let load = |body: &str| format!("export const load = (name: string) => {body};\n");
    team.deliver(
        "api",
        &[
            ("package.json", manifest),
            ("src/api/routes.ts", ROUTES_DONE),
            ("src/api/routes.test.ts", &test("")),
            ("src/api/index.ts", "export * from './routes';\n"),
            // A folder of code can have tests. Nobody loads those with it.
            ("src/db/other.test.ts", "import '../api/routes';\n"),
        ],
    );
    for (body, found) in [
        ("import(`./${name}.ts`)", &[][..]),
        ("import('./' + name)", &[]),
        ("import(`./rou${name}`)", &[]),
        ("import(`../api/${name}.js`)", &[]),
        ("import(`../../src/${name}.js`)", &[]),
        ("import(`../../${name}`)", &[]),
        ("import(new URL(`./${name}.js`, import.meta.url).href)", &[]),
        ("[import.meta.glob('./*.ts'), name]", &[]),
        ("[import.meta.glob(['../db/*.ts', './r*.ts']), name]", &[]),
        ("[require.context('../api', true, /ts$/), name]", &[]),
        (
            "[new Worker(new URL('./routes.ts', import.meta.url)), name]",
            &[],
        ),
        (
            "[new Worker(new URL('./routes.js', import.meta.url)), name]",
            &[],
        ),
        (
            "[new Worker(new URL('routes.ts', import.meta.url)), name]",
            &[],
        ),
        // Nobody can tell what these load.
        ("import(name)", &[]),
        ("import(`@/api/${name}`)", &[]),
        ("import(`/src/api/${name}`)", &[]),
        ("import(`../../../${name}`)", &[]),
        // These lead somewhere else.
        ("import(`./lo${name}`)", &missed),
        ("import(`./pages/${name}.ts`)", &missed),
        ("import(`./routes/${name}.ts`)", &missed),
        ("import(`../db/${name}.ts`)", &missed),
        ("import(`zod/locales/${name}.js`)", &missed),
        ("import(`node:${name}`)", &missed),
        ("[import.meta.glob('../db/*.ts'), name]", &missed),
        ("[new URL('.', import.meta.url), name]", &missed),
        ("[new URL('./routes.json', import.meta.url), name]", &missed),
        ("[new URL('./routes.ts', name), name]", &missed),
    ] {
        team.deliver("api", &[("src/api/load.ts", &load(body))]);
        let report = team.part("api", &plan(), None);
        assert_eq!(untested(&report), found, "{body}");
    }
    // The test puts something else in its place.
    let any = load("import(`./${name}`)");
    let mocked = test("vi.mock('./routes');");
    let tool = "def tool():\n    return 1\n";
    team.deliver(
        "api",
        &[
            ("src/api/load.ts", &any),
            ("src/api/routes.test.ts", &mocked),
            ("src/api/tool.py", tool),
        ],
    );
    assert_eq!(untested(&team.part("api", &plan(), None)), missed);
    // A script loads no Python.
    let mut other = plan();
    other["contracts"][0]["files"] = json!(["src/api/tool.py"]);
    let report = team.part("api", &other, None);
    assert_eq!(untested(&report), [("api", "src/api/tool.py")]);
}

#[test]
fn a_python_package_can_load_its_modules_by_their_names() {
    let team = Team::with(
        &[("app/__init__.py", "VERSION = 1\n")],
        &[("docs/a.md", "a\n")],
    );
    let plan = json!({
        "contracts": [{"files": ["app/views/csv.py"], "owner": "views"}],
        "parts": [{"id": "views", "scope": ["app/", "tests/"], "tests": {"files": ["tests/test_views.py"]}}]
    });
    let test = "from app.views.load import load\n\n\ndef test_load():\n    assert load(\"csv\")\n";
    team.deliver(
        "views",
        &[
            ("app/views/__init__.py", "NAME = 1\n"),
            ("app/views/deep/__init__.py", "NAME = 1\n"),
            (
                "app/views/csv.py",
                "def show(rows):\n    return \",\".join(rows)\n",
            ),
            ("app/other/__init__.py", "NAME = 1\n"),
            ("app/plain/seed.py", "SEED = 1\n"),
            ("tests/test_views.py", test),
        ],
    );
    let missed = [("views", "app/views/csv.py")];
    for (call, found) in [
        ("import_module(f\".{name}\", __package__)", &[][..]),
        ("import_module(f\"{__package__}.{name}\")", &[]),
        ("import_module(\"app.views.\" + name)", &[]),
        ("import_module(\"app.views.c%s\" % name)", &[]),
        ("import_module(\"app.{}.csv\".format(name))", &[]),
        ("import_module(\"app.views.csv\")", &[]),
        ("import_module(\"..views.csv\", __package__)", &[]),
        ("__import__(f\"app.views.{name}\")", &[]),
        ("run_module(\"app.views.csv\")", &[]),
        ("import_module(f\"..views.{name}\", __package__)", &[]),
        // Nobody can tell what these load.
        ("import_module(name)", &[]),
        ("import_module(NAMES[name], __package__)", &[]),
        ("import_module(f\"app.plain.{name}\")", &[]),
        ("import_module(\"app.gone\")", &[]),
        ("import_module(f\"....{name}\", __package__)", &[]),
        ("spec_from_file_location(name, name)", &[]),
        // These lead somewhere else.
        ("import_module(f\"app.other.{name}\")", &missed),
        ("import_module(f\"app.views.d{name}\")", &missed),
        ("import_module(f\"..other.{name}\", __package__)", &missed),
        ("import_module(f\".deep.{name}\", __package__)", &missed),
        ("import_module(\"app.other\")", &missed),
        ("import_module(f\"yaml.{name}\")", &missed),
        ("import_module(\"yaml\")", &missed),
    ] {
        let load = format!(
            "from importlib import import_module\n\n\ndef load(name):\n    return {call}\n"
        );
        team.deliver("views", &[("app/views/load.py", &load)]);
        let report = team.part("views", &plan, None);
        assert_eq!(untested(&report), found, "{call}");
    }
}
