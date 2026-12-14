import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { bisectReport, consistentBisect } from "../dist/bisect.js";

const server = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/" + file, import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const socket = process.env.ALCHEMI_DOCKER_SOCKET;

test("operator pins both commits and the contract before exposing bisect", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-bisect-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fixture("test-replay/base"), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q");
  const commit = version => {
    cpSync(fixture("test-replay/" + version + "/price.mjs"), join(root, "price.mjs"));
    git("add", ".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
    return git("rev-parse","HEAD");
  };
  const [good,first,,bad] = ["base","change","base","change"].map(commit);
  const start = async flags => {
    const client = new Client({name:"local-bisect",version:"1"});
    t.after(() => client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath, stderr:"pipe", args:[server,"--root",root,...flags],
    }));
    return client;
  };
  const name = "alchemi_bisect";
  const runtime = ["--sandbox-image",image,"--docker-socket",socket];
  const pin = ["--bisect-good",good,"--bisect-bad",bad,"--bisect-spec",fixture("bisect/contract.json")];
  const disabled = await start(runtime);
  assert.ok(!(await disabled.listTools()).tools.some(t => t.name === name));
  for (const flags of [pin, [...runtime,...pin.slice(0,4)],
      [...runtime,...pin.with(3,"HEAD")], [...runtime,...pin.with(3,good)], [...runtime,...pin.with(5,"relative")]]) {
    const result = spawnSync(process.execPath,[server,"--root",root,...flags],{encoding:"utf8",timeout:10000});
    assert.equal(result.status,2);
    assert.match(result.stderr,/--bisect-good/);
  }
  const client = await start([...pin,...runtime]);
  const key = "PRICE case 1";
  const call = args => client.callTool({name,arguments:{test:key,...args}},undefined,{timeout:150000});
  for (const input of [{bad:good},{root:dir},{spec:"outside.json"},{image},{test:"npm test"},{test:"PRICE case 0"}]) {
    assert.equal((await call(input)).isError,true);
  }
  for (const test of [key, "node:test"]) {
    const response = await call({test});
    assert.ok(!response.isError, JSON.stringify(response.content));
    assert.doesNotMatch(JSON.stringify(response),/four dollar|bulk discount|price\.mjs|return items/);
    const report = response.structuredContent;
    assert.equal(report.firstBad, first);
    assert.equal(report.lastGood, good);
    const valid = (r, code = 0) => consistentBisect(bisectReport.parse(r), code, test, good, bad, image);
    assert.ok(valid(report));
    assert.ok(!valid(report, 2));
    for (const change of [
      r => r.firstBad = bad, r => r.lastGood = first, r => r.history.reverse(),
      r => r.history[1] = good, r => r.image = "sha256:" + "0".repeat(64),
      r => r.probes.pop(), r => r.probes.push(r.probes.at(-1)), r => r.probes.reverse(),
      r => r.probes[1].snapshotId = r.probes[0].snapshotId,
      r => r.probes[1].attempts[0].signal = "passed",
      r => r.probes[1].attempts.forEach(a => a.signal = "journey-mismatch"),
    ]) {
      const altered = structuredClone(report);
      change(altered);
      assert.ok(!valid(altered), String(change));
    }
    const short = structuredClone(report);
    short.firstBad = short.lastGood = null;
    short.probes.length = 2;
    const attempts = short.probes[1].attempts;
    if (test === "node:test") {
      for (const a of attempts) a.suite.suiteId = a.suite.failureId = "a".repeat(64);
      short.verdict = "suite-changed";
      assert.ok(valid(short, 2));
      delete attempts[0].suite.failureId;
      assert.ok(!valid(short, 2));
    } else {
      short.verdict = "unstable";
      attempts[1].signal = "passed";
      assert.ok(valid(short, 2));
      attempts[1].signal = "unverified";
      assert.ok(!valid(short, 2));
      short.verdict = "incomplete";
      assert.ok(valid(short, 2));
    }
  }
  assert.equal(git("status","--porcelain"),"");
});
