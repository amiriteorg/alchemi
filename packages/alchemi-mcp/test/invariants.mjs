import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { auditReport, consistentChecks } from "../dist/audit.js";
import { consistentRepair } from "../dist/repair.js";

const script=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const fixture=fileURLToPath(new URL("../../../fixtures/distinct-node",import.meta.url));

test("an independent visitor rule catches reordered duplicates and binds repair evidence",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-visitors-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"),spec=join(dir,"contract.json");
  cpSync(fixture,root,{recursive:true});
  const contract=JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  const r=contract.requirements[0];
  r.title="PRIVATE_GOAL";
  r.cases[0].args=[["PRIVATE_A","PRIVATE_A","PRIVATE_B"]];
  // Require repair coverage even when there is no separate input preservation check.
  delete r.cases[0].preserveArgs;
  writeFileSync(spec,JSON.stringify(contract));
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
  async function connect(...extra) {
    const client=new Client({name:"invariants",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",
      args:[script,"--root",root,"--audit-spec",spec,...extra]}));
    return async (name="alchemi_audit",args={},error=false)=>{
      const result=await client.callTool({name,arguments:args},undefined,{timeout:120000});
      assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|received 3|visits\.filter|new Set/);
      assert.equal(!!result.isError,error,JSON.stringify(result.content).slice(0,200));
      return result.structuredContent;
    };
  }
  const preview=await (await connect())();
  assert.equal(preview.verdict,"incomplete");
  assert.ok(preview.requirements[0].cases.every(c=>c.status==="unverified"));
  const call=await connect("--enable-repairs","--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,
    "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
  await call("alchemi_audit",{invariants:[]},true);
  const a=await call();
  assert.equal(a.verdict,"failed");
  const req=a.requirements[0];
  assert.deepEqual(req.invariants[0].orders,[[1,3,2],[3,1,2]]);
  assert.deepEqual(req.cases.map(c=>c.status),["passed","failed","passed","passed","passed"]);
  assert.ok(consistentChecks(a));
  for (const tamper of [
    r=>r.invariants[0].case=2, r=>r.invariants[1].firstCase--,
    r=>r.invariants[0].orders.reverse(), r=>r.invariants[0].orders.pop(),
    r=>r.invariants[1].orders[0][1]=2, r=>r.invariants[0].pattern[0]=3,
    r=>r.invariants[0].pattern=[1,2,3], r=>r.invariants[0].rule={reverse:1},
    r=>r.cases[1].module="else.mjs",r=>r.cases[2].maxMedianMs=5,
    r=>r.cases[2].inputCheck={status:"passed",changedArgs:[]},
    r=>{r.cases.pop();r.invariants[1].orders.pop()},
  ]) {
    const changed=structuredClone(a);
    tamper(changed.requirements[0]);
    assert.equal(consistentChecks(changed),false);
  }
  const leaked=structuredClone(a);
  leaked.requirements[0].invariants[0].args=r.cases[0].args;
  assert.equal(auditReport.safeParse(leaked).success,false);
  const source=readFileSync(join(root,"src/visitors.mjs"),"utf8").split("\n");
  const unifiedDiff=["--- a/src/visitors.mjs","+++ b/src/visitors.mjs","@@ -1,3 +1,3 @@",
    " "+source[0],"-"+source[1],"+  return new Set(visits).size;"," "+source[2],""].join("\n");
  const verify=error=>call("alchemi_verify_repair",{snapshotId:a.snapshotId,unifiedDiff},error);
  const proof=await verify(false);
  assert.equal(proof.verified,true);
  assert.deepEqual(proof.attempts[0].resolved,["VISITORS case 2"]);
  const required=new Map(req.cases.map((c,i)=>["VISITORS case "+(i+1),c.status]));
  const valid=()=>consistentRepair(proof,0,a.snapshotId,a.image,unifiedDiff,a.checks[0].suite.id,{},required);
  assert.equal(valid(),true);
  for(const run of [proof.baseline,proof.attempts[0].candidate,proof.attempts[0].confirmation]){
    delete run.outcomes["VISITORS case 4"];
  }
  assert.equal(valid(),false);
  await call();
  r.invariants.pop();
  writeFileSync(spec,JSON.stringify(contract));
  await verify(true);
  assert.equal(git("status","--porcelain").toString(),"");
});
