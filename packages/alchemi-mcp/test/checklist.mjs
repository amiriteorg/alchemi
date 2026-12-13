import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentChecks } from "../dist/audit.js";

const server = fileURLToPath(new URL("../dist/server.js",import.meta.url));

test("an operator checklist needs an independent contract and an absolute path", () => {
  for (const extra of [["--audit-checklist",join(tmpdir(),"list.md")],
    ["--audit-spec",join(tmpdir(),"contract.json"),"--audit-checklist","list.md"]]) {
    const r = spawnSync(process.execPath,[server,"--root",tmpdir(),...extra],{encoding:"utf8"});
    assert.equal(r.status,2);
    assert.match(r.stderr,/--audit-checklist/);
  }
});

test("checklist examples bind the audit, repair and mutation witnesses without exposing the brief",async t=>{
  const dir = mkdtempSync(join(tmpdir(),"alchemi-checklist-"));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project");
  cpSync(fileURLToPath(new URL("../../../fixtures/challenge-discount",import.meta.url)),root,{recursive:true});
  const git = (...args) => execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir,"reviewed.json"), list = join(dir,"scope.md");
  // The original contract checks a regular order. Only the checklist exercises the exact threshold.
  writeFileSync(spec,JSON.stringify({version:1,requirements:[{
    id:"BULK",title:"PRIVATE_TITLE",cases:[{module:"src/price.mjs",export:"price",args:[3],expect:15}],
  }]}));
  const brief = "# PRIVATE_BRIEF\n- [x] `BULK` PRIVATE_TITLE\n| Module | Export | Args | Expect |\n| --- | --- | --- | --- |\n| src/price.mjs | price | [10] | 40 |\n";
  writeFileSync(list,brief);
  const path = join(root,"src/price.mjs");
  const good = readFileSync(path,"utf8");
  const bad = good.replace(">=",">");
  writeFileSync(path,bad);
  const client = new Client({name:"checklist-test",version:"1.0.0"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[server,"--root",root,"--audit-spec",spec,"--audit-checklist",list,
      "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs"],
  }));
  async function call(name,args={},fail=false) {
    const out=await client.callTool({name,arguments:args});
    assert.doesNotMatch(JSON.stringify(out),/PRIVATE_|Expected 40|received 50/);
    assert.equal(Boolean(out.isError),fail,JSON.stringify(out.content));
    return out.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.requirements[0].cases.length,2);
  assert.deepEqual(audit.checklist.entries[0].exampleLines,[5]);
  assert.equal(consistentChecks(audit),true);
  const invalid = structuredClone(audit);
  invalid.checklist.entries[0].exampleLines=[1];
  assert.equal(consistentChecks(invalid),false);
  invalid.checklist=audit.checklist;
  invalid.requirements[0].cases[0].samples=0;
  assert.equal(consistentChecks(invalid),false);
  invalid.requirements[0].cases[0].samples=1;
  invalid.requirements[0].status="passed";
  assert.equal(consistentChecks(invalid),false);
  const unifiedDiff = "--- a/src/price.mjs\n+++ b/src/price.mjs\n@@ -2 +2 @@\n-  return items > 10 ? items * 4 : items * 5;\n+  return items >= 10 ? items * 4 : items * 5;\n";
  const request = {snapshotId:audit.snapshotId,unifiedDiff};
  writeFileSync(list,brief.replace("[x]","[ ]"));
  await call("alchemi_verify_repair",request,true);
  writeFileSync(list,brief);
  const fixed=await call("alchemi_verify_repair",request);
  assert.equal(fixed.verified,true);
  assert.deepEqual(fixed.attempts[0].resolved,["BULK case 2"]);
  assert.equal(readFileSync(path,"utf8"),bad);
  writeFileSync(path,good);
  const after = await call("alchemi_audit");
  assert.equal(after.verdict,"passed");
  assert.equal(after.snapshotId,fixed.attempts[0].confirmation.snapshotId);
  const challenge = await call("alchemi_challenge_tests",{snapshotId:after.snapshotId});
  assert.equal(challenge.summary.confirmedGaps,1);
  assert.ok(challenge.trials.some(t=>t.witnesses.includes("BULK case 2")));
});
