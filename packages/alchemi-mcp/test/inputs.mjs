import { challengeSlots } from "../dist/challenge.js";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { auditReport, consistentChecks } from "../dist/audit.js";
import { compareInputs, consistentComparison } from "../dist/compare.js";
import { consistentRepair } from "../dist/repair.js";
import { consistentStrength } from "../dist/strengthen.js";

const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const fixture = fileURLToPath(new URL("../../../fixtures/queue-node",import.meta.url));
const file = "src/queue.mjs";
const copy = "export async function first(a) { return a.slice().sort()[0] ?? null; }";
const inplace = copy.replace(".slice()", "");
const key = "QUEUE case 1 inputs";

async function session(t, compare=false) {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-inputs-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), ref=join(dir,"ref"), spec=join(dir,"contract.json");
  cpSync(fixture,root,{recursive:true});
  cpSync(fixture,ref,{recursive:true});
  writeFileSync(join(ref,file),copy+"\n");
  const source=text=>writeFileSync(join(root,file),text+"\n");
  source(inplace);
  const contract=JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  contract.requirements[0].cases[0].args[0][0]="PRIVATE_DATA";
  writeFileSync(spec,JSON.stringify(contract));
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const flags=compare?["--compare-against",ref]:["--enable-challenges","--enable-strengthening","--enable-repairs"];
  const client = new Client({name:"inputs",version:"1.0.0"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,...flags],
  }));
  async function call(name,args={}) {
    const result=await client.callTool({name,arguments:args},undefined,{timeout:180000});
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|return a\.|"args"|"expect"/);
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  return {source,call};
}

test("repairs and generated assertions must cover caller data",async t=>{
  const {source,call}=await session(t);
  const audit=await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  const c=audit.requirements[0].cases[0];
  assert.deepEqual(c.inputCheck,{status:"failed",changedArgs:[1]});
  for(const change of [
    x=>x.inputCheck.status="passed", x=>x.inputCheck.changedArgs=[],
    x=>x.inputCheck.changedArgs=[2,2], x=>x.samples=0,
  ]) {
    const bad=structuredClone(audit);
    change(bad.requirements[0].cases[0]);
    assert.equal(consistentChecks(bad),false);
  }
  c.inputCheck.args=["PRIVATE_RAW"];
  assert.equal(auditReport.safeParse(audit).success,false);
  const unifiedDiff=["--- a/"+file,"+++ b/"+file,"@@ -1 +1 @@","-"+inplace,"+"+copy,""].join("\n");
  const r=await call("alchemi_verify_repair",{snapshotId:audit.snapshotId,unifiedDiff});
  const required=new Map([[key,"failed"]]);
  const valid=()=>consistentRepair(r,0,audit.snapshotId,image,unifiedDiff,audit.checks[0].suite.id,{},required);
  assert.ok(r.verified && valid());
  for(const run of [r.baseline,r.attempts[0].candidate,r.attempts[0].confirmation]) delete run.outcomes[key];
  assert.equal(valid(),false);

  source("export async function first(a){const b=a.length >= 3 ? a.slice() : a; return b.sort()[0] ?? null;}");
  const next=await call("alchemi_audit");
  assert.equal(next.verdict,"passed");
  const strength=await call("alchemi_strengthen_tests",{snapshotId:next.snapshotId});
  assert.equal(strength.verified,true);
  assert.deepEqual(strength.tests[0].witnesses,[key]);
  const check=observed=>consistentStrength(strength,0,next.snapshotId,image,new Set([key]),observed,next.checks[0].suite);
  assert.ok(check(challengeSlots(next)));
  assert.equal(check(new Map()),false);
});

test("comparison catches caller mutation on a generated input despite identical return values",async t=>{
  const {source,call}=await session(t,true);
  source("export async function first(a){const b=a.length === 3 ? a.slice() : a; return b.sort()[0] ?? null;}");
  const audit=await call("alchemi_audit");
  assert.equal(audit.verdict,"passed");
  const report=await call("alchemi_compare_behavior",{snapshotId:audit.snapshotId});
  assert.equal(report.verdict,"changed");
  assert.equal(report.trials[0].result,"matched");
  const trial=report.trials.find(t=>t.comparison==="changedArgs");
  assert.ok(trial?.variation);
  const check=()=>consistentComparison(report,1,compareInputs(audit),image);
  assert.ok(check());
  trial.comparison="value";
  assert.equal(check(),false);
  trial.comparison="changedArgs";
  delete trial.preserveArgs;
  assert.equal(check(),false);
});
