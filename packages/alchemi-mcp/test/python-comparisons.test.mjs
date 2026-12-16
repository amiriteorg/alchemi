import {addedTest} from "./regression-fixture.mjs";
import test from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {writeFileSync,symlinkSync} from "node:fs";
import {join,dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {setup,sha,file} from "./selected-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";
import {readPythonComparisons} from "../dist/python-comparisons.js";
import {fingerprint} from "../dist/fingerprint.js";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const tool="alchemi_python_comparisons";
const row=(passed=0,failed=0,skipped=0)=>({passed,failed,skipped});
const events=e=>[e,e];
function fixture(t) {
  const f=setup(t),home=dirname(f.root);
  const {headCommit,snapshotId,report}=f;
  const trial=report.tests[0].first;
  const clean={suiteId:trial.suiteId,collected:1,failed:0,skipped:0};
  const pass={test:file,first:clean,second:clean,status:"passed",
    diagnostics:{state:"repeated",failures:{},next:["PRIVATE_untrusted"],lines:[]}};
  const failed={...report.tests[0],diagnostics:{...report.tests[0].diagnostics,
    lines:[{line:7,count:1,kind:"assertion"}]}};
  const common={version:1,headCommit,snapshotId,framework:"unittest",minTests:1,backend:"docker",
    pythonRoot:null,pythonPaths:["tests","PRIVATE_helpers"],fixtures:{"PRIVATE_data.txt":sha("fixture")},
    packageFiles:{},imageTools:{},shellSources:{},diagnoseInputs:false,pytestAsyncio:false,
    failureLines:true,verifiedPatch:false};
  const before={image:report.image,selectionId:sha("base"),status:"failed"};
  const after={image:report.image,selectionId:sha("large"),status:"passed"};
  const memory={...common,kind:"pythonMemoryComparison",status:"failed",before,after,
    comparisonId:fingerprint("python-memory-comparison/v1",headCommit,before.selectionId,after.selectionId),
    memory:{deadlineSeconds:120,before:{limitMiB:512,events:events("oomKill")},
      after:{limitMiB:2048,events:events("quiet")},assessment:"passedWithMoreMemory"},
    files:[{test:file,before:failed,after:pass,transitions:{fromPassed:row(),fromFailed:row(1),fromSkipped:row()}}]};
  const skip={...clean,skipped:1};
  const image={...common,kind:"pythonImageComparison",status:"unverified",extendedImageCheck:false,
    before:{...before,status:"unverified"},after:{...after,image:"sha256:"+sha("other")},
    comparisonId:fingerprint("python-image-comparison/v1",headCommit,before.selectionId,after.selectionId),
    files:[{test:file,before:{...pass,status:"unverified",first:skip,second:skip},after:pass,
      transitions:{fromPassed:row(),fromFailed:row(),fromSkipped:row(1)}}]};
  function pin(name,data) {
    const file=join(home,name),bytes=typeof data==="string"?data:JSON.stringify(data)+"\n";
    writeFileSync(file,bytes);
    return {file,digest:sha(bytes)};
  }
  const flags=({file,digest})=>["--python-comparison",digest+"="+file];
  async function open(...args) {
    const client=new Client({name:"local",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",
      args:[server,"--root",f.root,...args]}));
    async function read(name=tool,inputs={}) {
      const result=await client.callTool({name,arguments:inputs});
      assert(!JSON.stringify(result).includes("PRIVATE_"));
      assert(!JSON.stringify(result).includes(home));
      return result;
    }
    return {client,read};
  }
  return {...f,memory,image,pin,flags,open};
}

test("historical comparisons are read-only and revalidated every time",async t=>{
  const f=fixture(t);
  const disabled=await f.open();
  assert(!(await disabled.client.listTools()).tools.some(t=>t.name===tool || t.name===actionTool));
  const pin=f.pin("memory=data",f.memory);
  const {client,read}=await f.open(...f.flags(pin),...f.flags(f.pin("image",f.image)));
  const tools=(await client.listTools()).tools;
  assert.equal(tools.find(t=>t.name===tool).annotations.readOnlyHint,true);
  assert(!tools.some(t=>["alchemi_recheck_tests","alchemi_test_results"].includes(t.name)));
  writeFileSync(join(f.root,file),"raise Exception('PRIVATE_dirty')");
  const r=(await read()).structuredContent;
  assert.equal(r.headCommit,f.headCommit);
  assert.equal(r.verifiedPatch,false);
  const [a,b]=r.reports;
  assert.equal(a.reportSha256,pin.digest);
  assert.equal(a.status,"failed");
  assert.equal(a.files[0].before.lines[0].line,7);
  assert.equal(a.files[0].advice.reason,"memory-recovery");
  assert.equal(b.files[0].advice.reason,"new-coverage");
  assert.equal(b.status,"unverified");
  assert.equal((await read(tool,{file:"other"})).isError,true);
  writeFileSync(pin.file,"{}");
  assert.equal((await read()).isError,true);
});

test("pytest ranges bind the full collection and limit agent guidance to selected lines",async t=>{
  const f=fixture(t);
  const scope={firstLine:2,lastLine:8,fullSuiteId:sha("full")};
  const r={...f.image,framework:"pytest",extendedImageCheck:true,pytestRange:scope};
  r.comparisonId=fingerprint("python-image-comparison/v1",r.headCommit,r.before.selectionId,
    r.after.selectionId,"pytest-range/v1/"+scope.fullSuiteId+"/2-8");
  const {client,read}=await f.open(...f.flags(f.pin("range",r)));
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const [report]=(await read()).structuredContent.reports;
  assert.deepEqual(report.pytestRange,scope);
  assert.equal(report.status,"unverified");
  const advice=report.files[0].advice;
  assert.equal(advice.reason,"new-coverage");
  assert.match(advice.suggestion,/lines 2–8 only/);
  assert.match(advice.verify,/whole file/);
  for (const change of [
    x=>delete x.pytestRange,x=>x.pytestRange.firstLine=1,x=>x.pytestRange.lastLine=1,
    x=>x.pytestRange.fullSuiteId=sha("changed"),x=>x.extendedImageCheck=false,
    x=>x.framework="unittest",x=>x.pythonPaths=null,x=>x.comparisonId=f.image.comparisonId,
  ]) {
    const invalid=structuredClone(r);
    change(invalid);
    await assert.rejects(readPythonComparisons(f.root,[f.pin("bad",invalid)],async()=>f.snapshotId));
  }
});

test("memory advice preserves pytest scope, measured events and the original failure",async t=>{
  const f=fixture(t);
  const scope={firstLine:4,lastLine:9,fullSuiteId:sha("full")};
  const r={...f.memory,framework:"pytest",pytestRange:scope};
  r.comparisonId=fingerprint("python-memory-comparison/v1",r.headCommit,r.before.selectionId,
    r.after.selectionId,"pytest-range/v1/"+scope.fullSuiteId+"/4-9");
  const {client,read}=await f.open(...f.flags(f.pin("memory-range",r)));
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const [report]=(await read()).structuredContent.reports;
  assert.deepEqual(report.pytestRange,scope);
  assert.deepEqual(report.memory,r.memory);
  assert.equal(report.status,"failed");
  const advice=report.files[0].advice;
  assert.equal(advice.reason,"memory-recovery");
  assert.match(advice.suggestion,/lines 4–9 only/);
  assert.match(advice.suggestion,/2048 MiB/);
  assert.match(advice.verify,/whole file/);
  for (const change of [
    x=>delete x.pytestRange,x=>x.pytestRange.firstLine=5,x=>x.pytestRange.lastLine=10,
    x=>x.pytestRange.fullSuiteId=sha("changed"),x=>x.extendedImageCheck=true,
    x=>x.framework="unittest",x=>x.memory.before.events[0]="quiet",x=>x.comparisonId=f.memory.comparisonId,
  ]) {
    const invalid=structuredClone(r);
    change(invalid);
    await assert.rejects(readPythonComparisons(f.root,[f.pin("bad",invalid)],async()=>f.snapshotId));
  }
});

test("quiet counters with missing results suggest isolation only for a full pytest collection",async t=>{
  const f=fixture(t),r=f.memory,entry=r.files[0];
  r.framework="pytest";
  r.status=r.after.status="unverified";
  r.memory.assessment="inconclusive";
  entry.before.first.collected=entry.before.second.collected=2;
  entry.before.first.failureId=entry.before.second.failureId=sha("one failure");
  entry.after={test:file,first:null,second:null,status:"unverified",
    diagnostics:{state:"incomplete",failures:{},next:[]}};
  entry.transitions=null;
  const advice=async()=> (await readPythonComparisons(f.root,[f.pin("incomplete",r)],async()=>f.snapshotId))
    .reports[0].files[0].advice;
  const a=await advice();
  assert.equal(a.reason,"memory-pressure");
  assert.match(a.suggestion,/incomplete test evidence/);
  assert.match(a.suggestion,/--pytest-suite-id/);
  r.framework="unittest";
  assert.doesNotMatch((await advice()).suggestion,/--pytest/);
});

test("inbox actions group overlapping controls, keep scheduled results and drop stale reports",async t=>{
  const f=fixture(t),s=schedule(f);
  await s.check(async()=>({code:1,report:f.report,changedTests:[]}));
  const pin=f.pin("memory",f.memory);
  const {call}=await f.connect(f.report,[...s.flags,...f.flags(f.pin("image",f.image)),...f.flags(pin)]);
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  const actions=async()=> (await call("alchemi_next")).structuredContent.actions.filter(a=>a.source==="python-comparison");
  const r=await inbox();
  assert.equal(r.selected.behavior,"failed");
  assert.equal(r.behavior,"unverified");
  assert.equal(r.pythonComparisons.reports.length,2);
  const tasks=await actions();
  assert.equal(tasks.length,1);
  assert.equal(tasks[0].reason,"memory-recovery");
  assert.deepEqual(tasks[0].comparisonIds,[f.memory.comparisonId,f.image.comparisonId]);
  s.write(s.inbox,{...s.data,generatedAt:"2020-01-01T00:00:00.000Z"});
  assert.equal((await inbox()).pythonComparisons,undefined);
  assert.deepEqual(await actions(),[]);
  assert.equal((await call(tool)).structuredContent.reports.length,2);
  s.write(s.inbox,s.data);
  writeFileSync(pin.file,"{}");
  const invalid=await inbox();
  assert(invalid.warnings.includes("python-comparisons-unavailable"));
  assert.equal(invalid.pythonComparisons,undefined);
  assert.equal(invalid.selected.behavior,"failed");
  assert.deepEqual(await actions(),[]);
});

test("reject contradictory verdicts, transitions and cgroup observations before planning",async t=>{
  const f=fixture(t);
  const reject=async data=>{
    let called=false;
    await assert.rejects(readPythonComparisons(f.root,[f.pin("bad",data)],async()=>{called=true;return f.snapshotId;}));
    assert(!called);
  };
  for (const change of [
    r=>r.status="passed", r=>r.verifiedPatch=true, r=>r.before.status="unverified",
    r=>r.memory.before.events[1]="quiet",r=>r.memory.after.events=events("oomKill"),
    r=>r.memory.after.limitMiB=8192,r=>r.memory.deadlineSeconds=600,r=>r.after.image="sha256:"+sha("different"),
    r=>r.files[0].transitions.fromFailed=row(0,1),r=>r.files[0].transitions.fromSkipped=row(1),
    r=>r.files[0].after.test="test_other.py",r=>r.files[0].before.diagnostics.lines[0].count=3,
    r=>r.files[0].before.first.failureId=sha("wrong"),r=>r.files[0].after.second=null,
    r=>r.files[0].after.first.suiteId=sha("other"),r=>r.files[0].before.diagnostics.message="PRIVATE_",
    r=>r.memory.assessment="inconclusive",r=>r.pythonPaths=["other"],r=>r.comparisonId=sha("other"),
  ]) {
    const r=structuredClone(f.memory);
    change(r);
    await reject(r);
  }
  await reject({...f.image,after:{...f.image.after,image:f.image.before.image}});
  await reject({...f.image,files:[f.image.files[0],f.image.files[0]]});
  await reject({...f.image,kind:"pythonMemoryComparison"});
  await reject('{"version":1,'+JSON.stringify(f.memory).slice(1)+"\n");
});

test("equal failure counts distinguish persistent cases from exchanged failures",async t=>{
  const f=fixture(t),r=f.image,entry=r.files[0];
  const trial={...f.memory.files[0].before.first,collected:2,failureId:sha("original failure")};
  entry.before={...f.memory.files[0].before,first:trial,second:trial};
  entry.after=structuredClone(entry.before);
  r.before.status=r.after.status=r.status="failed";
  entry.transitions={fromPassed:row(1),fromFailed:row(0,1),fromSkipped:row()};
  const read=()=>readPythonComparisons(f.root,[f.pin("controls",r)],async()=>f.snapshotId);
  const advice=async()=> (await read()).reports[0].files[0].advice;
  assert.equal((await advice()).reason,"persistent-failures");
  entry.after.diagnostics.lines[0].line=10;
  assert.equal((await advice()).reason,"failure-location-changed");
  entry.after.diagnostics.lines=[];
  assert.equal((await advice()).reason,"persistent-failures");
  entry.after.diagnostics.lines=[{line:10,count:1,kind:"assertion"}];
  entry.transitions={fromPassed:row(0,1),fromFailed:row(1),fromSkipped:row()};
  await assert.rejects(read(),/transition counts/);
  entry.after.first.failureId=entry.after.second.failureId=sha("exchanged");
  assert.equal((await advice()).reason,"new-failures");
  entry.transitions={fromPassed:row(1),fromFailed:row(0,1),fromSkipped:row()};
  await assert.rejects(read(),/transition counts/);
});

test("reject duplicate reports, wrong scope, invalid paths and missing local snapshots",async t=>{
  const f=fixture(t),p=f.pin("memory",f.memory),plan=async()=>f.snapshotId;
  await assert.rejects(readPythonComparisons(f.root,[p,p],plan));
  await assert.rejects(readPythonComparisons(f.root,[p],plan,sha("other")));
  const link=p.file+".link";
  symlinkSync(p.file,link);
  for (const invalid of [{...p,file:link},f.pin("project/report",f.image),
      f.pin("wrong",{...f.image,snapshotId:sha("wrong")})]) {
    const {read}=await f.open(...f.flags(p),...f.flags(invalid));
    assert.equal((await read()).isError,true);
  }
  const bad={...f.memory,snapshotId:sha("wrong")};
  const {read}=await f.open(...f.flags(f.pin("wrong",bad)));
  assert.equal((await read()).isError,true);
});

test("allow incomplete evidence only as unverified, without claiming recovery",async t=>{
  const f=fixture(t),r=f.memory;
  r.memory.before.events=["partial","quiet"];
  r.memory.assessment="inconclusive";
  r.status="unverified";
  const {read}=await f.open(...f.flags(f.pin("incomplete",r)));
  const result=(await read()).structuredContent.reports[0];
  assert.equal(result.status,"unverified");
  assert.equal(result.files[0].advice.reason,"incomparable");
});

test("startup rejects agent-selectable paths and excessive pins",()=>{
  for(const pins of [["/report"],[sha("bad")+"=relative"],Array.from({length:17},(_,i)=>sha(String(i))+"=/r"+i)]) {
    const r=spawnSync(process.execPath,[server,"--root","/project",...pins.flatMap(p=>["--python-comparison",p])],{encoding:"utf8"});
    assert.equal(r.status,2);
    assert.match(r.stderr,/--python-comparison/);
  }
});

test("pin new test evidence to both commits and preserve incomplete attempts",async t=>{
  const f=fixture(t),r=addedTest(f);
  assert.equal(r.status,"unverified");
  const pin=f.pin("incomplete",r);
  const {client,read}=await f.open(...f.flags(pin));
  const result=(await read()).structuredContent;
  assert.equal(result.verifiedPatch,false);
  const report=result.reports[0];
  assert.equal(report.baseCommit,f.headCommit);
  assert.equal(report.inputsMatch,true);
  assert.equal(report.files[0].before.trial,null);
  assert.equal(report.files[0].advice.reason,"incomparable");
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  for (const change of [
    {baselineWithTestsId:sha("stale")},{image:"sha256:"+sha("different")},
    {pythonPaths:null},{minTests:10},{baseCommit:r.headCommit},
  ]) {
    const bad=f.pin("bad",{...r,...change});
    const {read}=await f.open(...f.flags(bad));
    assert.equal((await read()).isError,true);
  }
  writeFileSync(pin.file,"{}");
  assert.equal((await read()).isError,true);
});

test("validate regression outcomes and private locations before recommending a fix",async t=>{
  const f=fixture(t),r=addedTest(f),row=r.files[0];
  // Synthetic outcomes on real pinned selections. Live checks run in python.mjs.
  const failed={...f.memory.files[0].before,test:row.test};
  failed.diagnostics={...failed.diagnostics,lines:[{line:5,count:1,kind:"assertion"}]};
  const pass={...f.memory.files[0].after,test:row.test};
  Object.assign(row,{baseline:failed,candidate:pass,outcome:"distinguished",
    changes:{nowPassing:1,nowFailing:0,stillFailing:0}});
  r.status="passed";
  const pin=f.pin("new",r);
  const s=schedule(f,f.report,r.headCommit);
  const {read}=await f.open(...f.flags(pin),"--inbox",s.inbox,"--inbox-repo","sample/shop");
  const inbox=(await read("alchemi_inbox")).structuredContent;
  assert.equal(inbox.behavior,"unverified");
  assert.equal(inbox.pythonComparisons.reports[0].before.status,"failed");
  assert.equal(inbox.pythonComparisons.reports[0].after.status,"passed");
  const next=async()=> (await read("alchemi_next")).structuredContent.actions.find(a=>a.source==="python-comparison");
  const task=await next();
  assert.equal(task.reason,"regression-detected");
  assert.equal(task.file,row.test);
  assert.equal(task.line,5);
  assert.equal(task.lineCases,1);
  assert.equal(task.side,"head");
  assert.deepEqual(task.comparisonIds,[r.comparisonId]);
  s.write(s.inbox,{...s.data,head:r.baseCommit});
  assert.equal(await next(),undefined);
  assert((await read("alchemi_inbox")).structuredContent.warnings.includes("python-comparisons-unavailable"));

  for (const mutate of [
    x=>x.status="failed", x=>x.comparisonId=sha("wrong"),x=>x.verifiedPatch=true,
    x=>x.files[0].changes.nowPassing=2,x=>x.files[0].changes=null,
    x=>x.files[0].outcome="noFailure",x=>x.files[0].baseline.diagnostics.lines=[],
    x=>x.files[0].candidate.second=null,x=>x.files[0].baseline.diagnostics.lines[0].line=999,
    x=>x.files[0].candidate.first.suiteId=sha("other"),x=>x.files[0].test="test_other.py",
  ]) {
    const bad=structuredClone(r);
    mutate(bad);
    const {read}=await f.open(...f.flags(f.pin("bad",bad)));
    assert.equal((await read()).isError,true);
  }
  for(const [baseline,candidate,outcome,status,changes,reason] of [
    [pass,pass,"noFailure","failed",{nowPassing:0,nowFailing:0,stillFailing:0},"missed-regression"],
    [failed,failed,"candidateFailed","failed",{nowPassing:0,nowFailing:0,stillFailing:1},"candidate-failed"],
    [{...failed,diagnostics:{...failed.diagnostics,lines:[]}},pass,"unconfirmedFailure","unverified",null,"unconfirmed-failure"],
  ]) {
    const data={...r,status,files:[{...row,baseline,candidate,outcome,changes}]};
    const {read}=await f.open(...f.flags(f.pin("control",data)));
    const result=(await read()).structuredContent.reports[0];
    assert.equal(result.status,status);
    assert.equal(result.files[0].advice.reason,reason);
  }
});

test("paired helper evidence stays read-only and preserves the restricted failure",async t=>{
  const f=fixture(t),s=schedule(f);
  const {memory,...base}=f.memory;
  const r={...base,kind:"pythonHelperComparison",helpers:{before:"noexec",after:"exec",deadlineSeconds:60},
    comparisonId:fingerprint("python-helper-comparison/v1",f.headCommit,base.before.selectionId,base.after.selectionId)};
  const flags=f.flags(f.pin("helpers",r));
  const {client,read}=await f.open(...flags);
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const summary=(await read()).structuredContent;
  assert.equal(summary.verifiedPatch,false);
  const [report]=summary.reports;
  assert.deepEqual(report.helpers,r.helpers);
  assert.equal(report.status,"failed");
  assert.equal(report.before.status,"failed");
  assert.equal(report.after.status,"passed");
  assert.equal(report.files[0].advice.reason,"helper-recovery");
  assert.equal(report.files[0].advice.line,7);
  assert.equal((await read(tool,{generatedHelpers:true})).isError,true);
  await s.check(async()=>({code:1,report:f.report,changedTests:[]}));
  const {call}=await f.connect(f.report,[...s.flags,...flags]);
  const next=(await call("alchemi_next")).structuredContent;
  const action=next.actions.find(a=>a.source==="python-comparison");
  assert.equal(action.reason,"helper-recovery");
  assert.equal(action.cases,1);
  assert.equal(action.line,7);
  assert.deepEqual(action.comparisonIds,[r.comparisonId]);
  for (const change of [
    x=>x.helpers.before="exec",x=>x.helpers.after="noexec",x=>x.helpers.deadlineSeconds=120,
    x=>x.after.image=f.image.after.image,x=>x.pythonPaths=null,x=>x.memory=memory,
    x=>x.comparisonId=f.memory.comparisonId,x=>x.status="passed",x=>x.files.push(x.files[0]),
  ]) {
    const invalid=structuredClone(r);
    change(invalid);
    await assert.rejects(readPythonComparisons(f.root,[f.pin("bad",invalid)],async()=>f.snapshotId));
  }
  r.files[0].transitions=null;
  r.status="unverified";
  const incomplete=await readPythonComparisons(f.root,[f.pin("incomplete",r)],async()=>f.snapshotId);
  assert.equal(incomplete.reports[0].files[0].advice.reason,"incomparable");
});

const actionTool="alchemi_python_actions";
function ranged(report,firstLine,fullSuiteId=sha("full")) {
  const r=structuredClone(report),lastLine=firstLine+6;
  r.framework="pytest";
  if (r.kind==="pythonImageComparison") r.extendedImageCheck=true;
  r.pytestRange={firstLine,lastLine,fullSuiteId};
  const domain=r.kind==="pythonImageComparison"?"python-image-comparison/v1":"python-memory-comparison/v1";
  r.comparisonId=fingerprint(domain,r.headCommit,r.before.selectionId,r.after.selectionId,
    "pytest-range/v1/"+fullSuiteId+"/"+firstLine+"-"+lastLine);
  return r;
}

test("Python actions keep independent scopes, shifted failures and the original gate",async t=>{
  const f=fixture(t),s=schedule(f);
  const moved=ranged(f.image,11),entry=moved.files[0];
  moved.before.status=moved.after.status=moved.status="failed";
  entry.before=structuredClone(f.memory.files[0].before);
  entry.after=structuredClone(entry.before);
  entry.after.diagnostics.lines[0].line=13;
  entry.transitions={fromPassed:row(),fromFailed:row(0,1),fromSkipped:row()};
  const same=ranged(f.memory,11),other=ranged(f.memory,2),different=ranged(f.memory,2,sha("other"));
  const pins=[same,moved,other,different,f.memory].map((r,i)=>f.pin("compare"+i,r));
  const flags=pins.flatMap(f.flags);
  const {client,read}=await f.open(...flags);
  const tools=(await client.listTools()).tools;
  assert.equal(tools.find(t=>t.name===actionTool)?.annotations.readOnlyHint,true);
  assert(!tools.some(t=>t.name==="alchemi_recheck_tests" || t.name==="alchemi_next"));
  const page=(await read(actionTool)).structuredContent;
  assert.equal(page.headCommit,f.headCommit);
  assert.equal(page.snapshotId,f.snapshotId);
  assert.equal(page.verifiedPatch,false);
  assert.equal(page.actions.length,5);
  assert.equal(page.omittedActions,0);
  assert.equal(page.nextCursor,undefined);
  const task=page.actions.find(a=>a.reason==="failure-location-changed");
  assert.deepEqual(task.pytestRange,moved.pytestRange);
  assert.deepEqual(task.comparisonIds,[moved.comparisonId,same.comparisonId]);
  assert.equal(task.line,13);
  assert.equal(task.previousLine,7);
  assert.equal(task.cases,1);
  assert.match(task.verify,/whole file/);
  assert.deepEqual(page.actions.filter(a=>a.reason==="memory-recovery").map(a=>a.comparisonIds),
    [[same.comparisonId,moved.comparisonId],[other.comparisonId],[different.comparisonId],[f.memory.comparisonId]]);
  const r=(await read()).structuredContent.reports[1];
  assert.equal(r.status,"failed");
  assert.equal(r.files[0].advice.reason,task.reason);
  assert.equal((await read(actionTool,{file:"other"})).isError,true);
  await s.check(async()=>({code:1,report:f.report,changedTests:[]}));
  const {call}=await f.connect(f.report,[...s.flags,...flags.slice(0,4)]);
  const actions=(await call("alchemi_next")).structuredContent.actions;
  assert.deepEqual(actions.filter(a=>a.source==="python-comparison"),[page.actions[0],task]);
  writeFileSync(pins[1].file,"{}");
  assert.equal((await read(actionTool)).isError,true);
  entry.after.diagnostics.lines[0].line=7;
  const unchanged=await readPythonComparisons(f.root,[f.pin("unchanged",moved)],async()=>f.snapshotId);
  assert.equal(unchanged.reports[0].files[0].advice.reason,"persistent-failures");
});

test("Python action cursors bind the exact validated pins across pages",async t=>{
  const f=fixture(t);
  const pins=Array.from({length:6},(_,i)=>f.pin("control"+i,ranged(f.image,10*i+1)));
  const {read}=await f.open(...pins.flatMap(f.flags));
  const first=(await read(actionTool)).structuredContent;
  assert.equal(first.actions.length,5);
  assert.equal(first.omittedActions,1);
  const cursor=first.nextCursor;
  const last=(await read(actionTool,{cursor})).structuredContent;
  assert.equal(last.actions.length,1);
  assert.equal(last.actions[0].pytestRange.firstLine,51);
  assert.equal(last.nextCursor,undefined);
  assert.equal((await read(actionTool,{cursor:"10"+cursor.slice(1)})).isError,true);
  const equivalent=ranged(f.image,51);
  equivalent.files[0].after.diagnostics.next=["PRIVATE_alternate"];
  const changed=f.pin("changed",equivalent);
  const other=await f.open(...[...pins.slice(0,5),changed].flatMap(f.flags));
  assert.equal((await other.read(actionTool)).structuredContent.omittedActions,1);
  assert.equal((await other.read(actionTool,{cursor})).isError,true);
  writeFileSync(pins[0].file,"{}");
  assert.equal((await read(actionTool,{cursor})).isError,true);
});

test("partial locations cannot pair multiple failures or inflate repeated observations",async t=>{
  const f=fixture(t),r=ranged(f.image,1),entry=r.files[0];
  const failed=structuredClone(f.memory.files[0].before);
  for (const trial of [failed.first,failed.second]) trial.collected=trial.failed=2;
  failed.diagnostics.failures={assertion:2};
  entry.before=failed;
  entry.after=structuredClone(failed);
  entry.after.diagnostics.lines[0].line=5;
  r.before.status=r.after.status=r.status="failed";
  entry.transitions={fromPassed:row(),fromFailed:row(0,2),fromSkipped:row()};
  const second=structuredClone(r);
  second.after.image="sha256:"+sha("third");
  second.after.selectionId=sha("third selection");
  const repeat=ranged(second,1);
  const {read}=await f.open(...f.flags(f.pin("one",r)),...f.flags(f.pin("two",repeat)));
  const {actions}=(await read(actionTool)).structuredContent;
  assert.equal(actions.length,1);
  assert.equal(actions[0].reason,"persistent-failures");
  assert.equal(actions[0].cases,2);
  assert.equal(actions[0].previousLine,undefined);
  assert.deepEqual(actions[0].comparisonIds,[r.comparisonId,repeat.comparisonId]);
});

function timingReceipt(f) {
  const r=structuredClone(f.memory);
  delete r.memory;
  r.kind="pythonTimingComparison";
  r.before.status=r.status="unverified";
  r.timing={baselineSeconds:6,profileSeconds:120,generatedHelpers:false,
    lines:[{line:7,cases:1,ms:[7200,7201]}]};
  r.comparisonId=fingerprint("python-timing-comparison/v1",r.headCommit,r.before.selectionId,
    r.after.selectionId,"unittest-timing/v1/6/120");
  const file=r.files[0];
  file.before={test:file.test,first:null,second:null,status:"unverified",
    diagnostics:{state:"incomplete",failures:{},next:[]}};
  file.transitions=null;
  return r;
}

test("unittest timings guide investigation without explaining missing trials or changing the gate",async t=>{
  const f=fixture(t),r=timingReceipt(f);
  const {client,read}=await f.open(...f.flags(f.pin("timing",r)));
  assert(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const [report]=(await read()).structuredContent.reports;
  assert.equal(report.status,"unverified");
  assert.deepEqual(report.timing,r.timing);
  const [action]=(await read(actionTool)).structuredContent.actions;
  assert.equal(action.reason,"slow-tests");
  assert.equal(action.line,7);
  assert.match(action.suggestion,/7200 and 7201/);
  assert.match(action.suggestion,/cannot explain/);
  assert.deepEqual(action.comparisonIds,[r.comparisonId]);
  r.timing.lines[0].ms[1]=100;
  const one=await readPythonComparisons(f.root,[f.pin("quick",r)],async()=>f.snapshotId);
  assert.equal(one.reports[0].files[0].advice.reason,"incomparable");
});

test("reject timing receipts with inconsistent settings, collections or counters",async t=>{
  const f=fixture(t);
  for (const edit of [
    r=>r.status="passed",r=>r.framework="pytest",r=>r.timing.generatedHelpers=true,
    r=>r.timing.baselineSeconds=30,r=>r.timing.profileSeconds=121,r=>r.timing.lines=[],
    r=>r.timing.lines[0].ms=[2],r=>r.timing.lines[0].ms=[1,120001],
    r=>r.timing.lines[0].line=0,r=>r.timing.lines[0].cases=2,
    r=>r.timing.lines[0].name="PRIVATE_case",r=>r.comparisonId=f.memory.comparisonId,
    r=>r.after.image="sha256:"+sha("another"),
    r=>r.files[0].before.first={...r.files[0].after.first,suiteId:sha("other")},
    ...[[7,1],[6,1],[8,120000]].map(([line,ms])=>r=>{
      r.files[0].after.first.collected=r.files[0].after.second.collected=2;
      r.timing.lines.push({line,cases:1,ms:[0,ms]});
    }),
  ]) {
    const r=timingReceipt(f);
    edit(r);
    await assert.rejects(readPythonComparisons(f.root,[f.pin("invalid",r)],async()=>f.snapshotId));
  }
});
