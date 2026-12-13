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

for (const restart of [false,true]) test((restart ? "Restart" : "Reload")+" checks bind each fill and both views to verified repairs", async t => {
  const marker = restart ? "verifyOnRestart" : "verifyOnReload";
  const phase = restart ? "afterRestart" : "afterReload";
  const requirement = restart ? "RETURN" : "RESTORE";
  const example = restart ? "restart" : "restore";
  const dir = mkdtempSync(join(tmpdir(), "alchemi-persistence-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "site"), list = join(dir, "brief.md");
  cpSync(join(fixtures,"save-draft"),root,{recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  if (restart) cpSync(join(fixtures,"checklists/session.mjs"),join(root,"draft.mjs"));
  else git("apply","--unidiff-zero",join(fixtures,"checklists/draft.patch"));
  git("add","draft.mjs","index.html");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const source = readFileSync(join(fixtures,"checklists/"+example+".md"),"utf8");
  writeFileSync(list,source);
  const image = process.env.ALCHEMI_BROWSER_IMAGE;
  const client = new Client({name:"persistence-test",version:"1.0.0"});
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
  assert.equal(audit.checklist.entries[0].scenarios[0].steps[0][marker],true);
  const runs = audit.requirements[1].journeys;
  assert.equal(runs.length,2);
  for(const j of runs){
    assert.equal(j.transition.step,2);
    assert.deepEqual(j.transition.checks,[{assertion:1,reference:"@1",before:"passed",after:"passed",withoutAction:"passed"}]);
    assert.deepEqual(j.mismatches,[]);
    assert.deepEqual(j.reloadChecks,[{step:1,distinctStart:"passed",beforeReload:"passed",
      ...(restart ? {afterReload:"passed",afterRestart:"failed"} : {afterReload:"failed"})}]);
  }
  for(const tamper of [
    j=>delete j.reloadChecks, j=>delete j.selectors, j=>j.reloadChecks[0].step++,
    j=>j.reloadChecks[0][phase]="passed", j=>j.reloadChecks[0][phase]="unverified",
    j=>delete j.reloadChecks[0][phase], j=>j.reloadChecks[0].afterReload="unverified",
    (_,a)=>a.checklist.entries[0].scenarios[0].steps[0][restart?"verifyOnReload":"verifyOnRestart"]=true,
    j=>j.reloadChecks[0].beforeReload="unverified", j=>j.reloadChecks[0].distinctStart="unverified",
    j=>j.reloadChecks.push(j.reloadChecks[0]), j=>j.status="passed",
    (_,a)=>delete a.checklist.entries[0].scenarios[0].steps[0][marker],
    (_,a)=>a.checklist.entries[0].scenarios[0].steps[0].action="click",
  ]){
    const bad=structuredClone(audit);
    tamper(bad.requirements[1].journeys[0],bad);
    assert.equal(consistentChecks(bad),false,String(tamper));
  }
  const unifiedDiff=readFileSync(join(fixtures,"checklists/"+example+".patch"),"utf8");
  const file=join(root,"draft.mjs");
  const original=readFileSync(file,"utf8");
  const request = {snapshotId:audit.snapshotId, unifiedDiff};
  writeFileSync(list,restart ? source.replace('on restart','on reload') : source.replace(' and verify on reload',''));
  await call("alchemi_verify_repair",request,true);
  writeFileSync(list,source);
  const proof=await call("alchemi_verify_repair",request);
  assert.equal(proof.verified,true);
  assert.deepEqual(proof.attempts[0].resolved,[requirement+" journey 1",requirement+" journey 2"]);
  for(const run of [proof.attempts[0].candidate,proof.attempts[0].confirmation]){
    assert.deepEqual(run.outcomes,{
      "FINAL journey 1":"passed",[requirement+" journey 1"]:"passed",[requirement+" journey 2"]:"passed",
    });
  }
  assert.equal(readFileSync(file,"utf8"),original);
});
