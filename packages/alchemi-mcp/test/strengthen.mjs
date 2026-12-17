import { challengeSlots } from "../dist/challenge.js";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentStrength, strengthReport } from "../dist/strengthen.js";

test("test generation requires explicit operator settings", () => {
  const result = spawnSync(process.execPath, [
    fileURLToPath(new URL("../dist/server.js",import.meta.url)), "--root",tmpdir(),"--enable-strengthening",
  ],{encoding:"utf8"});
  assert.equal(result.status, 2);
  assert.match(result.stderr,/--audit-spec/);
});

test("verify test-only improvements through the SDK without transmitting test source", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-strengthen-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/challenge-discount", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir,"acceptance.json");
  const contract = JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  contract.requirements[0].title = "PRIVATE_CLAIM";
  contract.requirements[0].cases[0].args.push("PRIVATE_INPUT");
  writeFileSync(spec,JSON.stringify(contract));
  const file = join(root,"src/price.mjs");
  const original = readFileSync(file,"utf8") + "// PRIVATE_SOURCE\n";
  writeFileSync(file,original);
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-strengthening"],
  });
  const client = new Client({name:"strengthen-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  const name = "alchemi_strengthen_tests";
  const invoke = snapshotId => client.callTool({name,arguments:{snapshotId}});
  const tools = (await client.listTools()).tools.map(t=>t.name);
  assert.ok(tools.includes(name));
  assert.ok(!tools.includes("alchemi_challenge_tests"));
  assert.equal((await invoke("a".repeat(64))).isError,true);
  const audit=(await client.callTool({name:"alchemi_audit", arguments:{}})).structuredContent;
  const snapshot=audit.snapshotId;
  assert.equal(audit.verdict,"passed");
  const result=await invoke(snapshot);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|test from|diff --git|return items|"args"|"expect"/);
  const report=result.structuredContent;
  assert.equal(report.verified,true);
  assert.equal(report.before.summary.detected,2);
  assert.equal(report.after.summary.detected,3);
  assert.equal(report.after.summary.confirmedGaps,0);
  assert.deepEqual(report.tests[0].witnesses,["BULK case 1"]);
  assert.equal(readFileSync(file,"utf8"),original);
  assert.throws(()=>readFileSync(join(root,report.tests[0].file)),/ENOENT/);
  const check=r=>consistentStrength(r,0,snapshot,image,new Set(["BULK case 1"]),challengeSlots(audit));
  assert.equal(check(report),true);
  for(const tamper of [
    r=>r.before.summary.confirmedGaps++,
    r=>r.tests[0].witnesses.push(r.tests[0].witnesses[0]),
    r=>{
      // Matching before/after failures are still invalid outside the audit.
      for (const phase of [r.before,r.after]) {
        const trial=phase.trials.find(t=>t.result==="detected" && r.before.trials.some(b=>b.id===t.id && b.result==="detected"));
        for (const run of trial.runs) run.failures.push("UNKNOWN case 1");
      }
    },
    r=>r.after.trials[0].id="a".repeat(64),
    r=>r.after.trials[0].runs.pop(),
    r=>r.after.baseline[0].test="failed",
    r=>r.replays[0].trialId="b".repeat(64),
    r=>r.tests[0].witnesses[0]="UNKNOWN case 1",
    r=>r.tests[0].controls[0].status="passed",
    r=>r.replays[0].controls[1].status="failed",
    r=>r.tests[0].controls.pop(),
    r=>r.diffId=null,
  ]) {
    const changed=structuredClone(report);
    tamper(changed);
    assert.equal(check(changed),false);
  }
  assert.equal(strengthReport.safeParse({...report,patch:"unwanted"}).success,false);
  writeFileSync(file,original.replace(">=",">"));
  assert.equal((await invoke(snapshot)).isError,true);
  assert.equal((await client.callTool({name:"alchemi_audit",arguments:{}})).structuredContent.verdict,"failed");
  writeFileSync(file,original);
  assert.equal((await invoke(snapshot)).isError,true);
});
