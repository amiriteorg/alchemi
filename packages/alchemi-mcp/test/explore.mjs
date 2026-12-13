import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { exploration, consistentExploration } from "../dist/explore.js";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
test("exploration requires operator-selected browser settings",()=>{
  const result=spawnSync(process.execPath,[server,"--root",tmpdir(),"--enable-exploration"],{encoding:"utf8"});
  assert.equal(result.status,2);
  assert.match(result.stderr,/--sandbox-image/);
});

test("site exploration validates both viewports and preserves private page content",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-site-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  writeFileSync(join(dir,"index.html"),'<!doctype html><html lang="en"><title>PRIVATE_NAME</title><meta name="viewport" content="width=device-width, initial-scale=1"><main><h1>PRIVATE_TEXT</h1><button id="PRIVATE_ID">Cancel</button></main></html>');
  writeFileSync(join(dir,"other.html"),"");
  const image=process.env.ALCHEMI_BROWSER_IMAGE;
  const name="alchemi_explore_site";
  const connect=async flags=>{
    const client=new Client({name:"explore-test",version:"1.0.0"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath,stderr:"pipe",
      args:[server,"--root",dir,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,...flags],
    }));
    return client;
  };
  const ordinary=await connect([]);
  assert.ok(!(await ordinary.listTools()).tools.some(tool=>tool.name===name));
  const client=await connect(["--enable-exploration"]);
  const tool=(await client.listTools()).tools.find(tool=>tool.name===name);
  assert.deepEqual(Object.keys(tool.inputSchema.properties),["page"]);
  for(const page of ["../index.html","https://example.invalid/","/index.html",".private.html"]) {
    assert.equal((await client.callTool({name,arguments:{page}})).isError,true);
  }
  const page="index.html";
  const result=await client.callTool({name,arguments:{page}},undefined,{timeout:150000});
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|Cancel|innerText|<button/);
  const r=result.structuredContent;
  assert.equal(r.pagesAvailable,2);
  assert.equal(r.verdict,"incomplete");
  assert.deepEqual(r.views[0].actions[0].runs,["unchanged","unchanged"]);
  assert.equal(r.views[1].reading.controls[0].tabStop,1);
  const check=report=>consistentExploration(report,2,image,page);
  assert.equal(check(r),true);
  for(const tamper of [
    x=>x.views[0].actions[0].runs.pop(),
    x=>x.views[1].actions[0].effect="responded",
    x=>x.views[0].reading.controls[0].tabStop=1,
    x=>x.views[0].reading.total++,
    x=>x.views[1].status="passed",
    x=>x.views[0].page="other.html",
    x=>x.views.reverse(),
    x=>x.views.pop(),
    x=>x.summary.actions++,
    x=>x.verdict="clear",
  ]) {
    const changed=structuredClone(r);
    tamper(changed);
    assert.equal(check(changed),false);
  }
  assert.equal(exploration.safeParse({...r,html:"PRIVATE_SOURCE"}).success,false);
});
