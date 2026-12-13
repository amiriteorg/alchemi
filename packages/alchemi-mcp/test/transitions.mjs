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

test("controlled journeys bind the trigger, control and both views to verified evidence", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-transitions-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "site"), list = join(dir, "brief.md");
  cpSync(join(fixtures,"save-draft"),root,{recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const source = readFileSync(join(fixtures,"checklists/draft.md"),"utf8");
  writeFileSync(list,source);
  const image = process.env.ALCHEMI_BROWSER_IMAGE;
  const client = new Client({name:"transition-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",join(fixtures,"checklists/draft.json"),"--audit-checklist",list,
      "--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--enable-repairs"],
  }));
  async function call(name,args={},fail=false) {
    const out = await client.callTool({name,arguments:args},undefined,{timeout:180000});
    assert.doesNotMatch(JSON.stringify(out),/Spring notes|Save draft|Draft state|Unsaved|Saved|PRIVATE_/);
    assert.equal(Boolean(out.isError),fail,JSON.stringify(out.content));
    return out.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.requirements[0].status,"passed");
  assert.equal(audit.checklist.entries[0].scenarios[0].assertions[0].change,true);
  const runs = audit.requirements[1].journeys;
  assert.equal(runs.length,2);
  for(const j of runs){
    assert.equal(j.transition.step,2);
    assert.deepEqual(j.transition.checks,[{assertion:1,reference:"@1",before:"failed",after:"passed",withoutAction:"failed"}]);
    assert.deepEqual(j.mismatches,[]);
  }
  for(const tamper of [
    j=>delete j.transition, j=>delete j.selectors, j=>j.transition.step--,
    j=>j.transition.action="fill", j=>j.transition.controlMs=null,
    j=>j.transition.checks[0].reference="@2", j=>j.transition.checks[0].after="failed",
    j=>j.transition.checks[0].before="unverified", j=>j.transition.checks.pop(),
    j=>j.transition.checks.push(j.transition.checks[0]), j=>j.status="passed",
    (_,a)=>delete a.checklist.entries[0].scenarios[0].assertions[0].change,
  ]){
    const bad=structuredClone(audit);
    tamper(bad.requirements[1].journeys[0],bad);
    assert.equal(consistentChecks(bad),false,String(tamper));
  }
  const unifiedDiff=readFileSync(join(fixtures,"checklists/draft.patch"),"utf8");
  const file=join(root,"draft.mjs");
  const original=readFileSync(file,"utf8");
  const request = {snapshotId:audit.snapshotId, unifiedDiff};
  writeFileSync(list,source.replace('changes from "Unsaved" to','shows'));
  await call("alchemi_verify_repair",request,true);
  writeFileSync(list,source);
  const proof=await call("alchemi_verify_repair",request);
  assert.equal(proof.verified,true);
  assert.deepEqual(proof.attempts[0].resolved,["SAVE journey 1","SAVE journey 2"]);
  for(const run of [proof.attempts[0].candidate,proof.attempts[0].confirmation]){
    assert.deepEqual(run.outcomes,{"FINAL journey 1":"passed","SAVE journey 1":"passed","SAVE journey 2":"passed"});
  }
  assert.equal(readFileSync(file,"utf8"),original);
});
