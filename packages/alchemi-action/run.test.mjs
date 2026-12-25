import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { symlinkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { gunzipSync } from "node:zlib";
import { prepareSarif } from "./code-scanning.mjs";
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

// An event that the Action rejects would replace a good result with a failure.
test("both workflows ask only for pull request events that the Action accepts", async (t) => {
  const p = fixture(t, "events", "cart.js", "export const x=1;", "export const x=2;");
  p.env.ALCHEMI_PUBLISH = "false";
  for (const workflow of ["../../.github/workflows/alchemi.yml", "example.yml"]) {
    const [, types] = /^ {2}pull_request:\n {4}types: \[(.+)\]$/m.exec(read(new URL(workflow, import.meta.url)));
    for (const action of types.split(", ")) {
      writeFileSync(p.env.GITHUB_EVENT_PATH, JSON.stringify({ action, pull_request: p.pull }));
      assert.equal(await run(p.env, offline, () => {}), 0, workflow + " " + action);
    }
  }
});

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

function inventory(t, file = "test #1.js", edit = "debugger; debugger;") {
  const p = fixture(t, "inventory", file, "export const x=1;", edit);
  Object.assign(p.env, {
    ALCHEMI_PUBLISH: "false",
    ALCHEMI_CODE_SCANNING: "true",
    GITHUB_EVENT_NAME: "schedule",
    GITHUB_REPOSITORY_ID: "42",
    GITHUB_REF: "refs/heads/main",
    GITHUB_SHA: p.pull.head.sha,
  });
  const api = "https://api.github.com/repos/test/inventory";
  const uploads = [];
  const id = "47177e22-5596-11eb-80a1-c1e54ef945c6";
  const request = async (url, options) => {
    assert.equal(options.headers.Authorization, "Bearer test-only");
    assert.equal(options.redirect, "error");
    assert.ok(options.signal instanceof AbortSignal);
    if (url === api && options.method === "GET")
      return Response.json({ id: 42, full_name: "test/inventory", default_branch: "main" });
    if (url === api + "/git/ref/heads/main" && options.method === "GET")
      return Response.json({ ref: p.env.GITHUB_REF, object: { type: "commit", sha: p.pull.head.sha } });
    if (url === api + "/code-scanning/sarifs" && options.method === "POST") {
      uploads.push(JSON.parse(options.body));
      return Response.json({ id, url: "https://invalid.example/" }, { status: 202 });
    }
    assert.equal(options.method, "GET");
    assert.equal(url, api + "/code-scanning/sarifs/" + id);
    return Response.json({ processing_status: "complete" });
  };
  return { ...p, api, uploads, request };
}

test("opt-in code scanning preserves a finding exit and sends only the pinned full inventory", async (t) => {
  const p = inventory(t);
  assert.equal(await p.act(p.request), 1);
  assert.equal(p.uploads.length, 1);
  const [{ commit_sha, ref, sarif }] = p.uploads;
  assert.equal(commit_sha, p.pull.head.sha);
  assert.equal(ref, p.env.GITHUB_REF);
  const text = gunzipSync(Buffer.from(sarif, "base64")).toString();
  assert.doesNotMatch(text, /test-only|PRIVATE_|debugger;|evidence":/);
  const [run] = JSON.parse(text).runs;
  assert.equal(run.automationDetails.id, "alchemi/static/");
  assert.equal(run.properties.headCommit, commit_sha);
  const dir = read(p.env.GITHUB_OUTPUT).split("\n")[0].slice("directory=".length);
  const local = JSON.parse(read(join(dir, "review.sarif"))).runs[0];
  assert.deepEqual(
    run.tool.driver.rules.map((r) => r.id),
    [...new Set(local.results.map((r) => r.ruleId))],
  );
  const ids = new Set();
  for (const item of run.results) {
    const site = item.partialFingerprints["alchemi/ci/v1"];
    assert.equal(item.partialFingerprints.primaryLocationLineHash, site);
    ids.add(site);
    delete item.partialFingerprints.primaryLocationLineHash;
  }
  assert.equal(ids.size, run.results.length);
  assert.deepEqual(run.results, local.results);
  assert.ok(run.results.length >= 2);
  assert.equal(run.results[0].locations[0].physicalLocation.artifactLocation.uri, "test%20%231.js");
  assert.match(read(p.env.GITHUB_OUTPUT), /code-scanning=complete/);
  assert.match(read(p.env.GITHUB_OUTPUT), /verdict=review/);
});

test("clean manual inventory confirms processing before reporting success", async (t) => {
  const p = inventory(t, "lib.rs", "pub fn answer() -> i32 { 42 }");
  p.env.GITHUB_EVENT_NAME = "workflow_dispatch";
  let polls = 0;
  assert.equal(
    await p.act(async (url, opts) => {
      if (url.includes("/sarifs/") && !polls++) return Response.json({ processing_status: "pending" });
      return p.request(url, opts);
    }),
    0,
  );
  assert.equal(polls, 2);
  assert.equal(p.uploads.length, 1);
  assert.match(read(p.env.GITHUB_OUTPUT), /verdict=no-new-findings\ncode-scanning=complete/);
});

test("incomplete coverage preserves local evidence and withholds the upload", async (t) => {
  const p = inventory(t, "broken.py", "def oops(:");
  let calls = 0;
  await assert.rejects(
    p.act(() => {
      calls++;
    }),
    /withheld/,
  );
  assert.equal(calls, 0);
  assert.match(read(p.env.GITHUB_OUTPUT), /verdict=incomplete\ncode-scanning=withheld/);
  assert.match(read(p.env.GITHUB_STEP_SUMMARY), /Incomplete evidence/);
});

test("PRs, tags, mixed modes, other hosts and missing tokens cannot enable code scanning", async (t) => {
  const p = inventory(t);
  for (const change of [
    { GITHUB_EVENT_NAME: "pull_request" },
    { GITHUB_REF: "refs/tags/v1" },
    { GITHUB_SERVER_URL: "https://other.invalid" },
    { ALCHEMI_CODE_SCANNING: "yes" },
    { ALCHEMI_PUBLISH: "true" },
    { ALCHEMI_TOKEN: "" },
    { ALCHEMI_SPEC: "/tmp/contract" },
  ]) {
    await assert.rejects(run({ ...p.env, ...change }, offline), /code scanning/i);
  }
  p.pull.head.repo.full_name = "someone/fork";
  p.event();
  await assert.rejects(run({ ...p.env, GITHUB_EVENT_NAME: "pull_request" }, offline), /code scanning/i);
});

test("wrong repository, non-default branch and moved tip cannot write an inventory", async (t) => {
  const p = inventory(t);
  for (const change of [
    { GITHUB_REPOSITORY_ID: "43" },
    { GITHUB_REF: "refs/heads/topic" },
    { GITHUB_REPOSITORY: "test/.." },
    { GITHUB_REF: "refs/heads/../main" },
  ]) {
    await assert.rejects(
      run({ ...p.env, ...change }, p.request, () => {}),
      /unconfirmed/,
    );
  }
  await assert.rejects(
    p.act((url, opts) =>
      url.includes("/git/ref/")
        ? Response.json({ ref: p.env.GITHUB_REF, object: { type: "commit", sha: p.pull.base.sha } })
        : p.request(url, opts),
    ),
    /unconfirmed/,
  );
  assert.equal(p.uploads.length, 0);
});

test("an accepted request is not a processed analysis and errors never echo the response", async (t) => {
  const p = inventory(t);
  for (const bad of [
    () => new Response("PRIVATE_failure", { status: 403 }),
    () => Response.json({ id: "../PRIVATE_id" }, { status: 202 }),
    () => Response.json({ id: "123" }, { status: 200 }),
    () => Response.json({ id: "123" }, { status: 202 }),
  ]) {
    const calls = [];
    await assert.rejects(
      p.act((url, opts) => {
        calls.push(url);
        if (url === p.api + "/code-scanning/sarifs") return bad();
        if (url === p.api + "/code-scanning/sarifs/123")
          return Response.json({ processing_status: "failed", errors: ["PRIVATE_detail"] });
        return p.request(url, opts);
      }),
      (error) => /unconfirmed/.test(error.message) && !/PRIVATE_/.test(error.message),
    );
    assert.deepEqual(calls.slice(0, 3), [
      p.api,
      p.api + "/git/ref/heads/main",
      p.api + "/code-scanning/sarifs",
    ]);
    assert.ok(calls.every((url) => url.startsWith(p.api) && !url.includes("PRIVATE_")));
    assert.equal(calls.filter((url) => url === p.api + "/code-scanning/sarifs").length, 1);
  }
  assert.match(read(p.env.GITHUB_OUTPUT), /verdict=review\ncode-scanning=unconfirmed/);
  assert.doesNotMatch(read(p.env.GITHUB_STEP_SUMMARY), /PRIVATE_|test-only/);
});

test("mismatched and extra SARIF data cannot ride along with a trusted inventory", async (t) => {
  const p = inventory(t, "dir!'() %.js", "debugger; debugger;");
  assert.equal(await p.act(p.request), 1);
  const dir = read(p.env.GITHUB_OUTPUT).split("\n")[0].slice("directory=".length);
  const report = JSON.parse(read(join(dir, "review.json")));
  const data = JSON.parse(read(join(dir, "review.sarif")));
  for (const change of [
    (r) => (r.invocations[0].executionSuccessful = false),
    (r) => (r.properties.headCommit = p.pull.base.sha),
    (r) => (r.properties.scope = "Review"),
    (r) => r.results.pop(),
    (r) => r.results[0].locations[0].physicalLocation.region.startLine++,
    (r) => (r.results[0].message.text = "PRIVATE_other"),
    (r) => (r.results[0].partialFingerprints["alchemi/ci/v1"] = "0".repeat(64)),
    (r) => (r.results[0].properties = { source: "PRIVATE_extra" }),
    (r) => r.results.push(r.results[0]),
  ]) {
    const copy = structuredClone(data);
    change(copy.runs[0]);
    assert.throws(() => prepareSarif(report, Buffer.from(JSON.stringify(copy))));
  }
  const bytes = Buffer.from(JSON.stringify(data));
  assert.throws(() => prepareSarif({ ...report, findings: Array(5001).fill(report.findings[0]) }, bytes));
  assert.throws(() => prepareSarif({ ...report, unparsed: ["other.rs"] }, bytes));
  assert.throws(() => prepareSarif({ ...report, impact: { changed: [] } }, bytes));
  assert.throws(() => prepareSarif({ ...report, baselineId: "1".repeat(64) }, bytes));
  assert.throws(() => prepareSarif(report, Buffer.alloc(16 * 1024 * 1024 + 1)));
});

test("uploaded Rust findings include the guard location without the test or device name", async (t) => {
  const p = inventory(
    t,
    "device.rs",
    `#[test] fn PRIVATE_test() {
    if !PRIVATE_device() { return; }
    assert!(matches_output());
  }`,
  );
  assert.equal(await p.act(p.request), 1);
  const bytes = gunzipSync(Buffer.from(p.uploads[0].sarif, "base64"));
  assert.doesNotMatch(bytes.toString(), /PRIVATE_|matches_output/);
  const { results } = JSON.parse(bytes).runs[0];
  assert.equal(results.length, 1);
  assert.equal(results[0].ruleId, "testing.early-success");
  assert.equal(results[0].locations[0].physicalLocation.region.startLine, 2);
});

test("large static PR snapshots require an explicit bounded setting", async (t) => {
  const p = fixture(t, "large", "a.js", "const a=1;", "debugger;");
  for (const value of ["", "yes", "321", "TRUE"]) {
    await assert.rejects(run({ ...p.env, ALCHEMI_LARGE_SNAPSHOT: value }, offline), /Invalid large snapshot/);
  }
  p.env.ALCHEMI_LARGE_SNAPSHOT = "true";
  assert.equal(await p.act(), 1);
});

test("excluded paths stay unread, are named in every result and require a static PR review", async (t) => {
  const p = fixture(t, "vendored", "a.js", "export const x=1;", "export const x=2;");
  const vendor = join(p.env.GITHUB_WORKSPACE, "vendor/lib");
  mkdirSync(vendor, { recursive: true });
  writeFileSync(join(vendor, "index.js"), "debugger;");
  p.push("export const x=3;");
  assert.equal(await p.act(), 1);
  assert.doesNotMatch(p.comments[0].body, /Not reviewed/);
  // YAML leaves blank lines and may leave spaces around a path.
  p.env.ALCHEMI_EXCLUDE = "\n  vendor/lib \n";
  assert.equal(await p.act(), 0);
  const line = /Not reviewed[\s`·-]+vendor\/lib` · supported files: 1, changed: 1/;
  assert.match(p.comments[0].body, line);
  assert.match(read(p.env.GITHUB_STEP_SUMMARY), line);
  p.env.ALCHEMI_PUBLISH = "false";
  for (const [change, message] of [
    [{ ALCHEMI_EXCLUDE: "vendr" }, /No review\. Check that each excluded path/],
    [{ ALCHEMI_EXCLUDE: "vendor\u0007" }, /Invalid excluded/],
    [{ ALCHEMI_EXCLUDE: "vendor\n".repeat(51) }, /Invalid excluded/],
    [{ ALCHEMI_SPEC: "/trusted/contract.json" }, /static PR/],
    [{ GITHUB_EVENT_NAME: "schedule", GITHUB_SHA: p.pull.head.sha }, /static PR/],
    [{ ALCHEMI_MAX_SOURCE_GROWTH_BYTES: "2" }, /growth limits/],
  ]) {
    await assert.rejects(run({ ...p.env, ...change }, offline), message);
  }
  // A program that read everything has done another review.
  const other = join(p.env.RUNNER_TEMP, "other");
  writeFileSync(
    other,
    `#!/bin/sh\nfor arg; do shift; case $arg in --exclude=*) ;; *) set -- "$@" "$arg";; esac; done\nexec '${cli}' "$@"\n`,
    { mode: 0o700 },
  );
  await assert.rejects(run({ ...p.env, ALCHEMI_BIN: other }, offline), /Unexpected or stale/);
});
