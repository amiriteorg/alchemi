import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentReview, reviewReport } from "../dist/review.js";

const server = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/" + file, import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const socket = process.env.ALCHEMI_DOCKER_SOCKET;

test("the operator controls the revision and the two isolated executions", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-review-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fixture("combined-reviews"), root, {recursive:true});
  const quote = join(root,"src/quote.mjs");
  cpSync(fixture("git-review/base.mjs"), quote);
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  const base = git("rev-parse","HEAD");
  cpSync(fixture("combined-reviews/src/quote.mjs"),quote);
  cpSync(fixture("git-review/refund.mjs"),join(root,"src/refund.mjs"));
  const state = git("status","--porcelain");
  const spec = fixture("combined-reviews/alchemi.audit.json");
  const start = async flags => {
    const client = new Client({name:"local-review",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath, stderr:"pipe", args:[server,"--root",root,...flags],
    }));
    return client;
  };
  const enabled = async client => (await client.listTools()).tools.some(t=>t.name==="alchemi_review");
  const review = (client,args={})=>client.callTool({name:"alchemi_review",arguments:args},undefined,{timeout:150000});
  const binary = ["--sandbox-image",image,"--docker-socket",socket];
  const pin = ["--review-base",base];
  for (const flags of [["--review-spec",spec,...binary],[...pin,"--review-spec",spec],["--review-base=--help"]]) {
    const result = spawnSync(process.execPath,[server,"--root",root,...flags],{encoding:"utf8"});
    assert.equal(result.status,2);
    assert.match(result.stderr,/--review-base/);
  }
  assert.equal(await enabled(await start([])),false);
  const offline = await start([...pin,...binary]);
  assert.ok(await enabled(offline));
  for (const arg of [{base:"HEAD"},{spec:"outside.json"},{root:dir},{sandboxImage:image}]) {
    assert.equal((await review(offline,arg)).isError,true);
  }
  const staticReport = (await review(offline)).structuredContent;
  assert.equal(staticReport.behavior,"unverified");
  assert.equal(staticReport.comparison,undefined);
  assert.ok(staticReport.findings.some(f=>f.rule==="quality.stub" && f.line===2));
  assert.equal(consistentReview({...staticReport,behavior:"passed"},1,base),false);
  const client = await start([...pin,...binary,"--review-spec",spec]);
  const response = await review(client);
  assert.ok(!response.isError,JSON.stringify(response.content));
  assert.doesNotMatch(JSON.stringify(response),/export function|return \{|const subtotal|The \$4 unit price/);
  const result = response.structuredContent;
  assert.deepEqual(result.comparison.regressions,["BULK case 1","SHIP case 1"]);
  assert.equal(result.comparison.current.checks["node:test"],"passed");
  assert.equal(result.verdict,"blocked");
  assert.equal(result.behavior,"failed");
  assert.deepEqual(result.impact.tests,["test/quote.test.mjs"]);
  assert.equal(git("status","--porcelain"),state);
  const valid = r=>consistentReview(reviewReport.parse(r),1,base,image);
  assert.ok(valid(result));
  for (const mutate of [
    r=>r.comparison.regressions.pop(),r=>r.comparison.suiteChanged=true,
    r=>r.behavior="passed",r=>r.comparison.current.snapshotId=r.baselineId,
    r=>r.comparison.image="other",r=>r.baseCommit="0".repeat(40),
    r=>r.comparison.current.verdict="incomplete",
    r=>delete r.comparison.baseline.suiteId,
    r=>r.comparison.current.outcomes["EXTRA case 1"]="passed",
    r=>delete r.comparison.current.skippedTests,
    r=>r.comparison.baseline.outcomes["BULK case 1"]="failed",
    r=>r.comparison.current.checks["node:test"]="unverified",r=>delete r.comparison,
  ]) {
    const copy=structuredClone(result);
    mutate(copy);
    assert.equal(valid(copy),false,String(mutate));
  }
  writeFileSync(quote,"export const unfinished = ;");
  const broken=(await review(offline)).structuredContent;
  assert.equal(broken.verdict,"incomplete");
  assert.deepEqual(broken.unparsed,["src/quote.mjs"]);
});
