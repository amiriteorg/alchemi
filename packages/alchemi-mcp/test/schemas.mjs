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

const script = fileURLToPath(new URL("../dist/server.js",import.meta.url));
const fixture = file => new URL("../../../fixtures/"+file,import.meta.url);
const resultStep = report => report.requirements[1].api[0].steps[0];

test("stdio verifies schema failures, incomplete documentation and repair binding",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-schemas-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), file=join(dir,"api.json"), spec=join(dir,"spec.json");
  cpSync(fixture("shipping-node"),root,{recursive:true});
  const doc=JSON.parse(readFileSync(fixture("reports/shipping-schema.openapi.json"),"utf8"));
  doc.components.schemas.FreeQuote.properties.shipping.description="PRIVATE_EXPECTATION";
  writeFileSync(file,JSON.stringify(doc));
  cpSync(join(root,"alchemi.audit.json"),spec);
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  async function connect(live) {
    const client=new Client({name:"response-schemas",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath,stderr:"pipe",
      args:[script,"--root",root,"--audit-spec",spec,"--audit-openapi",file,"--audit-handler","src/quote.mjs:handler",
        ...(live?["--enable-repairs","--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET]:[])],
    }));
    return async (name="alchemi_audit",args={})=>{
      const result=await client.callTool({name,arguments:args});
      assert.ok(!result.isError,JSON.stringify(result.content));
      assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|FreeQuote|\/zones\/|\/quote"|"items"|"shipping"/);
      return result.structuredContent;
    };
  }
  const preview=await (await connect(false))();
  const unverified=resultStep(preview).schemaCheck;
  assert.deepEqual(unverified,{exact:false,status:"unverified"});
  unverified.status="passed";
  assert.equal(consistentChecks(preview),false);
  const call=await connect(true);
  const report=await call();
  const step=resultStep(report);
  assert.equal(report.verdict,"failed");
  assert.deepEqual(step.schemaCheck,{exact:false,status:"failed",violation:{rule:"maximum",at:[{property:1}]}});
  assert.deepEqual(step.mismatches,["schema"]);
  assert.deepEqual(report.requirements[2].api[0].steps[0].schemaCheck,{exact:true,status:"passed"});
  for(const change of [
    (s,r)=>r.openapi.entries[0].schemaChecks++,
    s=>delete s.schemaCheck, s=>delete s.schemaCheck.violation,
    s=>s.schemaCheck.status="passed", s=>s.mismatches.push("json"),
    s=>s.schemaCheck.violation.rule="required", s=>s.schemaCheck.violation.at=[{required:1}],
    s=>s.schemaCheck.violation.rule="invalidJson",s=>s.expectsJson=false,
    (s,r)=>delete r.requirements[2].api[0].steps[0].schemaCheck,
  ]){
    const altered=structuredClone(report);
    change(resultStep(altered),altered);
    assert.equal(consistentChecks(altered),false);
  }
  for(const update of [{rule:"PRIVATE_INPUT"},{at:[{property:0}]},{at:[{path:"PRIVATE_PATH"}]}]){
    const altered=structuredClone(report);
    Object.assign(resultStep(altered).schemaCheck.violation,update);
    assert.equal(auditReport.safeParse(altered).success,false);
  }
  const unifiedDiff="--- a/src/quote.mjs\n+++ b/src/quote.mjs\n@@ -2 +2 @@\n-  return items > 4 ? 0 : 5;\n+  return items >= 4 ? 0 : 5;\n";
  const repair=await call("alchemi_verify_repair",{snapshotId:report.snapshotId,unifiedDiff});
  assert.equal(repair.verified,true);
  assert.deepEqual(repair.attempts[0].resolved,["OAS-1-POST api 1 step 1"]);
  doc.components.schemas.FreeQuote.properties.shipping.maximum=5;
  doc.paths["/zones/{zone}"].get.responses["200"].content["application/json"].example.minimum=0;
  writeFileSync(file,JSON.stringify(doc));
  const gap=await call();
  assert.equal(gap.verdict,"incomplete");
  assert.match(gap.openapi.entries[1].gap,/violates its schema/);
  assert.equal(gap.summary.unverified,1);
  assert.notEqual(gap.snapshotId,report.snapshotId);
});
