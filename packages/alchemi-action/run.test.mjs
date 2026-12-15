import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { symlinkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { annotations, run } from "./run.mjs";

const cli = fileURLToPath(new URL("../../target/release/alchemi", import.meta.url));
const bot = { id: 17, login: "github-actions[bot]", type: "Bot" };
const offline = () => assert.fail("Unexpected network access");
const read = (file) => readFileSync(file, "utf8");
const revision = (p) => JSON.parse(read(p.env.GITHUB_EVENT_PATH)).pull_request;
function fixture(t, name, file, original, edit) {
  const temp = mkdtempSync(join(tmpdir(), "alchemi-action-"));
  t.after(() => rmSync(temp, { force: true, recursive: true }));
  const root = join(temp, "project");
  mkdirSync(root);
  const repo = "test/" + name;
  const env = {
    PATH: process.env.PATH,
    GITHUB_EVENT_NAME: "pull_request",
    GITHUB_REPOSITORY: repo,
    GITHUB_SERVER_URL: "https://github.com",
    GITHUB_EVENT_PATH: join(temp, "event.json"),
    GITHUB_ACTOR: "contributor",
    GITHUB_SHA: "0".repeat(40),
    GITHUB_RUN_ATTEMPT: "1",
    GITHUB_WORKSPACE: root,
    RUNNER_TEMP: temp,
    GITHUB_STEP_SUMMARY: join(temp, "summary"),
    GITHUB_OUTPUT: join(temp, "output"),
    ALCHEMI_BIN: cli,
    ALCHEMI_PAUSED: "false",
    ALCHEMI_PUBLISH: "true",
    ALCHEMI_TOKEN: "test-only",
    ALCHEMI_MAX_REVIEWS: "2",
    ALCHEMI_MAX_ANNOTATIONS: "1",
    ALCHEMI_MAX_MINUTES: "2",
  };
  const git = (...args) =>
    execFileSync("git", args, { cwd: root, env: { PATH: env.PATH }, encoding: "utf8" }).trim();
  const commit = (value) => {
    writeFileSync(join(root, file), value);
    git("add", ".");
    git(
      "-c",
      "user.name=Test",
      "-c",
      "user.email=test@example.invalid",
      "-c",
      "commit.gpgSign=false",
      "commit",
      "-qm",
      "fixture",
    );
    return git("rev-parse", "HEAD");
  };
  git("init", "-q");
  const base = commit(original);
  const pull = {
    number: 8,
    state: "open",
    base: { sha: base, repo: { full_name: repo } },
    head: { repo: { full_name: repo } },
  };
  const event = () =>
    writeFileSync(env.GITHUB_EVENT_PATH, JSON.stringify({ action: "synchronize", pull_request: pull }));
  function push(value) {
    pull.head.sha = commit(value);
    event();
    writeFileSync(join(root, file), "PRIVATE_WORKING_TREE = ;");
  }
  push(edit);
  const comments = [],
    writes = [],
    logs = [];
  const request = async (url, options) => {
    assert.equal(options.headers.Authorization, "Bearer test-only");
    assert.equal(options.redirect, "error");
    const api = "https://api.github.com";
    const prefix = api + "/repos/" + repo;
    const list = prefix + "/issues/8/comments";
    if (options.method === "GET") {
      if (url === prefix + "/pulls/8") return Response.json(pull);
      if (url === api + "/users/github-actions%5Bbot%5D") return Response.json(bot);
      assert.equal(url, list + "?per_page=100&page=1");
      return Response.json(comments);
    }
    const { body } = JSON.parse(options.body);
    assert.doesNotMatch(body, /PRIVATE_|test-only/);
    writes.push(options.method);
    if (options.method === "POST") {
      assert.equal(url, list);
      assert.equal(comments.length, 0);
      comments.push({ user: bot, body, id: 92 });
    } else {
      assert.equal(options.method, "PATCH");
      assert.equal(url, prefix + "/issues/comments/92");
      comments[0].body = body;
    }
    return Response.json(comments[0]);
  };
  const act = (transport = request) => run(env, transport, (line) => logs.push(line));
  return { env, pull, comments, writes, logs, push, event, git, act, request };
}

for (const [name, file, original, edit] of [
  ["shop", "cart.js", "export const x=1;", "export const x=1;\ndebugger;"],
  [
    "profile",
    "view.tsx",
    "export const Avatar=()=> <img alt=''/>;",
    "export const Avatar=()=> <img/>;",
  ],
  ["prices", "fee.py", "def quote(n): return n\n", "def quote(n):\n    return (\n"],
]) {
  test(name + " PR has one owned comment across retries and new commits", async (t) => {
    const p = fixture(t, name, file, original, edit);
    const before = p.git("status", "--porcelain");
    const expected = name === "prices" ? 2 : 1;
    assert.equal(await p.act(), expected);
    assert.equal(p.logs.length, 1);
    assert.match(p.logs[0], /^::(warning|error) file=/);
    assert.equal(p.comments.length, 1);
    assert.ok(p.comments[0].body.includes(revision(p).head.sha));
    assert.match(p.comments[0].body, /unverified/);
    assert.equal(await p.act(), expected);
    assert.deepEqual(p.writes, ["POST"]);
    assert.equal(p.git("status", "--porcelain"), before);
    const dir = read(p.env.GITHUB_OUTPUT).split("\n")[0].slice("directory=".length);
    assert.equal(JSON.parse(read(join(dir, "review.sarif"))).version, "2.1.0");
    assert.doesNotMatch(read(p.env.GITHUB_STEP_SUMMARY), /PRIVATE_|test-only/);
    p.push(original);
    assert.equal(await p.act(), 0);
    assert.deepEqual(p.writes, ["POST", "PATCH"]);
    assert.match(p.comments[0].body, /No new findings/);
    p.push(edit);
    await assert.rejects(p.act(), /budget/);
    assert.equal(p.comments.length, 1);
    assert.deepEqual(p.writes, ["POST", "PATCH"]);
  });
}

test("fork, nightly and read-only checks never publish", async (t) => {
  const p = fixture(t, "sample", "index.js", "debugger;", "debugger;\ndebugger;");
  p.pull.head.repo.full_name = "user/fork";
  p.event();
  assert.equal(await p.act(offline), 1);
  p.env.GITHUB_EVENT_NAME = "schedule";
  p.env.GITHUB_SHA = p.pull.head.sha;
  assert.equal(await p.act(offline), 1);
  const nightly = read(p.env.GITHUB_STEP_SUMMARY).split("Nightly").at(-1);
  assert.match(nightly, /3 findings/);
  assert.match(nightly, /testing.no-import/);
  assert.equal(nightly.match(/alchemi.quality.debugger/g).length, 2);
  p.env.GITHUB_EVENT_NAME = "pull_request";
  p.pull.head.repo.full_name = "test/sample";
  p.event();
  p.env.ALCHEMI_PUBLISH = "false";
  assert.equal(await p.act(offline), 1);
  assert.deepEqual(p.writes, []);
});

test("pause, self-trigger, invalid budgets and stale heads fail before writes", async (t) => {
  const p = fixture(t, "guard", "fee.js", "export const x=1;", "debugger;");
  for (const [key, value] of [
    ["ALCHEMI_PAUSED", "true"],
    ["GITHUB_ACTOR", "alchemi[bot]"],
    ["GITHUB_ACTOR", "github-actions[bot]"],
    ["GITHUB_RUN_ATTEMPT", "4"],
    ["GITHUB_EVENT_NAME", "issue_comment"],
    ["ALCHEMI_MAX_MINUTES", "31"],
    ["ALCHEMI_MAX_REVIEWS", "0"],
    ["ALCHEMI_MAX_ANNOTATIONS", "999"],
  ]) {
    await assert.rejects(
      run({ ...p.env, [key]: value }, offline),
      /budget|paused|bot-triggered|trigger/,
    );
  }
  p.pull.head.sha = p.pull.base.sha;
  await assert.rejects(p.act(), /changed/);
  assert.deepEqual(p.writes, []);
});

test("only head locations are annotated and workflow syntax stays inert", () => {
  const row = {
    file: "a,%0A:b.ts",
    rule: "test",
    line: 2,
    title: "One\n::error::",
    action: "Fix",
    priority: "blocker",
  };
  const output = annotations({ findings: [{ ...row, rule: "change.removed-export" }, row, row] }, 1);
  assert.deepEqual(output, [
    "::error file=a%2C%250A%3Ab.ts,line=2,title=test::One%0A%3A%3Aerror%3A%3A. Fix",
  ]);
});

test("comment races and altered counters cannot overwrite a concurrent review", async (t) => {
  const p = fixture(t, "races", "a.js", "export const x=1;", "debugger;");
  await p.act();
  p.push("debugger;\ndebugger;");
  const race = async (url, request) => {
    const response = await p.request(url, request);
    if (url.includes("/comments?")) p.comments[0].body += " changed";
    return response;
  };
  await assert.rejects(p.act(race), /Concurrent/);
  await assert.rejects(p.act(), /counter/);
  assert.deepEqual(p.writes, ["POST"]);
});

test("reject candidate binaries, including links inside the trusted parent", async (t) => {
  const p = fixture(t, "install", "a.js", "export const x=1;", "debugger;");
  const link = join(p.env.RUNNER_TEMP, "untrusted");
  symlinkSync(join(p.env.GITHUB_WORKSPACE, "a.js"), link);
  await assert.rejects(
    run({ ...p.env, ALCHEMI_BIN: link, ALCHEMI_PUBLISH: "false" }, offline),
    /outside/,
  );
  assert.deepEqual(p.writes, []);
});

test("growth gate blocks an otherwise clean PR and reports the measured bytes once", async t => {
  const p = fixture(t, "growth", "a.js", "export const x=1;", "export const x=100;");
  p.env.ALCHEMI_MAX_SOURCE_GROWTH_BYTES = "2";
  p.env.ALCHEMI_MAX_UNREACHED_GROWTH_BYTES = "0";
  assert.equal(await p.act(), 1);
  assert.match(read(p.env.GITHUB_OUTPUT), /verdict=no-new-findings\ngrowth=exceeded/);
  assert.match(read(p.env.GITHUB_STEP_SUMMARY), /Raw review exit 0 · gate exit 1/);
  assert.match(p.comments[0].body, /Source growth exceeded/);
  assert.match(p.comments[0].body, /Web and Python outside test import paths · 2 bytes added · limit 0/);
  assert.match(p.comments[0].body, /`a.js` · \+2 bytes · Check indirect coverage/);
  assert.equal(await p.act(), 1);
  assert.deepEqual(p.writes, ["POST"]);
  p.push("export const x=2;");
  assert.equal(await p.act(), 0);
  assert.match(p.comments[0].body, /Source growth · within/);
  assert.deepEqual(p.writes, ["POST", "PATCH"]);
});

test("growth budgets preserve failures, skip nightly inventories and keep forks read-only", async t => {
  const p = fixture(t, "growth", "a.js", "export const x=1;", "export const x=1; debugger;");
  p.pull.head.repo.full_name = "someone/fork";
  p.event();
  p.env.ALCHEMI_MAX_SOURCE_GROWTH_BYTES = "67108864";
  assert.equal(await p.act(offline), 1);
  assert.match(read(p.env.GITHUB_OUTPUT), /growth=within/);
  p.push("export const x=;");
  assert.equal(await p.act(offline), 2);
  assert.match(read(p.env.GITHUB_OUTPUT), /growth=incomplete/);
  p.env.GITHUB_EVENT_NAME = "schedule";
  p.env.GITHUB_SHA = p.pull.head.sha;
  assert.equal(await p.act(offline), 2);
  assert.equal(read(p.env.GITHUB_OUTPUT).match(/growth=/g).length, 2);
  assert.deepEqual(p.writes, []);
});

test("malformed growth limits stop before any API access", async t => {
  const p = fixture(t, "growth", "a.js", "let x=1;", "let x=11;");
  for (const limit of ["00", "-1", "67108865", "1.5", "1\n", "2e2"]) {
    p.env.ALCHEMI_MAX_UNREACHED_GROWTH_BYTES = limit;
    await assert.rejects(p.act(offline), /Invalid source growth budget/);
  }
  assert.deepEqual(p.writes, []);
});

test("growth decision for a different commit or inconsistent total cannot publish", async t => {
  const p = fixture(t, "growth", "main.js", "let x=1;", "let x=10;");
  p.env.ALCHEMI_MAX_SOURCE_GROWTH_BYTES = "0";
  const wrapper = join(p.env.RUNNER_TEMP, "test-reviewer");
  p.env.ALCHEMI_BIN = wrapper;
  for (const edit of ["d.headCommit='0'.repeat(40)", "d.sourceBytes++", "d.limits.maxSourceGrowthBytes=1"]) {
    writeFileSync(wrapper, `#!/usr/bin/env node
const fs=require("node:fs");
const args=process.argv.slice(2);
const result=require("node:child_process").spawnSync(${JSON.stringify(cli)},args);
const path=args[args.indexOf("--output")+1]+"/growth.json";
const d=JSON.parse(fs.readFileSync(path));
${edit};
fs.writeFileSync(path,JSON.stringify(d));
process.exitCode=result.status;
`,{mode:0o700});
    await assert.rejects(p.act(), /Unexpected or stale growth decision/);
    assert.deepEqual(p.writes, []);
    assert.deepEqual(p.logs, []);
  }
});

function indirect(t) {
  const p = fixture(t, "indirect", "price.py", "value=0", "value=1");
  writeFileSync(join(p.env.GITHUB_WORKSPACE, "test_@price.py"), `def test_PRIVATE_METHOD():
    import ast
    from pathlib import Path
    source = Path(__file__).parent / "price.py"
    assert ast.parse(source.read_text()).body
`);
  p.push("value=1234");
  p.env.ALCHEMI_MAX_UNREACHED_GROWTH_BYTES = "0";
  p.env.ALCHEMI_GROWTH_TEST_HINTS = "true";
  return p;
}

test("growth test references show escaped locations once, separate from import reach", async t => {
  const p = indirect(t);
  assert.equal(await p.act(), 1);
  assert.equal(await p.act(), 1);
  assert.deepEqual(p.writes, ["POST"]);
  const body = p.comments[0].body;
  assert.match(body, /Indirect test references · unverified/);
  assert.match(body, /Source inspection at .test_%40price.py:5/);
  assert.doesNotMatch(body, /PRIVATE_|@price/);
  assert.match(read(p.env.GITHUB_OUTPUT), /growth=exceeded/);
  p.env.ALCHEMI_GROWTH_TEST_HINTS = "false";
  assert.equal(await p.act(), 1);
  assert.doesNotMatch(p.comments[0].body, /Source inspection/);
  assert.deepEqual(p.writes, ["POST", "PATCH"]);
  p.env.ALCHEMI_GROWTH_TEST_HINTS = "true";
  delete p.env.ALCHEMI_MAX_UNREACHED_GROWTH_BYTES;
  await assert.rejects(p.act(offline), /unreached budget/);
  p.env.GITHUB_EVENT_NAME = "schedule";
  p.env.GITHUB_SHA = p.pull.head.sha;
  assert.equal(await p.act(offline), 1);
});

test("stale, mixed and malformed growth test references stop before publication", async t => {
  const p = indirect(t);
  const wrapper = join(p.env.RUNNER_TEMP, "test-reviewer");
  p.env.ALCHEMI_BIN = wrapper;
  for (const edit of ["d.headCommit='0'.repeat(40)", "d.growthSha256='1'.repeat(64)",
    "d.modules=[]", "d.modules[0].inspections[0].parseLine=0",
    "d.modules[0].inspections[0].test='../test_other.py'"]) {
    writeFileSync(wrapper, `#!/usr/bin/env node
const fs=require("node:fs");
const args=process.argv.slice(2);
const result=require("node:child_process").spawnSync(${JSON.stringify(cli)},args);
const path=args[args.indexOf("--output")+1]+"/growth-tests.json";
const d=JSON.parse(fs.readFileSync(path));
${edit};
fs.writeFileSync(path,JSON.stringify(d));
process.exitCode=result.status;
`,{mode:0o700});
    await assert.rejects(p.act(), /growth test hints|test reference/);
    assert.deepEqual(p.writes, []);
    assert.deepEqual(p.logs, []);
  }
});
