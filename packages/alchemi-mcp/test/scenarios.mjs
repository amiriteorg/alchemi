import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentChecks } from "../dist/audit.js";
import { consistentRepair } from "../dist/repair.js";

const fixtures = fileURLToPath(new URL("../../../fixtures", import.meta.url));

test("an operator scenario binds both viewports to an audit and to a repair", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-scenarios-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "site"), list = join(dir, "brief.md");
  cpSync(join(fixtures,"audit-browser"),root,{recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const source = readFileSync(join(fixtures,"checklists/tickets.md"),"utf8");
  writeFileSync(list,source);
  const image = process.env.ALCHEMI_BROWSER_IMAGE;
  const client = new Client({name:"scenario-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",join(fixtures,"checklists/basic-tickets.json"),"--audit-checklist",list,
      "--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--enable-repairs"],
  }));
  async function call(name,args={},fail=false) {
    const out = await client.callTool({name,arguments:args},undefined,{timeout:120000});
    assert.doesNotMatch(JSON.stringify(out),/PRIVATE_|\$36|\$12|defaultValue/);
    assert.equal(Boolean(out.isError),fail,JSON.stringify(out.content));
    return out.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.requirements[0].cases[0].status,"passed");
  assert.deepEqual(audit.checklist.entries[0].scenarios[0].viewports,["desktop","mobile"]);
  for(const tamper of [
    s => s.firstJourney++, s => s.steps[0].line = 1, s => s.viewports.pop(),
    s => s.viewports.reverse(), s => s.assertions[0].id = "elsewhere",
    (_,j) => j.completedSteps++, (_,j) => j.status = "passed",
    (_,j) => j.mismatches.push("amount"), (_,j) => j.loadedAssets = [],
    (_,j) => j.loadMs = null,
  ]) {
    const bad=structuredClone(audit);
    tamper(bad.checklist.entries[0].scenarios[0],bad.requirements[0].journeys[0]);
    assert.equal(consistentChecks(bad),false,String(tamper));
  }
  const line = readFileSync(join(root,"checkout.mjs"),"utf8").split("\n")[6];
  const css = readFileSync(join(root,"style.css"),"utf8").split("\n")[1];
  const unifiedDiff = "diff --git a/checkout.mjs b/checkout.mjs\n--- a/checkout.mjs\n+++ b/checkout.mjs\n@@ -7 +7 @@\n-"+line+"\n+"+
    line.replace("defaultValue","value")+"\ndiff --git a/style.css b/style.css\n--- a/style.css\n+++ b/style.css\n@@ -2 +2 @@\n-"+css+"\n+"+
    css.replace("520px","min(520px, 100%)")+"\n";
  const request = {snapshotId:audit.snapshotId,unifiedDiff};
  writeFileSync(list,source.replace("click","wait for"));
  await call("alchemi_verify_repair",request,true);
  writeFileSync(list,source);
  const proof=await call("alchemi_verify_repair",request);
  assert.equal(proof.verified,true);
  const required=new Map([["TICKETS journey 1","failed"],["TICKETS journey 2","failed"]]);
  const check=() => consistentRepair(proof,0,audit.snapshotId,image,unifiedDiff,undefined,{},required);
  assert.ok(check());
  for(const run of [proof.baseline,proof.attempts[0].candidate,proof.attempts[0].confirmation]){
    delete run.outcomes["TICKETS journey 2"];
  }
  proof.attempts[0].resolved.pop();
  assert.equal(check(),false);
  assert.equal(readFileSync(join(root,"checkout.mjs"),"utf8").split("\n")[6],line);
  writeFileSync(list,source.replace('"3"','"PRIVATE_INPUT"').replace('"$36"','"PRIVATE_EXPECT"'));
  const stopped = await call("alchemi_audit");
  assert.equal(stopped.verdict,"failed");
  assert.equal(stopped.requirements[0].journeys[0].completedSteps,0);
});
