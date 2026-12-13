import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { auditReport, consistentChecks, consistentOpenApi } from "../dist/audit.js";

const script = fileURLToPath(new URL("../dist/server.js",import.meta.url));
const fixture = file => new URL("../../../fixtures/"+file,import.meta.url);
const handler = "src/quote.mjs:handler";

test("the operator controls the document and local export",()=>{
  const doc = join(tmpdir(),"api.json"), spec = ["--audit-spec",join(tmpdir(),"spec.json")];
  const input = ["--audit-openapi",doc,"--audit-handler",handler];
  for (const flags of [
    input, [...spec,"--audit-openapi",doc], [...spec,"--audit-handler",handler],
    [...spec,"--audit-openapi","local.json","--audit-handler",handler],
    [...spec,"--audit-openapi",doc,"--audit-handler","../x.py:application"],
    [...spec,...input,"--compare-against",tmpdir()],
  ]){
    const out=spawnSync(process.execPath,[script,"--root",tmpdir(),...flags],{encoding:"utf8"});
    assert.equal(out.status,2);
    assert.match(out.stderr,/--audit-openapi/);
  }
});

test("OpenAPI evidence binds repair and identifies stale and missing examples over stdio",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-openapi-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), file=join(dir,"api.json"), spec=join(dir,"spec.json");
  cpSync(fixture("shipping-node"),root,{recursive:true});
  cpSync(fixture("reports/shipping.openapi.json"),file);
  cpSync(join(root,"alchemi.audit.json"),spec);
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  const client=new Client({name:"openapi",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[script,"--root",root,"--audit-spec",spec,"--audit-openapi",file,"--audit-handler",handler,
      "--enable-repairs","--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET],
  }));
  async function call(name,args={}){
    const result=await client.callTool({name,arguments:args});
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|\/zones\/|\/quote"|"items"/);
    return result;
  }
  assert.equal((await call("alchemi_audit",{handler})).isError,true);
  const initial=await call("alchemi_audit");
  assert.ok(!initial.isError,JSON.stringify(initial.content));
  const report=initial.structuredContent;
  assert.equal(report.verdict,"failed");
  assert.equal(report.openapi.entries[0].line,7);
  assert.equal(report.requirements[1].api[1].steps[0].actualStatus,422);
  assert.ok(consistentOpenApi(report,handler));
  assert.ok(!consistentOpenApi(report,"wrong.mjs:handler"));
  for (const mutate of [
    a=>a.openapi.entries.reverse(), a=>a.openapi.entries[0].examples--,
    a=>a.openapi.entries[0].gap="Use a supported HTTP method for replay.",
    a=>a.requirements[1].api[1].steps[0].method="PUT",
    a=>a.requirements[2].api[0].module="another.mjs",
    a=>a.openapi.entries[1].pathIndex++,
  ]){
    const invalid=structuredClone(report);
    mutate(invalid);
    assert.equal(consistentChecks(invalid),false);
  }
  const invalid=structuredClone(report);
  invalid.openapi.entries[0].gap="PRIVATE_CUSTOM_MESSAGE";
  assert.equal(auditReport.safeParse(invalid).success,false);
  const unifiedDiff="--- a/src/quote.mjs\n+++ b/src/quote.mjs\n@@ -2 +2 @@\n-  return items > 4 ? 0 : 5;\n+  return items >= 4 ? 0 : 5;\n";
  const request={snapshotId:report.snapshotId,unifiedDiff};
  const verified=await call("alchemi_verify_repair",request);
  assert.ok(!verified.isError,JSON.stringify(verified.content));
  assert.equal(verified.structuredContent.verified,true);
  assert.deepEqual(verified.structuredContent.attempts[0].resolved,["OAS-1-POST api 1 step 1"]);
  const changed=JSON.parse(readFileSync(file,"utf8"));
  changed.paths["/PRIVATE_ROUTE"]={head:{responses:{"200":{description:"Metadata"}}}};
  writeFileSync(file,JSON.stringify(changed));
  assert.equal((await call("alchemi_verify_repair",request)).isError,true);
  const after=(await call("alchemi_audit")).structuredContent;
  assert.notEqual(after.snapshotId,report.snapshotId);
  assert.equal(after.summary.unverified,1);
  assert.equal(after.openapi.entries[0].examples,0);
  assert.equal(after.requirements[1].status,"unverified");
});
