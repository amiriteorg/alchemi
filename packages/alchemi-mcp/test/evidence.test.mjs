import test from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {writeFileSync,symlinkSync} from "node:fs";
import {join,dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {setup,sha} from "./selected-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const encode=r=>JSON.stringify(r)+"\n";
const key="alchemi_test_evidence";

function project(t) {
  const f=setup(t),home=dirname(f.root);
  const pin=(name,report)=>{
    const file=join(home,name),bytes=encode(report);
    writeFileSync(file,bytes);
    return ["--test-evidence",sha(bytes)+"="+file];
  };
  const clean={suiteId:sha("other"),collected:2,failed:0,skipped:0};
  const pass={...f.report,selectionId:sha("selection"),pythonPaths:["tests"],generatedHelpers:true,
    status:"passed",tests:[{test:"tests/test_other.py",status:"passed",first:clean,second:clean,
      diagnostics:{state:"repeated",failures:{},next:["PRIVATE_"]}}]};
  const open=async (...args)=>{
    const client=new Client({name:"operator",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",
      args:[server,"--root",f.root,...args]}));
    const read=async(name=key)=>{
      const result=await client.callTool({name,arguments:{}});
      assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
      assert.ok(!JSON.stringify(result).includes(home));
      return result;
    };
    return {read,client};
  };
  return {...f,home,pin,pass,open};
}

test("read distinct reports at one local commit without approving execution",async t=>{
  const f=project(t);
  const {client,read}=await f.open(...f.pin("first",f.report),...f.pin("second=report",f.pass));
  const names=(await client.listTools()).tools.map(x=>x.name);
  assert.ok(names.includes(key));
  assert.ok(!names.includes("alchemi_recheck_tests") && !names.includes("alchemi_test_results"));
  const r=(await read()).structuredContent;
  assert.equal(r.headCommit,f.headCommit);
  assert.equal(r.verifiedPatch,false);
  assert.equal(r.status,"failed");
  assert.deepEqual([r.observedFiles,r.collected,r.passed,r.failed,r.skipped],[2,3,2,1,0]);
  assert.equal(r.reports[1].generatedHelpers,true);
  assert.equal(r.reports[0].reportSha256,sha(encode(f.report)));
  assert.match(r.reports[0].files[0].next[0],/expected/);
  writeFileSync(join(f.home,"first"),encode(f.pass));
  assert.equal((await read()).isError,true);
});

test("incomplete observations do not inflate totals or hide repeated failures",async t=>{
  const f=project(t);
  const incomplete={...f.pass,status:"unverified",tests:[{...f.pass.tests[0],status:"unverified",
    second:null,diagnostics:{state:"incomplete",failures:{},next:[]}}]};
  const {read}=await f.open(...f.pin("a",incomplete),...f.pin("b",f.report));
  const r=(await read()).structuredContent;
  assert.deepEqual([r.status,r.observedFiles,r.collected,r.failed],["unverified",1,1,1]);
});

test("reject overlapping, mixed, uncommitted and ambiguous evidence as a unit",async t=>{
  const f=project(t);
  const first=f.pin("first",f.report);
  symlinkSync(join(f.home,"first"),join(f.home,"link"));
  const other=f.commit(5);
  for (const patch of [{headCommit:other},{snapshotId:sha("wrong")},{selectionId:f.report.selectionId},
    {tests:[{...f.pass.tests[0],test:f.report.tests[0].test}]},
    {tests:[{...f.pass.tests[0],test:"tests/test_missing.py"}]},{status:"failed"}]) {
    const {read}=await f.open(...first,...f.pin("bad",{...f.pass,...patch}));
    assert.equal((await read()).isError,true);
  }
  for(const name of ["link","project/in-tree"]) {
    if(name!=="link") f.pin(name,f.report);
    const {read}=await f.open("--test-evidence",sha(encode(f.report))+"="+join(f.home,name));
    assert.equal((await read()).isError,true);
  }
});

test("new evidence never replaces a scheduled failure, even for the same suite",async t=>{
  const f=project(t),s=schedule(f);
  await s.check(async()=>({code:1,report:f.report,changedTests:[]}));
  const fixed={...f.pass.tests[0].first,suiteId:f.report.tests[0].first.suiteId,collected:1};
  const alt={...f.pass,tests:[{...f.pass.tests[0],test:f.report.tests[0].test,first:fixed,second:fixed}]};
  const {call}=await f.connect(f.report,[...s.flags,...f.pin("operator",alt)]);
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  const r=await inbox();
  assert.equal(r.selected.behavior,"failed");
  assert.equal(r.operatorTests.status,"passed");
  assert.deepEqual(r.operatorTests.reports[0].files[0].differentSettings,["pythonPaths","generatedHelpers"]);
  assert.equal((await call(key)).structuredContent.reports[0].files[0].differentSettings,undefined);
  assert.equal(r.behavior,"unverified");
  const next=(await call("alchemi_next")).structuredContent;
  assert.equal(next.operatorTests.passed,1);
  assert.equal(next.selected,"failed");
  const action=next.actions.find(a=>a.source==="operator" && a.reason==="different-results");
  assert.match(action.suggestion,/generatedHelpers/);
  assert.ok(next.actions.some(a=>a.reason==="assertion"));
  writeFileSync(join(f.home,"operator"),"changed");
  const changed=await inbox();
  assert.ok(changed.warnings.includes("operator-tests-unavailable"));
  assert.equal(changed.selected.behavior,"failed");
  assert.equal(changed.operatorTests,undefined);
});

test("agent sees failure locations and skips only for the fresh matching brief",async t=>{
  const f=project(t),s=schedule(f);
  const first={...f.report.tests[0].first,collected:3,skipped:1,failureId:sha("one")};
  const report={...f.report,status:"unverified",failureLines:true,tests:[{...f.report.tests[0],
    first,second:first,status:"unverified",diagnostics:{...f.report.tests[0].diagnostics,
      lines:[{line:7,kind:"assertion",count:1}]}}]};
  const {read}=await f.open(...s.flags.slice(0,4),...f.pin("op",report));
  const next=async()=> (await read("alchemi_next")).structuredContent;
  const initial=await next();
  assert.equal(initial.operatorTests.status,"unverified");
  assert.ok(initial.actions.some(a=>a.source==="operator" && a.line===7 && a.reason==="assertion"));
  assert.ok(initial.actions.some(a=>a.source==="operator" && a.reason==="skipped"));
  for (const patch of [{generatedAt:"2020-01-01T00:00:00.000Z"},{head:f.commit(4)}]) {
    s.write(s.inbox,{...s.data,...patch});
    const result=await next();
    assert.equal(result.operatorTests,undefined);
    assert.ok(result.warnings.length);
    assert.ok(!result.actions.some(a=>a.source==="operator"));
  }
});

test("startup rejects missing pins, relative paths and unbounded report lists",()=>{
  for(const pins of [["/report"],[sha("bad")+"=relative"],Array.from({length:17},(_,i)=>sha(String(i))+"=/r"+i)]){
    const r=spawnSync(process.execPath,[server,"--root","/project",...pins.flatMap(p=>["--test-evidence",p])],{encoding:"utf8"});
    assert.equal(r.status,2);
    assert.match(r.stderr,/--test-evidence/);
  }
});

test("different collections are flagged before comparing failure counts",async t=>{
  const f=project(t),s=schedule(f);
  await s.check(async()=>({code:1,report:f.report,changedTests:[]}));
  const alt={...f.pass,tests:[{...f.pass.tests[0],test:f.report.tests[0].test}]};
  const {call}=await f.connect(f.report,[...s.flags,...f.pin("other",alt)]);
  const {actions}= (await call("alchemi_next")).structuredContent;
  assert.ok(actions.some(a=>a.reason==="different-collection"));
  assert.ok(!actions.some(a=>a.reason==="different-results"));
});

test("evidence never expands an independently configured recheck",async t=>{
  const f=project(t);
  const {call}=await f.connect(f.report,[...f.pin("other",f.pass),
    "--test-image",f.report.image,"--test-docker-socket","/unused.sock"]);
  const evidence=(await call(key)).structuredContent;
  const blocked=await call("alchemi_recheck_tests",{
    reportSha256:evidence.reports[0].reportSha256,candidate:f.headCommit,
  });
  assert.equal(blocked.isError,true);
  assert.match(blocked.content[0].text,/Unknown report/);
  const original=(await call("alchemi_test_results")).structuredContent;
  assert.equal(original.candidate,f.headCommit);
  assert.equal(original.status,"failed");
});

test("reject a combined selection larger than the per-request budget before planning",async t=>{
  const {evidencePins,readEvidence}=await import("../dist/evidence.js");
  const f=project(t);
  const reports=[f.pin("many",{...f.report,tests:Array.from({length:64},(_,i)=>
    ({...f.report.tests[0],test:"tests/test_"+i+".py"}))}),f.pin("extra",f.pass)];
  let planned=false;
  await assert.rejects(readEvidence(f.root,evidencePins(reports.map(p=>p[1])),async()=>{
    planned=true;
    return f.snapshotId;
  }),/Incompatible/);
  assert.equal(planned,false);
});
