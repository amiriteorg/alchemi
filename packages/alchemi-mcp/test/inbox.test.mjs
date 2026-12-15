import { createHash } from "node:crypto";
import { approvePage, summarizePageFix, summarizeRender } from "../dist/render.js";
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import {checkProject} from "../../../tools/autopilot-checks.mjs";
import { brief } from "../../../tools/agent-brief.mjs";
import { checkWorkspace, readBrief } from "../dist/inbox.js";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
function setup(t,rust=false) {
  const dir=mkdtempSync(join(tmpdir(),"alchemi-inbox-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"checkout"), file=join(dir,"shop.json");
  mkdirSync(root);
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q","--object-format=sha1");
  writeFileSync(join(root,"price.js"),"export const price = 3;\n");
  const testFile=join(root,"price.test.js");
  writeFileSync(testFile,"import './price.js';\n");
  if (rust) writeFileSync(join(root,"guards.rs"),
    '#[test]\nfn private_case(){ if true {return;} panic!("PRIVATE_FAILURE"); }\n');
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

test("PR briefs retain identity and merge base and never imply verified behavior",async t=>{
  const f=setup(t);
  const pull={number:14,id:91,repositoryId:12,draft:true,target:"f".repeat(40),newBlockers:0};
  const base="b".repeat(40);
  const data={...f.data,pull,base,comparison:"review",newFindings:1,
    tasks:[{...f.data.tasks[0],scope:"new",suggestion:"PRIVATE",verify:"PRIVATE"}]};
  f.save(data);
  const client=await f.start();
  const result=await call(client);
  assert(!JSON.stringify(result).includes("PRIVATE"));
  const report=result.structuredContent;
  assert.deepEqual(report.pull,pull);
  assert.equal(report.previousCommit,base);
  assert.equal(report.reviewedCommit,f.head);
  assert.equal(report.behavior,"unverified");
  assert.equal(report.verifiedPatch,false);
  assert.equal(report.autopilot.tasks[0].suggestion,f.data.tasks[0].suggestion);
  for(const change of [{base:null},{base:f.head},{behavior:"passed"},{regressions:0},{warnings:["PRIVATE"]},{comparison:"incomplete"},
    {newFindings:0},{pull:{...pull,target:f.head}},{pull:{...pull,number:0}},{pull:{...pull,newBlockers:1}},
    {pull:{...pull,description:"PRIVATE"}}]) {
    f.save({...data,...change});
    const rejected=await call(client);
    assert(rejected.isError && !rejected.structuredContent && !JSON.stringify(rejected).includes("PRIVATE"));
  }
  f.save();
  assert.equal((await call(client)).structuredContent.pull,undefined);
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

test("workspace drift gives an agent a refresh action only for the matching scan",async t=>{
  const f=setup(t),file=f.file+".tests",stamp=f.data.generatedAt;
  const drift={changed:3,total:57,attemptedHead:f.head,workspaceSha256:"a".repeat(64),reviewedAt:stamp};
  const record={version:1,kind:"contract",repository:"Sample/Shop",generatedAt:stamp,stage:"review",
    behavior:"unverified",head:null,checkoutChecked:false,warnings:["PRIVATE"]};
  const save=(d={},fields={})=>writeFileSync(file,JSON.stringify({...record,workspaceDrift:{...drift,...d},...fields}));
  save();
  const client=await f.start([...f.flags,"--inbox-tests",file]);
  const read=async()=> (await call(client)).structuredContent;
  const first=await read();
  assert.deepEqual(first.warnings,["tests-unavailable"]);
  assert.equal(first.scheduled,undefined);
  assert.equal(first.workspaceDrift.changed,3);
  assert.equal(first.behavior,"unverified");
  assert.equal(first.verifiedPatch,false);
  const next=await client.callTool({name:"alchemi_next",arguments:{}});
  assert.equal(next.structuredContent.actions[0].reason,"refresh");
  assert.match(next.structuredContent.actions[0].suggestion,/3 of 57/);
  assert.equal(next.structuredContent.contract,undefined);
  assert(!JSON.stringify([first,next]).includes("PRIVATE"));
  for (const change of [{attemptedHead:"b".repeat(40)},{changed:0},{total:2},{total:1001},
    {changed:true},{reviewedAt:"2001-01-01T00:00:00Z"},{advice:"PRIVATE"},{workspaceSha256:"PRIVATE"}]) {
    save(change);
    const rejected=await read();
    assert.equal(rejected.workspaceDrift,undefined);
    assert.equal(rejected.scheduled,undefined);
    assert(!JSON.stringify(rejected).includes("PRIVATE"));
  }
  for(const change of [{head:f.head},{stage:"running"},{repository:"other/shop"},{pr:4},{failed:1}]) {
    save({},change);
    assert.equal((await read()).workspaceDrift,undefined);
  }
  const pull={number:4,id:91,repositoryId:12,draft:true,target:"f".repeat(40),newBlockers:0};
  const base="b".repeat(40);
  f.save({...f.data,pull,base,comparison:"no-new-findings",newFindings:0});
  save();
  assert.equal((await read()).workspaceDrift,undefined);
  save({pull,base,briefAt:stamp},{pr:4});
  assert.equal((await read()).workspaceDrift.changed,3);
  save({pull,base,briefAt:"2001-01-01T00:00:00Z"},{pr:4});
  assert.equal((await read()).workspaceDrift,undefined);
});

test("scheduled PR evidence belongs to one brief even when commits coincide",async t=>{
  const f=setup(t),file=f.file+".tests";
  const pull={number:14,id:91,repositoryId:12,draft:true,target:"f".repeat(40),newBlockers:0};
  const base="b".repeat(40),stamp=f.data.generatedAt;
  const data={...f.data,pull,base,comparison:"no-new-findings",newFindings:0};
  const record={version:1,kind:"contract",repository:"Sample/Shop",id:12,head:f.head,
    generatedAt:stamp,reviewedAt:stamp,image:"sha256:"+"a".repeat(64),contractSha256:"b".repeat(64),
    behavior:"passed",total:1,failed:0,failures:[],passed:["PRICE case 1"]};
  const save=(change={})=>writeFileSync(file,JSON.stringify({...record,pull,base,briefAt:stamp,...change}));
  f.save(data);
  save();
  const client=await f.start([...f.flags,"--inbox-tests",file]);
  const read=async()=> (await call(client)).structuredContent;
  const first=await read();
  assert.equal(first.scheduled.behavior,"passed");
  assert.deepEqual(first.pull,pull);
  assert.equal(first.behavior,"unverified");
  assert.equal(first.verifiedPatch,false);
  for (const change of [{pull:undefined,base:undefined,briefAt:undefined},{id:13},{warnings:["PRIVATE"]},
    {base:pull.target},{briefAt:"2001-01-01T00:00:00Z"},{reviewedAt:"2001-01-01T00:00:00Z"},
    ...[{id:92},{repositoryId:13},{number:15},{target:base},{draft:false}].map(v=>({pull:{...pull,...v}}))]) {
    save(change);
    const rejected=await read();
    assert.deepEqual(rejected.warnings,["tests-unavailable"]);
    assert.equal(rejected.scheduled,undefined);
    assert.deepEqual(rejected.pull,pull);
    assert(!JSON.stringify(rejected).includes("PRIVATE"));
  }
  save();
  f.save({...data,generatedAt:new Date(Date.parse(stamp)+1).toISOString()});
  assert.equal((await read()).scheduled,undefined);
  f.save();
  assert.equal((await read()).scheduled,undefined);
  save({pull:undefined});
  assert.equal((await read()).scheduled,undefined);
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
  const compact=await client.callTool({name:"alchemi_next",arguments:{}});
  assert.equal(compact.structuredContent.contract,"failed");
  assert.equal(compact.structuredContent.actions[0].source,"contract");
  assert.equal(compact.structuredContent.actions[0].cases,2);
  assert.match(compact.structuredContent.actions[0].suggestion,/toolchain/);
  assert(!JSON.stringify(compact).includes("PRIVATE"));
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
  const next=await client.callTool({name:"alchemi_next",arguments:{}});
  const compact=next.structuredContent;
  assert.equal(compact.render,"failed");
  assert.equal(compact.actions.length,5);
  assert(compact.omittedActions>0);
  assert.equal(compact.actions[0].reason,"refresh");
  assert.equal(compact.actions[1].source,"working");
  assert(compact.actions.some(a=>a.journey===1 && a.reason==="browser.overflow"));
  assert(!JSON.stringify(next).includes("PRIVATE"));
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

test("page verification needs an explicit runtime separate from inbox and audit settings",async t=>{
  const f=setup(t), image="sha256:"+"c".repeat(64);
  const flags=[...f.flags,"--inbox-render",f.file+".page","--inbox-render-sha256","a".repeat(64)];
  const page=["--page-plan",f.file+".plan","--page-python-image",image,
    "--page-browser-image",image,"--page-docker-socket","/absent.sock"];
  const name="alchemi_verify_page_fix";
  const off=await f.start([...flags,"--sandbox-image",image,"--docker-socket","/absent.sock"]);
  assert(!(await off.listTools()).tools.some(tool=>tool.name===name));
  for (const args of [[...f.flags,...page],...page.filter((_,i)=>!(i%2)).map((_,i)=>
    [...flags,...page.slice(0,2*i),...page.slice(2*i+2)]),
    ...[1,3,5,7].map(i=>[...flags,...page.with(i,"relative")])]) {
    const bad=spawnSync(process.execPath,[server,"--root",f.root,...args]);
    assert.equal(bad.status,2);
  }
  const client=await f.start([...flags,...page]);
  assert((await client.listTools()).tools.some(tool=>tool.name===name));
  const args={candidateCommit:"d".repeat(40), reportSha256:"a".repeat(64)};
  for (const extra of [{candidateCommit:"HEAD"},{candidateCommit:"b".repeat(7)},
    {command:"true"},{plan:f.file},{dockerSocket:"/absent"},{image},{patch:"edit"}]) {
    const result=await client.callTool({name,arguments:{...args,...extra}});
    assert.equal(result.isError,true);
    assert.match(result.content[0].text,/invalid|unrecognized/i);
  }
  const missing=await client.callTool({name,arguments:args});
  assert.equal(missing.isError,true);
  assert(!JSON.stringify(missing).includes(f.file));
});

test("comparison checks the original defect, evidence, candidate identity and exit together",()=>{
  const base="e".repeat(40), head="f".repeat(40), pin="0".repeat(64);
  const baseline=renderReport(base);
  const plan={version:1,commit:base,files:["a.py","a.html"],followFiles:["a.html"],
    journeys:[{viewport:"mobile",steps:[{}],expect:[{}]}]};
  const approve=(change={})=>approvePage(baseline,base,{...plan,...change},baseline.pythonImage,baseline.browserImage);
  for(const change of [{commit:head},{files:[]},{followFiles:[]},{journeys:[{...plan.journeys[0],steps:[]}]}])
    assert.throws(()=>approve(change));
  assert.throws(()=>approvePage(baseline,base,plan,baseline.pythonImage,baseline.pythonImage));
  const approved=approve();
  const candidate=renderReport(head);
  candidate.status="passed";
  candidate.pageSha256="1".repeat(64);
  for(const [v] of candidate.attempts) {
    Object.assign(v.result,{mismatches:[],overflowPx:0,accessibility:[],status:"passed"});
    v.issues=[];
  }
  const proof={version:1,baseline,candidate,changedFiles:1,outcome:"journeysVerified"};
  const compare=(value,code=0)=>summarizePageFix(value,code,approved,head,pin);
  const report=compare(proof);
  assert(!JSON.stringify(report).includes("PRIVATE"));
  assert.equal(report.verifiedPatch,false);
  assert.equal(report.candidate.journeys[0].findings.length,0);
  assert.equal(report.baseline.journeys[0].findings.length,4);
  assert.throws(()=>compare(proof,1));
  for (const change of [
    p=>p.baseline.commit=head,p=>p.candidate.commit=base,p=>p.candidate.pythonImage=p.candidate.browserImage,
    p=>p.candidate.planSha256=pin,p=>p.baseline.pageSha256=pin,p=>p.candidate.pageSha256=p.baseline.pageSha256,
    p=>p.candidate.attempts.pop(),p=>p.changedFiles=2,p=>p.changedFiles=0,
    p=>p.candidate.attempts.forEach(([v])=>v.result.completedSteps=0),
    p=>p.candidate.attempts.forEach(([v])=>v.result.maxLoadMs=500),
    p=>p.baseline.attempts.forEach(([v])=>v.result.mismatches=["different"]),
    p=>p.baseline.attempts.forEach(([v])=>v.result.accessibility[1].nodes++),
    p=>p.candidate.attempts.forEach(([v])=>v.result.viewport="desktop"),
    p=>p.candidate.attempts.forEach(([v])=>v.result.blockedRequests=1),
  ]) {
    const value=structuredClone(proof);
    change(value);
    assert.throws(()=>compare(value),String(change));
  }
  const missing=structuredClone(baseline);
  missing.attempts.forEach(([v])=>v.result.maxLcpMs=2000);
  assert.throws(()=>approvePage(missing,base,plan,baseline.pythonImage,baseline.browserImage));
  const failed=renderReport(head);
  failed.pageSha256=pin;
  assert.equal(compare({...proof,candidate:failed,outcome:"candidateFailed"},1).outcome,"candidateFailed");
  assert.throws(()=>compare({...proof,candidate:failed}));
  const unchanged={...candidate,pageSha256:baseline.pageSha256};
  assert.equal(compare({...proof,candidate:unchanged,outcome:"unchangedPage"},2).outcome,"unchangedPage");
  for (const [v] of candidate.attempts) {
    v.issues.push(baseline.attempts[0][0].issues[3]);
    v.result.accessibility.push(baseline.attempts[0][0].result.accessibility[1]);
  }
  assert.throws(()=>compare(proof));
  assert.equal(compare({...proof,outcome:"reviewRequired"},2).outcome,"reviewRequired");
});

test("a report rotated while the CLI was running withholds even a clean comparison",async t=>{
  const f=setup(t), baseline=renderReport(f.head), candidateCommit="e".repeat(40);
  const plan=f.file+".plan", report=f.file+".report", binary=f.file+".mjs";
  const bytes=JSON.stringify({version:1,commit:f.head,files:["a.py","a.html"],followFiles:["a.html"],
    journeys:[{viewport:"mobile",steps:[{}],expect:[{}]}]});
  writeFileSync(plan,bytes);
  baseline.planSha256=createHash("sha256").update(bytes).digest("hex");
  const source=JSON.stringify(baseline);
  const reportSha256=createHash("sha256").update(source).digest("hex");
  writeFileSync(report,source);
  const candidate=structuredClone(baseline);
  Object.assign(candidate,{commit:candidateCommit,status:"passed",pageSha256:"f".repeat(64)});
  for(const [v] of candidate.attempts) {
    Object.assign(v.result,{mismatches:[],overflowPx:0,accessibility:[],status:"passed"});
    v.issues=[];
  }
  const proof={version:1,outcome:"journeysVerified",changedFiles:1,baseline,candidate};
  // This trusted stand-in lives outside the simulated checkout. Change the
  // report between request and response without depending on wall time.
  writeFileSync(binary, `#!/usr/bin/env node
import { appendFileSync, existsSync } from "node:fs";
import assert from "node:assert/strict";
assert.deepEqual(process.argv.slice(2),${JSON.stringify(["render",f.root,"--verify-fix","--head",candidateCommit,
    "--plan",plan,"--plan-sha256",baseline.planSha256,"--python-image",baseline.pythonImage,
    "--browser-image",baseline.browserImage,"--docker-socket","/absent.sock"])});
if(existsSync(${JSON.stringify(report+".rotate")})) appendFileSync(${JSON.stringify(report)}," ");
console.log(${JSON.stringify(JSON.stringify(proof))});
`,{mode:0o700});
  const client=await f.start([...f.flags,"--binary",binary,"--inbox-render",report,"--inbox-render-sha256",reportSha256,
    "--page-plan",plan,"--page-python-image",baseline.pythonImage,"--page-browser-image",baseline.browserImage,
    "--page-docker-socket","/absent.sock"]);
  const run=()=>client.callTool({name:"alchemi_verify_page_fix",arguments:{candidateCommit,reportSha256}});
  assert.equal((await run()).structuredContent.outcome,"journeysVerified");
  writeFileSync(report+".rotate","");
  const result=await run();
  assert.equal(result.isError,true);
  assert.equal(result.structuredContent,undefined);
  assert(!JSON.stringify(result).includes("PRIVATE"));
});

test("alchemi_next ranks local blockers, keeps revision scope and suppresses stale guidance",async t=>{
  const f=setup(t);
  const off=await f.start([]);
  assert(!(await off.listTools()).tools.some(tool=>tool.name==="alchemi_next"));
  const client=await f.start();
  const next=(args={})=>client.callTool({name:"alchemi_next",arguments:args});
  assert.equal((await next({path:f.file})).isError,true);
  f.save({...f.data,tasks:[{...f.data.tasks[0],suggestion:"PRIVATE",verify:"PRIVATE"}]});
  writeFileSync(f.testFile,"import './price.js'; test.only('PRIVATE',run);\n");
  const reply=await next();
  assert.ok(!reply.isError);
  assert(!JSON.stringify(reply).includes("PRIVATE"));
  const r=reply.structuredContent;
  assert.equal(r.reviewedCommit,f.head);
  assert.equal(r.behavior,"unverified");
  assert.equal(r.verifiedPatch,false);
  assert.deepEqual(r.warnings,["working-changes"]);
  assert.equal(r.actions[0].source,"working");
  assert.equal(r.actions[0].reason,"alchemi.quality.focused-test");
  assert.equal(r.actions[0].priority,"blocker");
  assert.equal(r.actions[0].file,"price.test.js");
  assert.equal(r.actions[1].source,"autopilot");
  assert.match(r.actions[1].verify,/fai[l]/);
  assert.equal(r.snapshotId,(await call(client)).structuredContent.working.snapshotId);
  assert.equal(r.focus,"all");
  assert.equal((await next({focus:"main"})).isError,true);
  const reviewed=(await next({focus:"reviewed"})).structuredContent;
  assert.equal(reviewed.focus,"reviewed");
  assert.deepEqual(reviewed.actions,[r.actions[1]]);
  assert.deepEqual(reviewed.warnings,r.warnings);
  assert.equal(reviewed.workingFindings,r.workingFindings);
  f.save({...f.data,generatedAt:"2001-01-01T00:00:00Z"});
  const stale=(await next()).structuredContent;
  assert.deepEqual(stale.warnings,["stale","working-changes"]);
  assert.deepEqual(stale.actions.map(a=>a.reason),["refresh"]);
  f.save({...f.data,verifiedPatch:true});
  assert.equal((await next()).isError,true);
});

test("the top five distinguish blockers, security reviews, test hints and repeated tooling issues",async t=>{
  const f=setup(t);
  const tasks=[
    [".agents/lib/eng.py","quality.empty-catch"],["page.js","testing.no-import"],
    ["page.js","quality.empty-catch"],["login.js","alchemi.security.credential-literal"],
    ["a.js","quality.empty-catch"],["b.js","quality.empty-catch"],
    [".agents/check.js","alchemi.quality.focused-test","blocker"],
  ].map(([file,rule,priority="review"])=>({...f.data.tasks[0],file,rule,priority}));
  f.save({...f.data,verdict:"blocked",findings:tasks.length,blockers:1,tasks});
  const client=await f.start();
  const r=(await client.callTool({name:"alchemi_next",arguments:{}})).structuredContent;
  assert.equal(r.omittedActions,2);
  assert.deepEqual(r.actions.map(a=>a.file),[".agents/check.js","login.js","page.js","a.js","b.js"]);
  assert.equal(r.actions[2].reason,"quality.empty-catch");
});

function rustFixture(t,image="sha256:"+"a".repeat(64)) {
  const f=setup(t,true),file=f.file+".rust";
  const binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
  const plan=JSON.parse(execFileSync(binary,["rust-test",f.root,"--head",f.head,"--standalone","guards.rs",
    "--probe-returns","guards.rs","--plan","--sandbox-image",image]));
  const save=(value,bytes=JSON.stringify(value,null,2)+"\n")=>{
    writeFileSync(file,bytes);
    return ["--rust-report",file,"--rust-report-sha256",createHash("sha256").update(bytes).digest("hex")];
  };
  return {...f,plan,approve:save,rustFile:file};
}

const rustCall=(client,name="alchemi_rust_results",args={})=>client.callTool({name,arguments:args},undefined,{timeout:300000});
const run={stage:"complete",harnesses:1,passed:1,failed:0,ignored:0};

test("Rust evidence is bound to the local plan, never promotes early exits and never follows a rotated file",async t=>{
  const f=rustFixture(t),plan=f.plan;
  const report={...plan,attempts:[run,run],reason:"earlyReturnObserved",returnProbe:{
    ...plan.returnProbe,attempts:[run,run],returnedEarly:[2]}};
  const flags=f.approve(report);
  const client=await f.start([...f.flags,...flags]);
  const tools=(await client.listTools()).tools.map(x=>x.name);
  assert(tools.includes("alchemi_rust_results") && !tools.includes("alchemi_recheck_rust"));
  const result=await rustCall(client);
  const r=result.structuredContent;
  assert.equal(r.source,"approved");
  assert.equal(r.canRecheck,false);
  assert.equal(r.observed.passed,1);
  assert.deepEqual(r.probe.returnedEarly,[2]);
  assert.equal(r.behavior,"unverified");
  assert.equal(r.verifiedPatch,false);
  assert.equal(r.approvalSha256,flags[3]);
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE|private_case/);
  const inbox=(await call(client)).structuredContent;
  assert.deepEqual(inbox.rust,r);
  const next=async()=> (await rustCall(client,"alchemi_next",{focus:"reviewed"})).structuredContent;
  const n=await next();
  assert.equal(n.rust,"unverified");
  const task=n.actions.find(a=>a.source==="rust");
  assert.equal(task.line,2);
  assert.equal(task.file,"guards.rs");
  assert.equal(task.reason,"earlyReturnObserved");
  assert.equal(task.cases,1);
  assert.match(task.suggestion,/prerequisites/);
  f.save({...f.data,generatedAt:"2001-01-01T00:00:00Z"});
  assert.equal((await next()).rust,undefined);
  assert.equal((await call(client)).structuredContent.rust,undefined);
  f.save();
  writeFileSync(join(f.root,"guards.rs"),"// changed\n");
  f.git("add","guards.rs");
  f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","change");
  f.save({...f.data,head:f.git("rev-parse","HEAD")});
  const moved=(await call(client)).structuredContent;
  assert(moved.warnings.includes("rust-unavailable"));
  assert.equal(moved.rust,undefined);
  assert.equal((await rustCall(client)).structuredContent.headCommit,f.head);
  f.approve(plan);
  assert.equal((await rustCall(client)).isError,true);
  f.save();
  const unavailable=(await call(client)).structuredContent;
  assert.equal(unavailable.rust,undefined);
  assert(unavailable.warnings.includes("rust-unavailable"));
  assert.equal(unavailable.autopilot.findings,1);
  const altered=await f.start(f.approve({...report,inputs:["PRIVATE.rs"]}));
  const rejected=await rustCall(altered);
  assert(rejected.isError && !JSON.stringify(rejected).includes("PRIVATE"));
  const ambiguous=await f.start(f.approve(plan,JSON.stringify(plan,null,2).replace('{','{\n  "version": 1,')+"\n"));
  assert((await rustCall(ambiguous)).isError);
  const inside=join(f.root,"report.json");
  writeFileSync(inside,JSON.stringify(report,null,2)+"\n");
  rmSync(f.rustFile);
  symlinkSync(inside,f.rustFile);
  assert((await rustCall(client)).isError);
  for (const extra of [flags.slice(0,2),["--rust-report","relative",...flags.slice(2)],
    [...flags,"--rust-image",plan.image],[...flags,"--rust-docker-socket","/tmp/socket"]])
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...extra]).status,2);
});

test("Rust recheck runs only the approved commit, image, snapshot and guard selection",
  {skip:process.env.ALCHEMI_RUST_MCP!=="1"},async t=>{
    const image=process.env.ALCHEMI_RUST_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
    assert(image && socket);
    const f=rustFixture(t,image);
    const flags=[...f.approve(f.plan),"--rust-docker-socket",socket,"--rust-image",image];
    const client=await f.start(flags);
    const a=(await rustCall(client)).structuredContent;
    assert.equal(a.reason,"notRun");
    assert.equal(a.canRecheck,true);
    const args={snapshotId:a.snapshotId,approvalSha256:a.approvalSha256};
    const recheck=(c,change={})=>rustCall(c,"alchemi_recheck_rust",{...args,...change});
    for (const extra of [{snapshotId:"a".repeat(64)},{approvalSha256:"b".repeat(64)},{socket},{head:f.head},{file:"guards.rs"}])
      assert.equal((await recheck(client,extra)).isError,true);
    const wrong=await f.start([...flags.slice(0,-1),"sha256:"+"f".repeat(64)]);
    assert.equal((await rustCall(wrong)).structuredContent.canRecheck,false);
    assert.equal((await recheck(wrong)).isError,true);
    writeFileSync(join(f.root,"guards.rs"),"invalid edit");
    const result=await recheck(client);
    assert.doesNotMatch(JSON.stringify(result),/private_case|PRIVATE_FAILURE/);
    const r=result.structuredContent;
    assert.equal(r.source,"recheck");
    assert.equal(r.reason,"earlyReturnObserved");
    assert.equal(r.behavior,"unverified");
    assert.equal(r.snapshotId,a.snapshotId);
    assert.deepEqual(r.probe.returnedEarly,[2]);
    assert.equal((await rustCall(client)).structuredContent.reason,"notRun");
  });

test("Rust handoffs bind the scheduled result to the local approval and never substitute an older pass",async t=>{
  const f=rustFixture(t),dir=join(dirname(f.root),"handoff"),repository="sample/shop";
  for (const child of ["metadata","agents","rust"]) mkdirSync(join(dir,child),{recursive:true});
  const save=(path,value)=>{
    const bytes=JSON.stringify(value)+"\n";
    writeFileSync(join(dir,path),bytes);
    return createHash("sha256").update(bytes).digest("hex");
  };
  const {head,data,plan}=f;
  const pass={...plan,attempts:[run,run],reason:"repeatedPass",behavior:"passed",
    returnProbe:{...plan.returnProbe,attempts:[run,run]}};
  const flags=f.approve(pass),approvalSha256=flags[3],time=data.generatedAt;
  const receipt={version:1,kind:"rust",repository,id:9,head,briefAt:time,reviewedAt:time,generatedAt:time,
    approvalSha256,behavior:"unverified",code:2,report:{snapshotId:plan.snapshotId,minTests:plan.minTests,
      reason:"earlyReturnObserved",attempts:[run,run],returnProbe:{lines:[2],attempts:[run,run],returnedEarly:[2]}}};
  const entry={repository,id:9,head,behavior:"passed",total:1,failed:0,verdict:data.verdict};
  const tests=save("shop.json",{version:1,kind:"contract",repository,id:9,head,behavior:"passed",reviewedAt:time,
    generatedAt:time,image:plan.image,contractSha256:"b".repeat(64),total:1,failed:0,failures:[],passed:["price case 1"]});
  const metadata={version:1,scope:"handoff",generatedAt:time,embeddedPython:false,
    digests:{brief:save("agents/shop.json",data),tests},repositories:[entry],exitCode:2};
  save("metadata/heads.json",{[repository]:{head,id:9}});
  const publish=record=>{
    entry.rust={behavior:"unverified",approvalSha256,receiptSha256:save("rust/shop.json",record)};
    save("metadata/summary.json",metadata);
  };
  publish(receipt);
  const args=["--inbox-handoff",dir,"--inbox-repo",repository,"--handoff-id","9"];
  const client=await f.start([...args,...flags]);
  const read=async()=> (await call(client)).structuredContent;
  assert.equal((await rustCall(client)).structuredContent.behavior,"passed");
  const result=await read();
  assert.equal(result.rust.source,"scheduled");
  assert.equal(result.rust.reason,"earlyReturnObserved");
  assert.equal(result.rust.canRecheck,false);
  assert((await rustCall(client,"alchemi_next")).structuredContent.actions.some(a=>a.file==="guards.rs" && a.line===2));
  assert((await call(await f.start(args))).structuredContent.warnings.includes("rust-unavailable"));
  const unavailable=async()=>{
    const current=await read();
    assert(!current.rust && current.warnings.includes("rust-unavailable"));
    assert.equal(current.scheduled.behavior,"passed");
  };
  for (const edit of [r=>r.id++,r=>r.head="a".repeat(40),r=>r.approvalSha256="b".repeat(64),
    r=>r.report.snapshotId="d".repeat(64),r=>r.report.minTests++,r=>r.report.buildProfile="large",
    r=>r.report.returnProbe.lines=[3],r=>r.report.returnProbe.returnedEarly=[],r=>r.report.attempts.pop(),
    r=>r.report.inputs=["PRIVATE"],r=>r.generatedAt=new Date(Date.parse(time)+1000).toISOString()]){
    const changed=structuredClone(receipt);
    edit(changed);
    publish(changed);
    await unavailable();
  }
  publish(receipt);
  rmSync(join(dir,"rust/shop.json"));
  await unavailable();
  entry.rust={behavior:"unverified",approvalRequired:true};
  save("metadata/summary.json",metadata);
  assert((await read()).warnings.includes("rust-approval-required"));
  delete entry.rust;
  metadata.exitCode=0;
  save("metadata/summary.json",metadata);
  await unavailable();
});

test("scheduled Rust evidence requires a current scan and never falls back to the approved result",async t=>{
  const f=rustFixture(t),home=dirname(f.root),share=join(home,".local/share");
  const owner=join(share,"alchemi/sample"),scan="scan-"+Date.now()+"-"+"a".repeat(36);
  const dir=join(owner,scan),briefFile=join(dir,"agents/shop.json");
  const file=join(share,"alchemi-rust/sample/shop.json");
  const write=(path,data)=>writeFileSync(path,JSON.stringify(data)+"\n");
  const read=()=>JSON.parse(readFileSync(file));
  mkdirSync(join(dir,"agents"),{recursive:true,mode:0o700});
  symlinkSync(scan,join(owner,"latest"));
  const pin=head=>{
    write(briefFile,{...f.data,head});
    write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head,verdict:"review"}]});
    write(join(owner,"status.json"),{state:"attention",report:scan,finishedAt:new Date().toISOString()});
  };
  pin(f.head);
  const pass={...f.plan,attempts:[run,run],reason:"repeatedPass",behavior:"passed",
    returnProbe:{...f.plan.returnProbe,attempts:[run,run]}};
  const approved=f.approve(pass);
  const args=["--repo","sample/shop","--id","9","--rust-report",f.rustFile,"--sha256",approved[3],
    "--sandbox-image",f.plan.image,"--docker-socket","/unused"];
  const flags=[...f.flags,...approved,"--inbox-rust",file];
  const check=(fn,options=args)=>checkProject(options,home,fn);
  for (const extra of [["--inbox-rust",file],[...f.flags,"--inbox-rust",file],[...flags.slice(0,-1),"relative"]])
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...extra]).status,2);
  const client=await f.start(flags);
  const inbox=async()=> (await call(client)).structuredContent;
  const next=async()=> (await rustCall(client,"alchemi_next")).structuredContent;
  const report={...pass,reason:"earlyReturnObserved",behavior:"unverified",
    returnProbe:{...pass.returnProbe,returnedEarly:[2]}};
  const simulate=async({head,base,env,selected})=>{
    assert.equal(typeof selected,"function");
    assert.equal(head,f.head);
    assert.equal(base,head);
    assert.deepEqual(env,{PATH:process.env.PATH});
    assert.equal(read().stage,"running");
    assert.equal((await inbox()).rust,undefined);
    await assert.rejects(check(assert.fail),{code:"EEXIST"});
    return {code:2,report};
  };
  const summary=await check(simulate);
  assert.equal(summary.earlyReturns,1);
  assert.doesNotMatch(JSON.stringify(summary),/guards.rs|PRIVATE|attempts/);
  const saved=read();
  assert.equal(statSync(file).mode&0o777,0o600);
  assert.equal(saved.kind,"rust");
  const hit={stage:"buildUnavailable",oomLimitMiB:2048};
  const retry=attempts=>check(async()=>({code:2,report:{...f.plan,reason:"buildUnavailable",attempts}}));
  const memory=await retry([hit,hit]);
  assert.deepEqual(memory.buildOom,{phase:"original",limitMiB:2048});
  assert.deepEqual((await inbox()).rust.buildOom,memory.buildOom);
  const actionAfterOom=(await next()).actions[0];
  assert.equal(actionAfterOom.reason,"buildUnavailable");
  assert.match(actionAfterOom.suggestion,/out-of-memory kill/);
  assert.doesNotMatch(actionAfterOom.suggestion,/--large-build/);
  assert.match(actionAfterOom.verify,/both builds/);
  const low={stage:"buildUnavailable",lowSpaceLimitMiB:1024};
  const storage=await retry([low,low]);
  assert.deepEqual(storage.buildLowSpace,{phase:"original",limitMiB:1024});
  assert.deepEqual((await inbox()).rust.buildLowSpace,storage.buildLowSpace);
  const actionAfterStorage=(await next()).actions[0];
  assert.match(actionAfterStorage.suggestion,/1% free.*1 GiB/);
  assert.match(actionAfterStorage.verify,/both builds/);
  assert.equal((await retry([hit,low])).buildLowSpace,undefined);
  assert.equal((await retry([low,{...low,lowSpaceLimitMiB:3072}])).stage,"evidence");
  assert.equal((await retry([hit,{stage:"buildUnavailable"}])).buildOom,undefined);
  assert.equal((await inbox()).rust.buildOom,undefined);
  assert.equal((await retry([hit,{...hit,oomLimitMiB:6144}])).stage,"evidence");
  assert.equal((await inbox()).rust,undefined);
  write(file,saved);
  assert.equal(saved.code,2);
  assert.equal(saved.report.snapshotId,f.plan.snapshotId);
  assert.equal((await rustCall(client)).structuredContent.behavior,"passed");
  const result=await inbox();
  assert.equal(result.rust.source,"scheduled");
  assert.equal(result.rust.generatedAt,saved.generatedAt);
  assert.equal(result.rust.canRecheck,false);
  assert.equal(result.rust.behavior,"unverified");
  assert.equal(result.verifiedPatch,false);
  assert.equal((await next()).actions[0].reason,"earlyReturnObserved");
  for(const change of [{repository:"sample/other"},{head:"b".repeat(40)},{kind:"selection"},{behavior:"passed"},
    {briefAt:"2001-01-01T00:00:00Z"},{reviewedAt:"2001-01-01T00:00:00Z"},{generatedAt:"2100-01-01T00:00:00Z"},
    {base:f.head},{code:0},{report:pass},{approvalSha256:"f".repeat(64)},{report:{...report,inputs:["PRIVATE"]}},
    {report:{...report,snapshotId:"b".repeat(64)}},{extra:"PRIVATE"}]){
    write(file,{...saved,...change});
    const rejected=await inbox();
    assert.equal(rejected.rust,undefined);
    assert(rejected.warnings.includes("rust-unavailable"));
    assert.equal(rejected.autopilot.findings,1);
    assert(!JSON.stringify(rejected).includes("PRIVATE"));
  }
  write(file,saved);
  const pull={number:3,id:91,repositoryId:9,draft:false,target:"f".repeat(40),newBlockers:0};
  const base="c".repeat(40);
  f.save({...f.data,pull,base,comparison:"no-new-findings",newFindings:0});
  assert.equal((await inbox()).rust,undefined);
  write(file,{...saved,pull,base});
  assert.equal((await inbox()).rust.reason,"earlyReturnObserved");
  write(file,{...saved,pull:{...pull,target:"a".repeat(40)},base});
  assert.equal((await inbox()).rust,undefined);
  f.save();
  let calls=0;
  const unexpected=()=>{calls++;throw Error("unexpected execution");};
  for (const [key,value] of [["--id","8"],["--sandbox-image","sha256:"+"f".repeat(64)],["--sha256","1".repeat(64)]]) {
    const bad=[...args];
    bad[bad.indexOf(key)+1]=value;
    assert.equal((await check(unexpected,bad)).behavior,"unverified");
  }
  for(const extra of ["--selection","--contract","--plan"]) await assert.rejects(check(unexpected,[...args,extra,f.rustFile]));
  assert.equal((await check(unexpected,[...args,"--rust-follow-inputs"])).stage,"approval");
  await assert.rejects(check(unexpected,[...args,"--pr","1","--rust-follow-inputs"]));
  assert.equal((await check(async()=>({code:0,report}))).stage,"evidence");
  writeFileSync(join(f.root,"guards.rs"),"// changed");
  f.git("add","guards.rs");
  f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","change");
  const moved=f.git("rev-parse","HEAD");
  const rotated=await check(async()=>{pin(moved);return {code:0,report:pass};});
  assert.equal(rotated.stage,"evidence");
  assert.equal(read().head,null);
  assert.equal((await check(unexpected)).stage,"approval-required");
  assert.equal(calls,0);
  f.save({...f.data,head:moved});
  const action=await next();
  assert.equal(action.rust,undefined);
  assert(action.warnings.includes("rust-approval-required"));
  assert.match(action.actions[0].suggestion,/new plan/);
});

test("scheduled command evidence reaches the agent only for an exact, current approval",async t=>{
  const f=setup(t),home=dirname(f.root),share=join(home,".local/share");
  const owner=join(share,"alchemi/sample"),scan="scan-"+Date.now()+"-"+"a".repeat(36);
  const dir=join(owner,scan),file=join(share,"alchemi-command/sample/shop.json");
  const write=(path,data)=>writeFileSync(path,JSON.stringify(data)+"\n");
  const read=()=>JSON.parse(readFileSync(file));
  mkdirSync(join(dir,"agents"),{recursive:true,mode:0o700});
  symlinkSync(scan,join(owner,"latest"));
  const pin=head=>{
    write(join(dir,"agents/shop.json"),{...f.data,head});
    write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head,verdict:"review"}]});
    write(join(owner,"status.json"),{state:"attention",report:scan,finishedAt:new Date().toISOString()});
  };
  pin(f.head);
  const spec=join(home,"examples.json"),plan=join(home,"plan.json"),image="sha256:"+"a".repeat(64);
  write(spec,{version:1,entry:"price.js",cases:["unique","changed"].map(id=>({id,exitCode:0,stdout:"PRIVATE"}))});
  const binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
  const data=execFileSync(binary,["command-test",f.root,"--head",f.head,"--spec",spec,"--sandbox-image",image,"--plan"]);
  writeFileSync(plan,data);
  const digest=createHash("sha256").update(data).digest("hex");
  const args=["--repo","sample/shop","--id","9","--command-plan",plan,"--sha256",digest,
    "--command-spec",spec,"--sandbox-image",image,"--docker-socket","/unused"];
  const flags=[...f.flags,"--inbox-command",file,"--command-plan",plan,"--command-plan-sha256",digest,"--command-id","9"];
  for (const extra of [flags.slice(0,-2),[...flags.slice(0,-1),"0"],[...f.flags,"--command-plan","relative"]])
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...extra]).status,2);
  const check=(fn,options=args)=>checkProject(options,home,fn);
  const client=await f.start(flags);
  const inbox=async()=> (await call(client)).structuredContent;
  const next=async()=> (await client.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}})).structuredContent;
  const pass={...JSON.parse(data),behavior:"passed",cases:["unique","changed"].map(id=>({
    id,reason:"match",behavior:"passed",completed:2,mismatches:[]}))};
  const failed={...pass.cases[0],behavior:"failed",reason:"mismatch",mismatches:["stdout"]};
  const failure={...pass,behavior:"failed",cases:[failed,pass.cases[1]]};
  const trial=async({head,base,env})=>{
    assert.equal(head,f.head);
    assert.equal(head,base);
    assert.deepEqual(env,{PATH:process.env.PATH});
    assert.equal(read().stage,"running");
    assert.equal((await inbox()).command,undefined);
    await assert.rejects(check(assert.fail),{code:"EEXIST"});
    return {code:1,report:failure};
  };
  assert.equal((await check(async()=>({code:0,report:pass}))).behavior,"passed");
  assert.equal((await next()).command,"passed");
  assert.equal((await check(trial)).failed,1);
  const saved=read();
  assert.equal(statSync(file).mode&0o777,0o600);
  rmSync(spec); // Agents need no access to the private examples.
  const result=await inbox();
  assert.equal(result.command.behavior,"failed");
  assert.equal(result.behavior,"unverified");
  assert.equal(result.verifiedPatch,false);
  assert(!JSON.stringify(result).includes("PRIVATE"));
  const action=(await next()).actions[0];
  assert.equal(action.source,"command");
  assert.equal(action.caseId,"unique");
  assert.match(action.suggestion,/stdout/);
  const mixed={...failure,behavior:"unverified",cases:[failed,{...pass.cases[1],behavior:"unverified",reason:"incomplete",completed:1}]};
  write(file,{...saved,behavior:"unverified",code:2,report:mixed});
  assert.equal((await inbox()).command.behavior,"unverified");
  assert.deepEqual((await next()).actions.filter(a=>a.source==="command").map(a=>a.reason),["mismatch","incomplete"]);
  const altered=c=>({...failure,cases:[{...failed,...c},pass.cases[1]]});
  for (const change of [{repository:"sample/other"},{id:10},{head:"b".repeat(40)},{kind:"selection"},
    {behavior:"passed"},{code:0},{briefAt:"2001-01-01T00:00:00Z"},{generatedAt:"2100-01-01T00:00:00Z"},
    {approvalSha256:"f".repeat(64)},{report:JSON.parse(data)},{report:altered({id:"PRIVATE"})},
    {report:altered({completed:1})},{report:altered({mismatches:[]})},{report:altered({mismatches:["stderr","stderr"]})},
    {report:altered({reason:"match"})},{report:altered({extra:"PRIVATE"})},{report:{...failure,cases:[failed]}},
    {report:{...failure,snapshotId:"b".repeat(64)}},{report:{...failure,inputs:["PRIVATE.js"]}}]){
    write(file,{...saved,...change});
    const rejected=await inbox();
    assert.equal(rejected.command,undefined);
    assert(rejected.warnings.includes("command-unavailable"));
    assert.equal(rejected.autopilot.findings,1);
    assert(!JSON.stringify(rejected).includes("PRIVATE"));
  }
  write(file,saved);
  const pull={number:3,id:91,repositoryId:9,draft:false,target:"f".repeat(40),newBlockers:0};
  const base="c".repeat(40);
  f.save({...f.data,pull,base,comparison:"no-new-findings",newFindings:0});
  assert.equal((await inbox()).command,undefined);
  write(file,{...saved,pull,base});
  assert.equal((await inbox()).command.behavior,"failed");
  write(file,{...saved,pull:{...pull,target:"a".repeat(40)},base});
  assert.equal((await inbox()).command,undefined);
  f.save();
  write(file,saved);
  writeFileSync(plan,Buffer.concat([data,Buffer.from(" ")]));
  assert.equal((await inbox()).command,undefined);
  writeFileSync(plan,data);
  write(spec,{});
  let calls=0;
  const unexpected=()=>{calls++;throw Error("unexpected execution");};
  for (const key of ["--selection","--contract","--plan","--rust-report"])
    await assert.rejects(check(unexpected,[...args,key,spec]));
  assert.equal((await check(async()=>({code:0,report:failure}))).stage,"evidence");
  writeFileSync(join(f.root,"price.js"),"// changed");
  f.git("add","price.js");
  f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","change");
  const moved=f.git("rev-parse","HEAD");
  assert.equal((await check(async()=>{pin(moved);return {code:0,report:pass};})).stage,"evidence");
  assert.equal(read().head,null);
  assert.equal((await check(unexpected)).stage,"approval-required");
  assert.equal(calls,0);
  f.save({...f.data,head:moved});
  const refresh=await next();
  assert.equal(refresh.command,undefined);
  assert(refresh.warnings.includes("command-approval-required"));
  assert.match(refresh.actions[0].suggestion,/new command plan/);
});

test("the command comparison uses the current scheduled result and keeps candidate advice separate",
  {skip:process.env.ALCHEMI_COMMAND_MCP!=="1"},async t=>{
    const f=setup(t),binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
    const spec=f.file+".spec",approval=f.file+".plan",receipt=f.file+".receipt",file=f.file+".comparison";
    const image=process.env.ALCHEMI_SANDBOX_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
    const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
    const save=(path,value)=>writeFileSync(path,JSON.stringify(value)+"\n");
    save(spec,{version:1,entry:"price.js",cases:[{id:"total",exitCode:0,stdout:"PRIVATE_TOTAL\n"}]});
    const args=["command-test",f.root,"--head",f.head,"--spec",spec,"--sandbox-image",image];
    const plan=execFileSync(binary,[...args,"--plan"]);
    writeFileSync(approval,plan);
    writeFileSync(join(f.root,"price.js"),"console.log('PRIVATE_TOTAL');");
    f.git("add","price.js");
    f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fix");
    const commit=f.git("rev-parse","HEAD");
    args.push("--candidate",commit);
    const pair=JSON.parse(execFileSync(binary,[...args,"--plan"]));
    const raw=execFileSync(binary,[...args,"--snapshot",pair.snapshotId,"--docker-socket",socket]);
    const result=JSON.parse(raw);
    assert.deepEqual(pair.original,JSON.parse(plan));
    assert.equal(result.outcome,"resolved");
    assert(!raw.includes("PRIVATE"));
    rmSync(spec);
    const time=new Date().toISOString();
    const saved={version:1,kind:"command",repository:"sample/shop",id:9,head:f.head,briefAt:f.data.generatedAt,
      reviewedAt:time,generatedAt:time,approvalSha256:hash(plan),behavior:"failed",code:1,report:result.original};
    save(receipt,saved);
    const flags=[...f.flags,"--command-id","9","--inbox-command",receipt,"--command-plan",approval,
      "--command-plan-sha256",hash(plan),"--command-comparison",file];
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...flags]).status,2);
    const load=async bytes=>{
      writeFileSync(file,bytes);
      return f.start([...flags,"--command-comparison-sha256",hash(bytes)]);
    };
    const client=await load(raw);
    const next=async c=>(await c.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}})).structuredContent;
    const inbox=async c=>{
      const response=await call(c);
      assert(!response.isError,response.content[0]?.text);
      assert(response.structuredContent,"Expected a structured inbox response");
      return response.structuredContent;
    };
    const checked=await inbox(client);
    assert.equal(checked.command.behavior,"failed");
    assert.equal(checked.command.comparison.outcome,"resolved");
    assert.equal(checked.command.comparison.candidateCommit,commit);
    assert.equal(checked.verifiedPatch,false);
    assert.equal(checked.behavior,"unverified");
    const queue=await next(client);
    assert.equal(queue.command,"failed");
    assert.equal(queue.commandComparison.outcome,"resolved");
    assert.equal(queue.actions.find(a=>a.source==="command").candidateCommit,commit);
    assert(!JSON.stringify(checked).includes("PRIVATE"));
    const rejected=async c=>{
      const r=await inbox(c);
      assert(r.warnings.includes("command-comparison-unavailable"));
      assert.equal(r.command.comparison,undefined);
      assert.equal(r.command.behavior,"failed");
      assert(!JSON.stringify(r).includes("PRIVATE"));
    };
    writeFileSync(file,Buffer.concat([raw,Buffer.from(" ")]));
    await rejected(client);
    writeFileSync(file,raw);
    const changed=structuredClone(saved);
    changed.report.cases[0].mismatches=["stderr"];
    save(receipt,changed);
    await rejected(client);
    save(receipt,saved);
    for(const override of [{resolved:[]},{regressed:["total"]},{outcome:"baselinePassed"},
        {verifiedPatch:true},{snapshotId:"a".repeat(64)},{candidate:{...result.candidate,headCommit:f.head}},
        {candidate:{...result.candidate,inputs:["PRIVATE.js"]}},
        {candidate:{...result.candidate,cases:[{...result.candidate.cases[0],completed:1}]}}]) {
      const bad=await load(Buffer.from(JSON.stringify({...result,...override},null,2)+"\n"));
      try { await rejected(bad); }
      finally { await bad.close(); }
    }
    writeFileSync(file,raw);
    const stale=new Date(Date.now()-3*3600000).toISOString();
    f.save({...f.data,generatedAt:stale});
    assert.equal((await inbox(client)).command,undefined);
  });

test("comparison advice prioritizes a new failure even when a different example recovered",async()=>{
  const {summarizeComparison}=await import("../dist/command.js");
  const {prioritize}=await import("../dist/next.js");
  const ids=["first","second"];
  const plan={version:1,headCommit:"a".repeat(40),snapshotId:"1".repeat(64),image:"sha256:"+"b".repeat(64),
    inputs:["cli.js"],cases:ids.map(id=>({id,behavior:"unverified",reason:"plan",completed:0,mismatches:[]})),behavior:"unverified"};
  const match=id=>({id,behavior:"passed",reason:"match",completed:2,mismatches:[]});
  const mismatch=id=>({id,behavior:"failed",reason:"mismatch",completed:2,mismatches:["exitCode"]});
  const original={...plan,cases:[mismatch("first"),match("second")],behavior:"failed"};
  const candidate={...plan,headCommit:"c".repeat(40),snapshotId:"2".repeat(64),
    cases:[match("first"),mismatch("second")],behavior:"failed"};
  const hash=createHash("sha256");
  for (const piece of ["node-command-comparison/v1",original.snapshotId,candidate.snapshotId]) {
    const length=Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(piece.length));
    hash.update(length).update(piece);
  }
  const pair={version:1,snapshotId:hash.digest("hex"),changedFiles:1,original,candidate,
    outcome:"regressed",resolved:["first"],regressed:["second"],stillFailing:[],unverified:[],verifiedPatch:false};
  const command={headCommit:original.headCommit,snapshotId:original.snapshotId,behavior:"failed",cases:original.cases};
  const queue=()=>prioritize({repository:"sample/shop",reviewedCommit:plan.headCommit,previousCommit:null,
    generatedAt:new Date().toISOString(),warnings:[],behavior:"unverified",verifiedPatch:false,
    working:{tasks:[],findings:0,snapshotId:"9".repeat(64),changedFiles:0},autopilot:{tasks:[],findings:0},
    command:{...command,comparison:summarizeComparison(pair,plan,command)}},undefined);
  assert.deepEqual(queue().actions.map(a=>[a.reason,a.caseId,a.candidateCommit]),[["regressed","second",candidate.headCommit]]);
  pair.outcome="resolved";
  assert.throws(queue,/Inconsistent/);
  pair.outcome="incomplete";
  pair.unverified=["second"];
  pair.regressed=[];
  candidate.cases[1]={...plan.cases[1],completed:2,reason:"inconsistent"};
  candidate.behavior="unverified";
  assert.equal(queue().actions[0].reason,"inconsistent");
  assert.equal(queue().commandComparison.outcome,"incomplete");
  candidate.cases[1]=match("second");
  candidate.behavior="passed";
  original.cases[1]={...plan.cases[1],completed:1,reason:"incomplete"};
  command.behavior=original.behavior="unverified";
  assert.equal(queue().actions[0].reason,"incomplete");
  assert.equal(queue().actions[0].candidateCommit,undefined);
});

test("generator drift reaches agent advice and impossible counts are rejected",
  {skip:process.env.ALCHEMI_GENERATOR_MCP!=="1"},async t=>{
    const f=setup(t),binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
    const spec=f.file+".spec",approval=f.file+".plan",receipt=f.file+".receipt",file=f.file+".comparison";
    const image=process.env.ALCHEMI_PYTHON_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
    const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
    const save=(path,value)=>writeFileSync(path,JSON.stringify(value)+"\n");
    const commit=value=>{
      writeFileSync(join(f.root,"gen.py"),"from pathlib import Path\np=Path('out')\np.mkdir()\n(p/'PRIVATE.txt').write_text('"+value+"')\n");
      f.git("add",".");
      f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","generator");
      return f.git("rev-parse","HEAD");
    };
    mkdirSync(join(f.root,"out"));
    writeFileSync(join(f.root,"out","PRIVATE.txt"),"original");
    const head=commit("original");
    f.save({...f.data,head});
    const candidate=commit("changed");
    f.git("checkout","-q","--detach",head);
    save(spec,{version:2,entry:"gen.py",generated:{directory:"out"},cases:[{id:"assets",exitCode:0,stdout:""}]});
    const args=["command-test",f.root,"--head",head,"--spec",spec,"--sandbox-image",image];
    const plan=execFileSync(binary,[...args,"--plan"]);
    writeFileSync(approval,plan);
    args.push("--candidate",candidate);
    const pair=JSON.parse(execFileSync(binary,[...args,"--plan"]));
    const run=spawnSync(binary,[...args,"--snapshot",pair.snapshotId,"--docker-socket",socket]);
    assert.equal(run.status,1);
    const result=JSON.parse(run.stdout);
    assert.deepEqual(pair.original,JSON.parse(plan));
    assert.equal(result.outcome,"regressed");
    assert(!run.stdout.includes("PRIVATE"));
    rmSync(spec);
    const time=new Date().toISOString();
    save(receipt,{version:1,kind:"command",repository:"sample/shop",id:9,head,briefAt:f.data.generatedAt,
      reviewedAt:time,generatedAt:time,approvalSha256:hash(plan),behavior:"passed",code:0,report:result.original});
    async function read(bytes) {
      writeFileSync(file,bytes);
      const client=await f.start([...f.flags,"--command-id","9","--inbox-command",receipt,"--command-plan",approval,
        "--command-plan-sha256",hash(plan),"--command-comparison",file,"--command-comparison-sha256",hash(bytes)]);
      try {
        const response=await call(client);
        assert(!response.isError,response.content[0]?.text);
        const queue=await client.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}});
        assert(!queue.isError,queue.content[0]?.text);
        return [response.structuredContent,queue.structuredContent];
      } finally { await client.close(); }
    }
    const [report,next]=await read(run.stdout);
    assert.equal(report.command.generatedFiles,1);
    assert.equal(report.command.behavior,"passed");
    assert.equal(report.command.comparison.outcome,"regressed");
    assert.match(next.actions.find(x=>x.source==="command").suggestion,/0 missing, 1 changed, 0 unexpected/);
    result.candidate.cases[0].drift.changed=2;
    const [rejected]=await read(Buffer.from(JSON.stringify(result,null,2)+"\n"));
    assert(rejected.warnings.includes("command-comparison-unavailable"));
    assert.equal(rejected.command.comparison,undefined);
    assert.equal(rejected.command.behavior,"passed");
  });

test("workspace review identifies drift without promoting an incomplete worker or leaking plan paths",async t=>{
  const f=setup(t),plan=f.file+".workspace",tests=f.file+".tests";
  const hash=s=>createHash("sha256").update(s).digest("hex");
  const approve=()=>{
    const bytes=JSON.stringify({version:1,image:"sha256:"+"b".repeat(64),files:[
      {path:"package.json",sha256:hash("{}")},{path:"bun.lock",sha256:hash("locked")},
      {path:"PRIVATE.sql",sha256:hash("PRIVATE_reference")},
    ]});
    writeFileSync(plan,bytes);
    return hash(bytes);
  };
  const sha=approve();
  const commit=()=>{
    f.git("add",".");
    f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","workspace");
    const head=f.git("rev-parse","HEAD");
    f.save({...f.data,head});
    return head;
  };
  writeFileSync(join(f.root,"package.json"),"{}");
  writeFileSync(join(f.root,"bun.lock"),"locked");
  writeFileSync(join(f.root,"PRIVATE.sql"),"PRIVATE_current");
  const head=commit(),time=f.data.generatedAt;
  const incomplete={version:1,kind:"contract",repository:"sample/shop",generatedAt:time,stage:"review",
    behavior:"unverified",head:null};
  writeFileSync(tests,JSON.stringify(incomplete));
  const options=[...f.flags,"--inbox-tests",tests,"--workspace-plan",plan];
  assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...options]).status,2);
  const client=await f.start([...options,"--workspace-plan-sha256",sha]);
  const read=async(name="alchemi_inbox")=>{
    const reply=await client.callTool({name,arguments:{}});
    assert(!reply.isError,reply.content[0]?.text);
    assert(!JSON.stringify(reply).includes("PRIVATE"));
    return reply.structuredContent;
  };
  writeFileSync(join(f.root,"PRIVATE.sql"),"PRIVATE_reference");
  const first=await read();
  const checked=first.workspaceReview;
  assert.equal(checked.extras.changed,1);
  assert.throws(()=>checkWorkspace(checked,0,head,sha));
  for (const changes of [{matches:true},{approvedFiles:2},{paths:["PRIVATE"]},{headCommit:"a".repeat(40)},
    {workspaceSha256:"b".repeat(64)},{extras:{added:1,changed:0,missing:0}},
    {dependencies:{added:0,changed:0,missing:3}},{verifiedPatch:true},{behavior:"passed"}]) {
    assert.throws(()=>checkWorkspace({...checked,...changes},1,head,sha));
  }
  assert.equal(first.workspaceReview.matches,false);
  assert.equal(first.scheduled,undefined);
  assert(first.warnings.includes("tests-unavailable"));
  assert(first.warnings.includes("workspace-inputs-changed"));
  assert.equal(first.behavior,"unverified");
  assert.equal(first.verifiedPatch,false);
  const action=(await read("alchemi_next")).actions[0];
  assert.equal(action.source,"workspace");
  assert.match(action.suggestion,/1 extra input\. .*Dependency files match/);
  const drift={changed:1,total:3,attemptedHead:head,reviewedAt:time,workspaceSha256:sha};
  writeFileSync(tests,JSON.stringify({...incomplete,workspaceDrift:drift}));
  assert.equal((await read()).workspaceDrift.changed,1);
  for(const delta of [{changed:2},{total:4},{workspaceSha256:"a".repeat(64)}]){
    writeFileSync(tests,JSON.stringify({...incomplete,workspaceDrift:{...drift,...delta}}));
    const r=await read();
    assert.equal(r.workspaceReview,undefined);
    assert(r.warnings.includes("workspace-review-unavailable"));
    assert(r.workspaceDrift);
  }
  writeFileSync(tests,JSON.stringify(incomplete));
  writeFileSync(plan,"{}");
  assert((await read()).warnings.includes("workspace-review-unavailable"));
  approve();
  f.save({...f.data,head,generatedAt:"2001-01-01T00:00:00Z"});
  assert.equal((await read()).workspaceReview,undefined);
  commit();
  const matching=await read();
  assert.equal(matching.workspaceReview.matches,true);
  assert(!matching.warnings.includes("workspace-inputs-changed"));
  assert(matching.warnings.includes("tests-unavailable"));
  assert.equal(matching.behavior,"unverified");
  writeFileSync(join(f.root,"bun.lock"),"changed");
  commit();
  assert.match((await read("alchemi_next")).actions[0].suggestion,/rebuild the offline image/);
});

test("a private Rust comparison rechecks both plans without granting access to execution",async t=>{
  const f=rustFixture(t),file=f.file+".comparison",name="alchemi_rust_comparison";
  const binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
  const other=JSON.parse(execFileSync(binary,["rust-test",f.root,"--head",f.head,"--standalone","guards.rs",
    "--probe-returns","guards.rs","--plan","--sandbox-image","sha256:"+"b".repeat(64)]));
  const original={...f.plan,attempts:[run,run],reason:"earlyReturnObserved",returnProbe:{
    ...f.plan.returnProbe,attempts:[run,run],returnedEarly:[2]}};
  const alternative={...other,attempts:[run,run],reason:"repeatedPass",behavior:"passed",
    returnProbe:{...other.returnProbe,attempts:[run,run]}};
  const comparison={status:"matched",newlyReached:[2],newlySkipped:[],stillSkipped:[]};
  const pair={version:1,kind:"rustGuardComparison",original,alternative,behavior:"unverified",comparison,verifiedPatch:false};
  const flags=data=>{
    const bytes=JSON.stringify(data,null,2)+"\n";
    writeFileSync(file,bytes);
    return ["--rust-comparison",file,"--rust-comparison-sha256",createHash("sha256").update(bytes).digest("hex")];
  };
  const args=flags(pair),client=await f.start([...f.flags,...args]);
  const tools=(await client.listTools()).tools.map(x=>x.name);
  assert(tools.includes(name) && !tools.includes("alchemi_recheck_rust"));
  const result=await rustCall(client,name);
  const r=result.structuredContent;
  assert.deepEqual(r.comparison,comparison);
  assert.equal(r.approvalSha256,args[3]);
  assert.equal(r.original.behavior,"unverified");
  assert.equal(r.alternative.behavior,"passed");
  assert.equal(r.alternative.canRecheck,false);
  assert.equal(r.behavior,"unverified");
  assert.equal(r.verifiedPatch,false);
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE|private_case/);
  assert.equal((await call(client)).structuredContent.rust,undefined);
  const changed=await f.start(flags({...pair,comparison:{status:"differentSuite"}}));
  assert.deepEqual((await rustCall(changed,name)).structuredContent.comparison,{status:"differentSuite"});
  assert((await rustCall(client,name)).isError);
  for (const change of [{behavior:"passed"},{verifiedPatch:true},{comparison:{...comparison,newlyReached:[]}},
    {original:{...original,snapshotId:"c".repeat(64)}},{alternative:{...alternative,snapshotId:"d".repeat(64)}},
    {alternative:original},{alternative:other},{comparison:{status:"inconclusive"}},{extra:"PRIVATE"}]) {
    const reply=await rustCall(await f.start(flags({...pair,...change})),name);
    assert(reply.isError && !JSON.stringify(reply).includes("PRIVATE"));
  }
  for (const extra of [args.slice(0,2),args.slice(2),[args[0],"relative",...args.slice(2)]])
    assert.equal(spawnSync(process.execPath,[server,"--root",f.root,...extra]).status,2);
});

test("scheduled Rust comparisons bind both images and rank the observed side without enabling a recheck",async t=>{
  const f=rustFixture(t),home=dirname(f.root),share=join(home,".local/share");
  const owner=join(share,"alchemi/sample"),scan="scan-"+Date.now()+"-"+"a".repeat(36);
  const dir=join(owner,scan),file=join(share,"alchemi-rust/sample/shop.json");
  const write=(path,data)=>writeFileSync(path,JSON.stringify(data)+"\n");
  mkdirSync(join(dir,"agents"),{recursive:true,mode:0o700});
  symlinkSync(scan,join(owner,"latest"));
  write(join(dir,"agents/shop.json"),f.data);
  write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head:f.head,verdict:"review"}]});
  write(join(owner,"status.json"),{state:"attention",report:scan,finishedAt:new Date().toISOString()});
  const binary=fileURLToPath(new URL("../../../target/release/alchemi",import.meta.url));
  const other="sha256:"+"b".repeat(64);
  const plan=JSON.parse(execFileSync(binary,["rust-test",f.root,"--head",f.head,"--standalone","guards.rs",
    "--probe-returns","guards.rs","--plan","--sandbox-image",f.plan.image,"--compare-image",other]));
  const flags=f.approve(plan);
  const args=["--repo","sample/shop","--id","9","--rust-report",f.rustFile,"--sha256",flags[3],
    "--sandbox-image",f.plan.image,"--docker-socket","/unused"];
  const both=[...args,"--rust-compare-image",other];
  const client=await f.start([...f.flags,...flags,"--inbox-rust",file]);
  const inbox=async()=> (await call(client)).structuredContent;
  const next=async()=> (await rustCall(client,"alchemi_next",{focus:"reviewed"})).structuredContent;
  const check=(fn,options=both)=>checkProject(options,home,fn);
  for (const bad of [args,[...args,"--rust-compare-image",f.plan.image],[...args,"--rust-compare-image","sha256:"+"c".repeat(64)]])
    assert.equal((await check(assert.fail,bad)).behavior,"unverified");
  const trial=(r,skip)=>({...r,attempts:[run,run],reason:skip?"earlyReturnObserved":"repeatedPass",
    behavior:skip?"unverified":"passed",returnProbe:{...r.returnProbe,attempts:[run,run],returnedEarly:skip?[2]:[]}});
  const compare=(a,b)=>({...plan,original:trial(plan.original,a),alternative:trial(plan.alternative,b),
    comparison:{status:"matched",newlyReached:a&&!b?[2]:[],newlySkipped:!a&&b?[2]:[],stillSkipped:a&&b?[2]:[]}});
  const publish=report=>check(async()=>({code:2,report}));
  for (const [a,b,reason] of [[true,false,"newlyReached"],[false,true,"newlySkipped"],[true,true,"stillSkipped"]]){
    const summary=await publish(compare(a,b));
    assert.equal(summary.reason,"matched");
    const result=(await inbox()).rust;
    assert.equal(result.source,"scheduled");
    assert.equal(result.original.source,"scheduled");
    assert.equal(result.alternative.source,"scheduled");
    assert.equal(result.alternative.canRecheck,false);
    const action=(await next()).actions.find(x=>x.source==="rust");
    assert.equal(action.reason,reason);
    assert.equal(action.line,2);
    assert.equal(action.file,"guards.rs");
    assert.equal(action.cases,1);
  }
  const plain={stage:"buildUnavailable"},hit={...plain,oomLimitMiB:2048};
  const stopped=(side,attempts)=>({...side,attempts,reason:"buildUnavailable"});
  const low={...plain,lowSpaceLimitMiB:1024};
  for (const repeated of [false,true]) {
    await publish({...plan,comparison:{status:"inconclusive"},
      original:stopped(plan.original,[low,repeated?low:hit]),
      alternative:stopped(plan.alternative,[hit,repeated?hit:low])});
    const action=(await next()).actions.find(x=>x.source==="rust");
    assert.equal(action.reason,"inconclusive");
    assert.equal(action.suggestion.includes("out-of-memory"),repeated);
    assert.equal(action.suggestion.includes("1% free"),repeated);
    if (repeated) assert.match(action.suggestion,/Original image.*1 GiB/);
    if (repeated) assert.match(action.suggestion,/Alternative image.*2 GiB/);
  }
  const deadline={stage:"runnerDeadline",limitSeconds:60};
  for (const repeated of [false,true]) {
    const mixed={attempts:[plain,deadline],reason:"inconsistentRuns"};
    const summary=await publish({...plan,comparison:{status:"inconclusive"},
      original:{...plan.original,...mixed},
      alternative:{...plan.alternative,...(repeated?{attempts:[deadline,deadline],reason:"runnerDeadline"}:mixed)}});
    const action=(await next()).actions.find(x=>x.source==="rust");
    assert.equal(action.suggestion.includes("host deadline"),repeated);
    assert.equal(summary.original.runnerDeadline,undefined);
    assert.deepEqual(summary.alternative.runnerDeadline,repeated?{phase:"original",limitSeconds:60}:undefined);
    if (repeated) assert.match(action.suggestion,/Alternative image.*60-second host deadline/);
  }
  const different={...compare(false,false),comparison:{status:"differentSuite"}};
  await publish(different);
  const action=(await next()).actions.find(x=>x.source==="rust");
  assert.equal(action.reason,"differentSuite");
  assert.equal(action.line,undefined);
  const saved=JSON.parse(readFileSync(file));
  for (const change of [r=>r.alternative.snapshotId="d".repeat(64),r=>r.original.image=other,
    r=>r.comparison={status:"matched",newlyReached:[2],newlySkipped:[],stillSkipped:[]},
    r=>r.alternative.returnProbe.lines=[4],r=>r.original.attempts.pop(),r=>r.verifiedPatch=true]){
    const invalid=structuredClone(saved);
    change(invalid.report);
    write(file,invalid);
    assert((await inbox()).warnings.includes("rust-unavailable"));
    assert.equal((await next()).rust,undefined);
    assert.equal((await publish(invalid.report)).stage,"evidence");
  }
  const readPlan=(await rustCall(client)).structuredContent;
  assert.equal(readPlan.reason,"notRun");
  assert.equal(readPlan.canRecheck,false);
  writeFileSync(join(f.root,"README.md"),"updated docs");
  f.git("add","README.md");
  f.git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","docs");
  const head=f.git("rev-parse","HEAD");
  f.save({...f.data,head});
  write(join(dir,"agents/shop.json"),{...f.data,head});
  write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head,verdict:"review"}]});
  const followPlan=JSON.parse(execFileSync(binary,["rust-test",f.root,"--head",head,"--standalone","guards.rs",
    "--probe-returns","guards.rs","--plan","--sandbox-image",f.plan.image,"--compare-image",other]));
  const report={...compare(true,false),original:trial(followPlan.original,true),alternative:trial(followPlan.alternative,false)};
  const options=[...both,"--rust-follow-inputs"];
  const publishMoved=async (patch={})=>check(async input=>{
    assert.equal(input.head,head);
    assert.equal(input.base,f.head);
    return {code:2,report,followPlan,...patch};
  },options);
  assert.equal((await check(assert.fail)).stage,"approval-required");
  assert((await next()).warnings.includes("rust-approval-required"));
  for (const patch of [{followPlan:plan},{report:compare(true,false)},{followPlan:undefined},
    {followPlan:{...followPlan,alternative:{...followPlan.alternative,image:"sha256:"+"c".repeat(64)}}}])
    assert.equal((await publishMoved(patch)).stage,"evidence");
  assert.equal((await publishMoved()).approvedHead,f.head);
  const moved=(await inbox()).rust;
  assert.equal(moved.approvedHead,f.head);
  assert.equal(moved.original.headCommit,head);
  assert.equal(moved.alternative.snapshotId,followPlan.alternative.snapshotId);
  assert.equal((await next()).rustApprovedHead,f.head);
  assert.equal((await rustCall(client)).structuredContent.headCommit,f.head);
  const receipt=JSON.parse(readFileSync(file));
  for (const approvedHead of [undefined,head,"f".repeat(40)]) {
    write(file,{...receipt,approvedHead});
    assert.equal((await inbox()).rust,undefined);
  }
  const changed=await check(async()=>{f.approve(f.plan);return {code:2,report,followPlan};},options);
  assert.equal(changed.stage,"evidence");
  assert((await inbox()).warnings.includes("rust-unavailable"));
});
