import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { compareInputs, compareReport, consistentComparison } from "../dist/compare.js";

const server = fileURLToPath(new URL("../dist/server.js",import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/rewrite-quote/"+file,import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;

test("HTTP replay needs an operator reference",()=>{
  const result = spawnSync(process.execPath,[server,"--root",tmpdir(),"--compare-api"],{encoding:"utf8"});
  assert.equal(result.status,2);
  assert.match(result.stderr,/--compare-against/);
});

for (const openapi of [false,true]) test("HTTP comparison follows the passing snapshot "+(openapi?"with OpenAPI":"with function cases"),async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-replay-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"),spec=join(dir,"spec.json"),doc=join(dir,"api.json");
  cpSync(fixture("candidate"),root,{recursive:true});
  const contract=JSON.parse(readFileSync(fixture("acceptance.json"),"utf8"));
  if (openapi) {
    delete contract.requirements[0].cases;
    writeFileSync(doc,JSON.stringify({openapi:"3.1.0",paths:{"/PRIVATE_ROUTE":{post:{
      requestBody:{content:{"application/json":{example:{quantity:3}}}},
      responses:{"201":{content:{"application/json":{example:{saved:true}}}}}
    }}}}));
  }
  writeFileSync(spec,JSON.stringify(contract));
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  const client=new Client({name:"http-compare",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[server,"--root",root,"--audit-spec",spec,"--sandbox-image",image,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--compare-against",fixture("reference"),"--compare-api",
      ...(openapi?["--audit-openapi",doc,"--audit-handler","quote.mjs:handler"]:[])],
  }));
  const invoke=snapshotId=>client.callTool({name:"alchemi_compare_behavior",arguments:{snapshotId}},undefined,{timeout:150000});
  assert.equal((await invoke("a".repeat(64))).isError,true);
  const audit=(await client.callTool({name:"alchemi_audit",arguments:{}})).structuredContent;
  assert.equal(audit.verdict,"passed");
  const result=await invoke(audit.snapshotId);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|currency|EUR|quantity|\/quote"/);
  const r=result.structuredContent;
  assert.equal(r.verdict,"changed");
  assert.equal(r.summary.requests,openapi?3:2);
  assert.equal(r.summary.seeds,openapi?0:1);
  assert.equal(r.http[1].comparison,"fieldsRemoved");
  const check=x=>consistentComparison(x,1,compareInputs(audit,true),image);
  assert.ok(check(r));
  assert.equal(consistentComparison(r,1,compareInputs(audit),image),false);
  for(const falsify of [
    x=>x.http.reverse(), x=>x.http.pop(), x=>x.http[0].method="DELETE",
    x=>x.http[1].scenario++, x=>x.http[1].candidate.status=202,
    x=>x.http[1].comparison="same", x=>x.http[1].comparison="status",
    x=>x.http[0].reference.state="conflict", x=>x.http[1].candidate.state="unstable",
    x=>x.summary.requests++, x=>x.referenceSnapshotId=x.snapshotId,
    x=>x.http[1].result="matched", x=>x.summary.changed--, x=>delete x.http,
  ]){
    const changed=structuredClone(r);
    falsify(changed);
    assert.equal(check(changed),false,String(falsify));
  }
  r.http[1].value="PRIVATE_FIELD";
  assert.equal(compareReport.safeParse(r).success,false);
  const file=openapi?doc:join(root,"quote.mjs");
  writeFileSync(file,readFileSync(file,"utf8")+"\n");
  assert.equal((await invoke(audit.snapshotId)).isError,true);
});
