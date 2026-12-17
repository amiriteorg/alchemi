import { challengeSlots } from "../dist/challenge.js";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentStrength } from "../dist/strengthen.js";
import { consistentChecks } from "../dist/audit.js";

test("the SDK binds Node test evidence to the audited suite across tools", async t => {
  const root = mkdtempSync(join(tmpdir(), "alchemi-node-"));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  mkdirSync(join(root, "src"));
  const file = join(root, "src/price.mjs");
  const source = "export function price(n) { return n >= 10 ? 40 : 5; }";
  writeFileSync(file, source + "\n");
  const tests = join(root, "price.test.mjs");
  const body = 'import {test} from "node:test"; import assert from "node:assert/strict";\n' +
    'import {price} from "./src/price.mjs";\n' +
    'test("PRIVATE_SMALL",()=>assert.equal(price(3),5));\n' +
    'test("PRIVATE_LARGE",()=>assert.equal(price(20),40));\n';
  writeFileSync(tests, body + 'test.skip("PRIVATE_PENDING",()=>{});\n');
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = fileURLToPath(new URL("../../../fixtures/node-tests/bulk.json", import.meta.url));
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-strengthening","--enable-repairs"],
  });
  const client = new Client({name:"node-collection",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  async function call(name, args={}) {
    const result = await client.callTool({name, arguments:args}, undefined, {timeout:180000});
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|return n|diff --git/);
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  const pending = await call("alchemi_audit");
  assert.equal(pending.verdict,"incomplete");
  assert.equal(pending.checks[0].suite.skipped,1);
  writeFileSync(tests,body);
  const audit = await call("alchemi_audit");
  const {snapshotId} = audit;
  const {suite} = audit.checks[0];
  assert.equal(audit.verdict,"passed");
  assert.equal(suite.passed,2);
  assert.equal(suite.minTests,2);
  assert.equal(consistentChecks(audit),true);
  for (const tamper of [
    r=>r.checks[0].suite.passed++,
    r=>r.checks[0].suite.minTests++,
    r=>r.checks[0].suite.framework="pytest",
    r=>r.image=undefined,
    r=>r.checks.push(r.checks[0]),
    r=>{r.checks[0].suite.passed--; r.checks[0].suite.skipped++;},
  ]) {
    const changed = structuredClone(audit);
    tamper(changed);
    assert.equal(consistentChecks(changed),false);
  }
  const challenge = await call("alchemi_challenge_tests",{snapshotId});
  assert.equal(challenge.summary.confirmedGaps,1);
  assert.equal(challenge.baseline[0].suiteId,suite.id);
  const report = await call("alchemi_strengthen_tests",{snapshotId});
  assert.equal(report.verified,true);
  assert.equal(report.retainedSuiteId,suite.id);
  assert.equal(report.candidateCount,3);
  assert.equal(report.tests[0].controls[0].name,"node:test");
  const valid = r=>consistentStrength(r,0,snapshotId,image,new Set(["BULK case 1"]),challengeSlots(audit),suite);
  assert.equal(valid(report),true);
  for (const tamper of [
    r=>r.before.nodeTests.minTests--,
    r=>r.after.nodeTests.minTests--,
    r=>r.candidateCount++,
    r=>r.retainedSuiteId="a".repeat(64),
    r=>r.tests[0].controls[1].suite.minTests--,
    r=>r.replays[0].controls[1].suite.id=suite.id,
  ]) {
    const changed = structuredClone(report);
    tamper(changed);
    assert.equal(valid(changed),false);
  }
  const broken = source.replace(">=",">");
  writeFileSync(file,broken+"\n");
  const failed = await call("alchemi_audit");
  assert.equal(failed.verdict,"failed");
  const unifiedDiff = "--- a/src/price.mjs\n+++ b/src/price.mjs\n@@ -1 +1 @@\n-"+broken+"\n+"+source+"\n";
  const repair = await call("alchemi_verify_repair",{snapshotId:failed.snapshotId, unifiedDiff});
  assert.equal(repair.verified,true);
  for (const run of [repair.attempts[0].candidate,repair.attempts[0].confirmation]) {
    assert.equal(run.suiteId,suite.id);
    assert.equal(run.checks["node:test"],"passed");
  }
  assert.equal(readFileSync(file,"utf8"),broken+"\n");
  assert.equal(readFileSync(tests,"utf8"),body);
});
