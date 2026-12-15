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
  assert(!(await disabled.client.listTools()).tools.some(t=>t.name===tool));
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
