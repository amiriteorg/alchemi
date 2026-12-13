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

const fixture = fileURLToPath(new URL("../../../fixtures/seats-node",import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;

test("rejection evidence stays bound to audits, repairs and comparisons",async t=>{
  const dir = mkdtempSync(join(tmpdir(),"alchemi-rejections-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), ref=join(dir,"reference"), spec=join(dir,"contract.json");
  cpSync(fixture,root,{recursive:true});
  cpSync(fixture,ref,{recursive:true});
  const file="src/booking.mjs";
  const bad=readFileSync(join(root,file),"utf8").replace("Choose a positive seat count","PRIVATE_MESSAGE");
  const good=bad.replace("< 0","<= 0");
  writeFileSync(join(root,file),bad);
  writeFileSync(join(ref,file),good);
  const contract=JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  contract.requirements[1].title="PRIVATE_TITLE";
  writeFileSync(spec,JSON.stringify(contract));
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const client = new Client({name:"rejections",version:"1.0.0"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--compare-against",ref,"--enable-repairs"],
  }));
  async function call(name,args={}) {
    const result=await client.callTool({name,arguments:args},undefined,{timeout:180000});
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|"args"|"expect"|throw new/);
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  const audit=await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.ok(consistentChecks(audit));
  assert.deepEqual(audit.requirements[1].cases[1].errorCheck,{expected:"RangeError",observed:"returned"});
  for(const edit of [
    c=>c.errorCheck.observed="RangeError",c=>c.errorCheck.observed=null,c=>c.errorCheck.expected="KeyError",
    c=>c.samples=0,c=>c.samples=5,c=>c.maxMedianMs=5,c=>c.medianMs=null,
  ]){
    const altered=structuredClone(audit);
    edit(altered.requirements[1].cases[1]);
    assert.equal(consistentChecks(altered),false);
  }
  const extra=structuredClone(audit);
  extra.requirements[1].cases[0].errorCheck.message="PRIVATE_RAW";
  assert.equal(auditReport.safeParse(extra).success,false);
  const unifiedDiff=["--- a/"+file,"+++ b/"+file,"@@ -2 +2 @@","-"+bad.split("\n")[1],"+"+good.split("\n")[1],""].join("\n");
  const repair=await call("alchemi_verify_repair",{snapshotId:audit.snapshotId,unifiedDiff});
  assert.equal(repair.verified,true);
  assert.deepEqual(repair.attempts[0].resolved,["MINIMUM case 2"]);
  assert.equal(readFileSync(join(root,file),"utf8"),bad);
  writeFileSync(join(root,file),good);
  const fixed=await call("alchemi_audit");
  assert.equal(fixed.verdict,"passed");
  assert.equal(fixed.snapshotId,repair.attempts[0].confirmation.snapshotId);
  const report=await call("alchemi_compare_behavior",{snapshotId:fixed.snapshotId});
  const raised=report.trials.filter(c=>c.reference==="raised");
  assert.equal(raised.length,2);
  assert.ok(raised.every(c=>c.candidate==="raised"&&c.comparison==="same"&&c.variation===null));
  const check=()=>consistentComparison(report,0,compareInputs(fixed),image);
  assert.ok(check());
  raised[0].candidate="returned";
  assert.equal(check(),false);
  raised[0].reference="returned";
  assert.equal(check(),false);
});
