import { createHash } from "node:crypto";
import { summarizeRender } from "../dist/render.js";
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { brief } from "../../../tools/agent-brief.mjs";
import { readBrief } from "../dist/inbox.js";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
function setup(t) {
  const dir=mkdtempSync(join(tmpdir(),"alchemi-inbox-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"checkout"), file=join(dir,"shop.json");
  mkdirSync(root);
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q","--object-format=sha1");
  writeFileSync(join(root,"price.js"),"export const price = 3;\n");
  const testFile=join(root,"price.test.js");
  writeFileSync(testFile,"import './price.js';\n");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
  const head=git("rev-parse","HEAD");
  const data=brief("sample",{name:"shop",head,verdict:"review",behavior:"unverified",findings:1,blockers:0},
    {findings:[{rule:"testing.no-import",file:"price.js",line:1,priority:"review"}]},undefined,new Date().toISOString());
  const save=(value=data)=>writeFileSync(file,JSON.stringify(value),{mode:0o600});
  save();
  const flags=["--inbox",file,"--inbox-repo","sample/shop"];
  const start=async (args=flags)=>{
    const client=new Client({name:"inbox-test",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath,stderr:"pipe",args:[server,"--root",root,...args],
    }));
    return client;
  };
  return {root,file,head,git,testFile,data,save,flags,start};
}
const call=(client,args={})=>client.callTool({name:"alchemi_inbox",arguments:args});

test("brief reader checks counts and comparison pins independently of exported checkout flags",t=>{
  const f=setup(t);
  for (const change of [{findings:0},{verdict:"no-new-findings"},{blockers:1},
    {comparison:"unchanged",base:"b".repeat(40)},
    {tasks:[{...f.data.tasks[0],scope:"new"}]}]) {
    f.save({...f.data,...change});
    assert.throws(()=>readBrief(f.root,f.file,"sample/shop"),/Inconsistent/);
  }
  f.save({...f.data,comparison:"unchanged",base:f.head,checkoutChecked:false,warnings:[]});
  assert.equal(readBrief(f.root,f.file,"Sample/Shop").head,f.head);
});

test("inbox is operator-only, refreshes the comparison and never forwards arbitrary advice",async t=>{
  const f=setup(t);
  const off=await f.start([]);
  assert(!(await off.listTools()).tools.some(tool=>tool.name==="alchemi_inbox"));
  const client=await f.start([...f.flags,"--review-base","HEAD","--review-spec",join(f.root,"absent.json"),
    "--sandbox-image","sha256:"+"a".repeat(64),"--docker-socket","/absent.sock"]);
  assert.match(client.getInstructions(),/alchemi_inbox/);
  for (const arg of [{repo:"sample/other"},{path:f.file},{base:"HEAD"},{host:"untrusted"},{patch:"edit"}]) {
    assert.equal((await call(client,arg)).isError,true);
  }
  const first=(await call(client)).structuredContent;
  assert.equal(first.reviewedCommit,f.head);
  assert.deepEqual(first.warnings,[]);
  assert.equal(first.rendered,undefined);
  assert.equal(first.working.changedFiles,0);
  const task=f.data.tasks[0];
  f.save({...f.data,checkoutChecked:true,warnings:["PRIVATE"],tasks:[{...task,suggestion:"PRIVATE",verify:"PRIVATE"}]});
  writeFileSync(f.testFile,"import './price.js'; test.only('PRIVATE',run);\n");
  const result=await call(client);
  assert(!JSON.stringify(result).includes("PRIVATE"));
  const next=result.structuredContent;
  assert.deepEqual(next.warnings,["working-changes"]);
  assert.equal(next.working.changedFiles,1);
  assert.notEqual(first.working.snapshotId,next.working.snapshotId);
  assert.equal(next.working.tasks[0].rule,"alchemi.quality.focused-test");
  assert.equal(next.working.tasks[0].priority,"blocker");
  assert.deepEqual(next.autopilot.tasks,[task]);
  assert.equal(next.behavior,"unverified");
  assert.equal(next.verifiedPatch,false);
  assert.equal(f.git("status","--porcelain"),"M price.test.js");
  f.git("add","price.test.js");
  f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","branch change");
  assert.notEqual(f.git("rev-parse","HEAD"),f.head);
  const committed=(await call(client)).structuredContent;
  assert.equal(committed.reviewedCommit,f.head);
  assert.deepEqual(committed.working,next.working);
  f.save({...f.data,generatedAt:"2020-01-01T00:00:00Z",comparison:"incomplete"});
  const stale=(await call(client)).structuredContent;
  assert.deepEqual(stale.warnings,["stale","incomplete-brief","working-changes"]);
  f.save({...f.data,generatedAt:"2099-01-01T00:00:00Z"});
  assert((await call(client)).structuredContent.warnings.includes("clock-skew"));
});

test("reject unsafe paths, wrong owners, missing commits and forged proof without reusing a prior result",async t=>{
  const f=setup(t);
  for (const args of [["--inbox",f.file],["--inbox-repo","sample/shop"],["--inbox","relative",...f.flags.slice(2)],
    ["--inbox",f.file,"--inbox-repo","sample/.."]]) {
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...args]).status,2);
  }
  const client=await f.start();
  assert((await call(client)).structuredContent);
  for (const change of [{repository:"other/shop"},{verifiedPatch:true},{head:"--help"},{head:"a".repeat(40)},
    {source:"PRIVATE"},{tasks:Array(13).fill(f.data.tasks[0])},{generatedAt:"invalid"}]) {
    f.save({...f.data,...change});
    const result=await call(client);
    assert.equal(result.isError,true);
    assert(!result.structuredContent && !JSON.stringify(result).includes("PRIVATE"));
  }
  writeFileSync(f.file," ".repeat(65537));
  assert.equal((await call(client)).isError,true);
  rmSync(f.file);
  assert.equal((await call(client)).isError,true);
  const inside=join(f.root,"shop.json");
  writeFileSync(inside,JSON.stringify(f.data));
  symlinkSync(inside,f.file);
  assert.equal((await call(client)).isError,true);
  const unsafe=await f.start(["--inbox",inside,...f.flags.slice(2)]);
  assert.equal((await call(unsafe)).isError,true);
});

test("scheduled outcomes stay bound to the reviewed commit and never verify local edits",async t=>{
  const f=setup(t);
  const file=f.file+".tests";
  const record={version:1,kind:"contract",repository:"Sample/Shop",id:12,head:f.head,
    generatedAt:f.data.generatedAt,reviewedAt:f.data.generatedAt,
    image:"sha256:"+"a".repeat(64),contractSha256:"b".repeat(64),behavior:"failed",
    total:4,failed:2,failures:["PRICE case 1","project typecheck"],passed:["PRICE case 2","PRICE case 2 inputs"],
    warnings:["PRIVATE"],checkoutChecked:true};
  const save=(change={})=>writeFileSync(file,JSON.stringify({...record,...change}));
  save();
  const client=await f.start([...f.flags,"--inbox-tests",file]);
  const first=await call(client);
  assert(!JSON.stringify(first).includes("PRIVATE"));
  const c=first.structuredContent.scheduled;
  assert.equal(c.head,f.head);
  assert.deepEqual(c.failedCases,["PRICE case 1"]);
  assert.deepEqual(c.failedProjectChecks,["project typecheck"]);
  assert.match(c.nextSteps[0],/toolchain/);
  assert.equal(c.nextSteps.length,2);
  save({workspaceSha256:"d".repeat(64),missingTools:{typecheck:"tsc"}});
  const diagnosed=(await call(client)).structuredContent.scheduled;
  assert.equal(diagnosed.workspaceSha256,"d".repeat(64));
  assert.deepEqual(diagnosed.missingTools,{typecheck:"tsc"});
  assert.match(diagnosed.nextSteps[0],/two clean guests/i);
  assert.deepEqual(diagnosed.failedCases,c.failedCases);
  assert.equal(diagnosed.behavior,"failed");
  assert.equal((await call(client,{tests:file})).isError,true);
  writeFileSync(f.testFile,"import './price.js'; test.only('example',run);\n");
  save({behavior:"passed",failed:0,failures:[],total:2});
  const edited=(await call(client)).structuredContent;
  assert.equal(edited.scheduled.behavior,"passed");
  assert.deepEqual(edited.warnings,["working-changes"]);
  assert.equal(edited.behavior,"unverified");
  assert.equal(edited.verifiedPatch,false);
  save({failures:["PRIVATE command","other"],passed:["other","other"]});
  const sanitized=await call(client);
  assert(!JSON.stringify(sanitized).includes("PRIVATE"));
  assert.equal(sanitized.structuredContent.scheduled.unlistedFailures,2);
  assert.equal(sanitized.structuredContent.scheduled.unlistedPasses,2);
  save({reviewedAt:"2020-01-01T00:00:00Z"});
  const stale=(await call(client)).structuredContent;
  assert(stale.warnings.includes("tests-stale"));
  assert.equal(stale.scheduled,undefined);
  for (const change of [{repository:"other/shop"},{head:"b".repeat(40)},{failed:3},
    {missingTools:{typecheck:"PRIVATE"}},{missingTools:{test:"vitest"}},{missingTools:{}},
    {behavior:"passed"},{failures:["PRICE case 1","PRICE case 1"]},{head:null,behavior:"unverified"},
    {image:"latest"},{source:"PRIVATE"},{contractSha256:"invalid"},{workspaceSha256:"invalid"},{reviewedAt:"2099-01-01T00:00:00Z"}]) {
    save(change);
    const result=(await call(client)).structuredContent;
    assert.equal(result.scheduled,undefined);
    assert(result.warnings.includes("tests-unavailable"));
    assert.equal(result.working.changedFiles,1);
  }
  rmSync(file);
  assert((await call(client)).structuredContent.warnings.includes("tests-unavailable"));
  const inside=join(f.root,"tests.json");
  writeFileSync(inside,JSON.stringify(record));
  symlinkSync(inside,file);
  assert((await call(client)).structuredContent.warnings.includes("tests-unavailable"));
  const unsafe=await f.start([...f.flags,"--inbox-tests",inside]);
  assert((await call(unsafe)).structuredContent.warnings.includes("tests-unavailable"));
  for (const args of [["--inbox-tests",file],[...f.flags,"--inbox-tests","relative"]]) {
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...args]).status,2);
  }
});

function renderReport(commit) {
  const result={page:"index.html",viewport:"mobile",status:"failed",completedSteps:1,assertions:1,
    evidence:"PRIVATE",mismatches:["PRIVATE"],loadMs:5,maxLoadMs:null,lcpMs:null,maxLcpMs:null,
    layoutShift:0,maxLayoutShift:null,worstInteractionMs:null,overflowPx:295,pageErrors:0,
    blockedRequests:0,loadedAssets:["index.html"],accessibility:[
      {rule:"color-contrast",impact:"serious",nodes:8},{rule:"private-rule",impact:"moderate",nodes:2}]};
  const issues=["browser.result","browser.overflow","axe.color-contrast","axe.private-rule"].map((rule,i)=>({
    rule,priority:i===3?"review":"blocker",file:"index.html",line:1,action:"PRIVATE",title:"PRIVATE",evidence:"PRIVATE"}));
  const first=[{result,issues}],second=structuredClone(first);
  second[0].result.overflowPx=294;
  second[0].result.loadMs=12;
  return {version:1,commit,planSha256:"a".repeat(64),pageSha256:"b".repeat(64),
    pythonImage:"sha256:"+"c".repeat(64),browserImage:"sha256:"+"d".repeat(64),
    inputs:2,pageBytes:3000,status:"failed",attempts:[first,second]};
}

test("generated pages require two consistent visits with matching issues and a pinned commit",()=>{
  const head="a".repeat(40),pin="d".repeat(64);
  for (const change of [
    r=>r.status="passed", r=>r.commit="b".repeat(40), r=>r.status="unverified",
    r=>r.attempts.pop(),r=>r.attempts=[[],[]],r=>r.attempts[1].pop(),
    r=>r.attempts[1][0].result.viewport="desktop",r=>r.attempts[1][0].result.blockedRequests=1,
    r=>r.attempts[1][0].result.loadMs=null,r=>r.attempts[1][0].result.overflowPx=0,
    r=>r.attempts[1][0].result.accessibility[0].nodes=7,
    r=>r.attempts[1][0].result.mismatches=["other"],
    r=>r.attempts.forEach(([v])=>v.issues.pop()),
    r=>r.attempts.forEach(([v])=>v.issues[1].rule="browser.page-error"),
    r=>r.attempts.forEach(([v])=>v.issues[2].priority="review"),
    r=>r.attempts.forEach(([v])=>v.result.assertions=0),
    r=>r.attempts.forEach(([v])=>v.result.pageErrors=1),
    r=>r.attempts.forEach(([v])=>v.result.maxLoadMs=10),
    r=>r.browserImage="latest",r=>r.planSha256="?",r=>r.pageBytes=0,r=>r.inputs=2001,
  ]) {
    const report=renderReport(head);
    change(report);
    assert.throws(()=>summarizeRender(report,head,pin),String(change));
  }
  const report=renderReport(head);
  for (const [v] of report.attempts) {
    Object.assign(v.result,{mismatches:[],overflowPx:0,accessibility:[],status:"passed"});
    v.issues=[];
  }
  report.status="passed";
  assert.equal(summarizeRender(report,head,pin).status,"passed");
  for (const [v] of report.attempts) v.result.maxLoadMs=4;
  assert.throws(()=>summarizeRender(report,head,pin));
  report.status="failed";
  for (const [v] of report.attempts) {
    v.result.status="failed";
    v.issues.push({rule:"budget.page-load",file:"index.html",line:1,priority:"blocker"});
  }
  assert.equal(summarizeRender(report,head,pin).journeys[0].findings[0].rule,"budget.page-load");
});

test("a successful render leaves static warnings and scheduled results intact",async t=>{
  const f=setup(t), file=f.file+".render", tests=f.file+".tests";
  const report=renderReport(f.head);
  for (const [v] of report.attempts) {
    Object.assign(v.result,{mismatches:[],overflowPx:0,accessibility:[],status:"passed"});
    v.issues=[];
  }
  report.status="passed";
  const save=()=>{
    const bytes=JSON.stringify(report);
    writeFileSync(file,bytes);
    return f.start([...f.flags,"--inbox-tests",tests,"--inbox-render",file,
      "--inbox-render-sha256",createHash("sha256").update(bytes).digest("hex")]);
  };
  writeFileSync(tests,JSON.stringify({version:1,kind:"contract",repository:"sample/shop",id:12,head:f.head,
    generatedAt:f.data.generatedAt,reviewedAt:f.data.generatedAt,image:"sha256:"+"a".repeat(64),
    contractSha256:"b".repeat(64),behavior:"failed",total:1,failed:1,failures:["PRICE case 1"],passed:[]}));
  f.save({...f.data,verdict:"incomplete"});
  const pass=(await call(await save())).structuredContent;
  assert.equal(pass.rendered.status,"passed");
  assert.equal(pass.scheduled.behavior,"failed");
  assert.deepEqual(pass.warnings,["incomplete-brief"]);
  assert.equal(pass.behavior,"unverified");
  assert.equal(pass.verifiedPatch,false);
  report.status="failed";
  for (const [v] of report.attempts) {
    v.result.status="failed";
    v.issues.push({rule:"browser.interaction",file:"index.html",line:1,priority:"blocker"});
  }
  const interrupted=(await call(await save())).structuredContent;
  assert.equal(interrupted.rendered.journeys[0].findings[0].rule,"browser.interaction");
  report.commit="b".repeat(40);
  const mismatch=(await call(await save())).structuredContent;
  assert.equal(mismatch.rendered,undefined);
  assert.deepEqual(mismatch.warnings,["incomplete-brief","render-unavailable"]);
  assert.deepEqual(mismatch.scheduled,pass.scheduled);
});

test("inbox checks the exact render bytes on every call and isolates suggestions from local proof",async t=>{
  const f=setup(t), file=f.file+".render", data=JSON.stringify(renderReport(f.head));
  const digest=createHash("sha256").update(data).digest("hex");
  const flags=["--inbox-render",file,"--inbox-render-sha256",digest];
  for (const args of [flags,[...f.flags,...flags.slice(0,2)],[...f.flags,...flags.slice(2)],
    [...f.flags,...flags.slice(0,3),"invalid"],[...f.flags,flags[0],"relative",...flags.slice(2)]]) {
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...args]).status,2);
  }
  writeFileSync(file,data);
  f.save({...f.data,verdict:"incomplete"});
  const client=await f.start([...f.flags,...flags]);
  assert.equal((await call(client,{render:file})).isError,true);
  writeFileSync(f.testFile,"import './price.js'; test.only('example',run);\n");
  const result=await call(client);
  assert.doesNotMatch(JSON.stringify(result),/private/i);
  const s=result.structuredContent;
  assert.deepEqual(s.warnings,["incomplete-brief","working-changes"]);
  assert.equal(s.autopilot.verdict,"incomplete");
  assert.equal(s.rendered.commit,f.head);
  assert.equal(s.rendered.reportSha256,digest);
  assert.equal(s.rendered.status,"failed");
  assert.equal(s.behavior,"unverified");
  assert.equal(s.verifiedPatch,false);
  const j=s.rendered.journeys[0];
  assert.deepEqual(j.overflowPx,[295,294]);
  assert.equal(j.mismatches,1);
  assert.match(j.findings[1].action,/wrap/);
  assert.equal(j.findings[2].nodes,8);
  assert.equal(j.findings[3].rule,"axe.other");
  const unavailable=async client=>{
    const report=(await call(client)).structuredContent;
    assert.equal(report.rendered,undefined);
    assert(report.warnings.includes("render-unavailable"));
    assert.equal(report.working.tasks[0].rule,"alchemi.quality.focused-test");
  };
  writeFileSync(file,data+"\n");
  await unavailable(client);
  rmSync(file);
  await unavailable(client);
  const inside=join(f.root,"render.json");
  writeFileSync(inside,data);
  symlinkSync(inside,file);
  await unavailable(client);
  await unavailable(await f.start([...f.flags,flags[0],inside,...flags.slice(2)]));
});
