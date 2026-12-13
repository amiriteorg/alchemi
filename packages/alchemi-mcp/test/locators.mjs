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

const fixtures = fileURLToPath(new URL("../../../fixtures", import.meta.url));

test("role and label checks retain anonymous evidence and bind every repair", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-locators-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "site"), list = join(dir, "brief.md");
  cpSync(join(fixtures,"studio-booking"),root,{recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const source = readFileSync(join(fixtures,"checklists/booking.md"),"utf8");
  writeFileSync(list,source);
  const image = process.env.ALCHEMI_BROWSER_IMAGE;
  const client = new Client({name:"locator-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",join(fixtures,"checklists/booking.json"),"--audit-checklist",list,
      "--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--enable-repairs"],
  }));
  async function call(name,args={},fail=false) {
    const out = await client.callTool({name,arguments:args},undefined,{timeout:120000});
    assert.doesNotMatch(JSON.stringify(out),/PRIVATE_|Hours|Preview cost|Estimate|\$24|\$72|defaultValue/);
    assert.equal(Boolean(out.isError),fail,JSON.stringify(out.content));
    return out.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.requirements[0].status,"passed");
  const runs = audit.requirements[1].journeys;
  assert.deepEqual(runs.map(j=>j.mismatches),[["@1"],["@1"]]);
  assert.deepEqual(runs[0].selectors.steps.map(t=>t.by),["label","button","status"]);
  assert.deepEqual(runs[0].selectors.assertions,[{by:"status"}]);
  for(const tamper of [
    j=>delete j.selectors, j=>j.selectors.steps.pop(),
    j=>j.selectors.steps[1].by="link", j=>j.selectors.steps[0].problem="missing",
    j=>j.selectors.assertions[0].by="id", j=>j.mismatches=["@2"],
    j=>j.completedSteps--, j=>j.status="passed", j=>j.mismatches=[],
  ]){
    const bad=structuredClone(audit);
    tamper(bad.requirements[1].journeys[0]);
    assert.equal(consistentChecks(bad),false,String(tamper));
  }
  const path=join(root,"booking.mjs"), original=readFileSync(path,"utf8");
  const lines=original.split("\n"), i=lines.findIndex(line=>line.includes("defaultValue"));
  const unifiedDiff="--- a/booking.mjs\n+++ b/booking.mjs\n@@ -"+(i+1)+" +"+(i+1)+" @@\n-"+
    lines[i]+"\n+"+lines[i].replace("defaultValue","value")+"\n";
  const request = {snapshotId:audit.snapshotId, unifiedDiff};
  writeFileSync(list,source.replace("Hours","PRIVATE_label"));
  await call("alchemi_verify_repair",request,true);
  writeFileSync(list,source);
  const proof=await call("alchemi_verify_repair",request);
  assert.equal(proof.verified,true);
  assert.deepEqual(proof.attempts[0].resolved,["QUOTE journey 1","QUOTE journey 2"]);
  assert.equal(readFileSync(path,"utf8"),original);
  const page=join(root,"index.html");
  writeFileSync(page,readFileSync(page,"utf8").replace("</form>","<button>Preview cost</button></form>"));
  const stopped=await call("alchemi_audit");
  assert.equal(stopped.verdict,"failed");
  for(const j of stopped.requirements[1].journeys){
    assert.equal(j.completedSteps,1);
    assert.deepEqual(j.selectors.steps[1],{by:"button",problem:"ambiguous"});
    assert.deepEqual(j.mismatches,[]);
  }
});
