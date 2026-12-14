import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentTriage, triageReport } from "../dist/triage.js";

const server = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const binary = fileURLToPath(new URL("../../../target/release/alchemi", import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/triage/" + file, import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const socket = process.env.ALCHEMI_DOCKER_SOCKET;

test("triage accepts only the pinned run and requires two passing restoration controls", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-triage-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fixture(""), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  const commit = () => {
    git("add", ".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  };
  git("init","-q");
  commit();
  rmSync(join(root, "rate.mjs"));
  commit();
  const runtime = ["--sandbox-image",image,"--docker-socket",socket];
  const spec = fixture("contract.json");
  const bundle = join(dir, "ci");
  const result = spawnSync(binary, ["ci",root,"--base","HEAD^","--spec",spec,"--output",bundle,...runtime],
    {encoding:"utf8",timeout:60000});
  assert.equal(result.status, 1, result.stderr);
  const path = join(bundle, "review.json");
  const runId = createHash("sha256").update(readFileSync(path)).digest("hex");
  const pin = ["--triage-run",runId,"--triage-report",path,"--triage-spec",spec];
  const start = async flags => {
    const client = new Client({name:"local-triage",version:"1"});
    t.after(() => client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath, stderr:"pipe", args:[server,"--root",root,...flags],
    }));
    return client;
  };
  const name = "alchemi_triage_ci";
  const disabled = await start(runtime);
  assert.ok(!(await disabled.listTools()).tools.some(t => t.name === name));
  for (const flags of [pin, [...runtime,...pin.slice(0,4)],
      [...runtime,...pin.with(1,"HEAD")], [...runtime,...pin.with(3,"relative")]]) {
    const result = spawnSync(process.execPath,[server,"--root",root,...flags],{encoding:"utf8",timeout:10000});
    assert.equal(result.status,2);
    assert.match(result.stderr,/--triage-run/);
  }
  const client = await start([...pin,...runtime]);
  const key = "PRICE case 1";
  const call = args => client.callTool({name,arguments:{test:key,runId,...args}},undefined,{timeout:150000});
  for (const input of [{runId:"a".repeat(64)},{report:path},{root:dir},{spec},{image},{test:"npm test"}]) {
    assert.equal((await call(input)).isError,true);
  }
  const response = await call({});
  assert.ok(!response.isError, JSON.stringify(response.content));
  assert.doesNotMatch(JSON.stringify(response),/price\.mjs|rate\.mjs|Orders of|review\.json|return items/);
  const report = response.structuredContent;
  assert.equal(report.verdict, "dependency");
  assert.equal(report.current.commit, git("rev-parse","HEAD"));
  const valid = (r, code = 0) => consistentTriage(triageReport.parse(r), code, key, runId, image);
  assert.ok(valid(report));
  assert.ok(!valid(report, 2));
  for (const change of [
    r => r.runId = "a".repeat(64), r => r.test = "PRICE case 2",
    r => r.current.commit = r.baseline.commit, r => r.health = [false,false],
    r => r.current.inputId = r.baseline.inputId, r => r.verdict = "regression",
    r => r.restoration = null, r => r.restoration.inputId = r.current.inputId,
    r => r.restoration.attempts[1].signal = "output-mismatch",
    r => r.baseline.attempts[0].signal = "unverified",
  ]) {
    const altered = structuredClone(report);
    change(altered);
    assert.ok(!valid(altered), String(change));
  }
  const other = structuredClone(report);
  other.restoration = null;
  other.current.recorded = "failed";
  other.current.attempts = [{signal:"output-mismatch"},{signal:"output-mismatch"}];
  other.verdict = "regression";
  assert.ok(valid(other));
  other.current.attempts[0].signal = "passed";
  assert.ok(!valid(other));
  other.verdict = "flaky";
  assert.ok(valid(other));
  other.verdict = "infrastructure";
  other.health = [false,false];
  for (const side of [other.baseline,other.current]) {
    side.recorded = "unverified";
    side.attempts = [{signal:"unverified"},{signal:"unverified"}];
  }
  assert.ok(valid(other));
  other.health[0] = true;
  assert.ok(!valid(other));
  other.verdict = "inconclusive";
  assert.ok(valid(other, 2));
  writeFileSync(path, "{}");
  assert.equal((await call({})).isError, true);
  assert.equal(git("status","--porcelain"),"");
});
