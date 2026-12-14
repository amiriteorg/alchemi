import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { brief } from "../../../tools/agent-brief.mjs";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
const fixture=fileURLToPath(new URL("../../../fixtures/rendered-page/",import.meta.url));

test("an agent can repeat a pinned failure and try a focused commit without changing its checkout",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-page-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"checkout"), files=join(root,"fixtures/rendered-page");
  mkdirSync(files,{recursive:true});
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q","--object-format=sha1");
  copyFileSync(join(fixture,"render.py"),join(files,"render.py"));
  const file=join(files,"page.html"), original=readFileSync(join(fixture,"page.html"),"utf8");
  function commit(text) {
    writeFileSync(file,text);
    git("add",".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
    return git("rev-parse","HEAD");
  }
  const head=commit(original.replace("@@PRICE@@","49"));
  const wrong=commit(original.replace("@@PRICE@@","50"));
  const fixed=commit(original);
  writeFileSync(join(root,"extra.txt"),"PRIVATE_EXTRA");
  const extra=commit(original+"\n");
  writeFileSync(file,"PRIVATE_DIRTY");
  const before=git("status","--porcelain");
  const plan=join(dir,"plan.json"), inbox=join(dir,"brief.json"), report=join(dir,"report.json");
  const approved=JSON.stringify({...JSON.parse(readFileSync(join(fixture,"plan.json"))),commit:head,
    followFiles:["fixtures/rendered-page/page.html"]});
  writeFileSync(plan,approved);
  const record=brief("example",{name:"shop",head,verdict:"no-new-findings",behavior:"unverified",findings:0,blockers:0},
    {findings:[]},undefined,new Date().toISOString());
  writeFileSync(inbox,JSON.stringify(record));
  const {ALCHEMI_PYTHON_IMAGE:python,ALCHEMI_BROWSER_IMAGE:browser,ALCHEMI_DOCKER_SOCKET:socket}=process.env;
  const fail=spawnSync(binary,["render",root,"--plan",plan,"--python-image",python,"--browser-image",browser,
    "--docker-socket",socket]);
  assert.equal(fail.status,1);
  writeFileSync(report,fail.stdout);
  const pin=createHash("sha256").update(fail.stdout).digest("hex");
  const client=new Client({name:"page-fix",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",args:[
    server,"--root",root,"--inbox",inbox,"--inbox-repo","example/shop","--inbox-render",report,
    "--inbox-render-sha256",pin,"--page-plan",plan,"--page-python-image",python,
    "--page-browser-image",browser,"--page-docker-socket",socket]}));
  const history=async()=> (await client.callTool({name:"alchemi_inbox",arguments:{}})).structuredContent;
  assert.equal((await history()).rendered.reportSha256,pin);
  const verify=(candidateCommit,reportSha256=pin)=>client.callTool({
    name:"alchemi_verify_page_fix",arguments:{candidateCommit,reportSha256},
  },undefined,{timeout:120000});
  for (const [candidate,outcome] of [[wrong,"candidateFailed"],[fixed,"journeysVerified"]]) {
    const response=await verify(candidate);
    assert.ok(!response.isError,response.content[0]?.text);
    const result=response.structuredContent;
    assert.equal(result.outcome,outcome);
    assert.equal(result.baseline.commit,head);
    assert.equal(result.candidate.commit,candidate);
    assert.equal(result.baseline.journeys[0].findings[0].rule,"browser.result");
    assert.equal(result.candidate.journeys[0].findings.length,candidate===fixed?0:1);
    assert.equal(result.verifiedPatch,false);
    for(const secret of ["PRIVATE","$36","Ticket price","amount","page.html",dir])
      assert(!JSON.stringify(response).includes(secret));
  }
  for(const candidate of [head,extra]) assert.equal((await verify(candidate)).isError,true);
  assert.equal((await verify(fixed,"a".repeat(64))).isError,true);
  writeFileSync(plan,approved+" ");
  assert.equal((await verify(fixed)).isError,true);
  writeFileSync(plan,approved);
  writeFileSync(inbox,JSON.stringify({...record,head:wrong}));
  assert.equal((await verify(fixed)).isError,true);
  writeFileSync(inbox,JSON.stringify(record));
  writeFileSync(report,Buffer.concat([fail.stdout,Buffer.from(" ")]));
  assert.equal((await verify(fixed)).isError,true);
  writeFileSync(report,fail.stdout);
  const summary=await history();
  assert.equal(summary.rendered.status,"failed");
  assert.equal(summary.behavior,"unverified");
  assert.equal(summary.verifiedPatch,false);
  assert.equal(git("status","--porcelain"),before);
  assert.equal(readFileSync(file,"utf8"),"PRIVATE_DIRTY");
});
