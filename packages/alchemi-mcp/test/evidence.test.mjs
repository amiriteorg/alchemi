import test from "node:test";
import assert from "node:assert/strict";
import {spawnSync,execFileSync} from "node:child_process";
import {writeFileSync,symlinkSync} from "node:fs";
import {join,dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {binary,setup,sha} from "./selected-fixture.mjs";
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
    const read=async(name=key,inputs={})=>{
      const result=await client.callTool({name,arguments:inputs});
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
  const ranked=(await read("alchemi_test_actions")).structuredContent;
  assert.deepEqual([ranked.status,ranked.passed,ranked.failed,ranked.skipped],["unverified",1,1,1]);
  assert.deepEqual(ranked.actions.map(a=>[a.reason,a.line,a.cases]),[["assertion",7,1],["skipped",undefined,1]]);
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
  const comparisons=Array.from({length:17},(_,i)=>["--python-comparison",sha(String(i))+"=/r"+i]);
  const invalid=spawnSync(process.execPath,[server,"--root","/project",...comparisons.flat()],{encoding:"utf8"});
  assert.equal(invalid.status,2);
  assert.match(invalid.stderr,/16 --python-comparison/);
  for(const pins of [["/report"],[sha("bad")+"=relative"],Array.from({length:65},(_,i)=>sha(String(i))+"=/r"+i)]){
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

test("one read-only setup ranks all 64 reports and rechecks pins on each page",async t=>{
  const f=project(t);
  const files=Array.from({length:64},(_,i)=>"tests/test_file_"+i+".py");
  for(const name of files) writeFileSync(join(f.root,name),"def test_one(): pass\n");
  const headCommit=f.commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",headCommit,"--focus",files[0]]));
  const reports=files.map((test,i)=>{
    const r=i<6?f.report:f.pass;
    const file=i===63?{status:"unverified",first:null,second:null,
      diagnostics:{state:"incomplete",failures:{},next:["PRIVATE_"]}}:r.tests[0];
    return f.pin("run-"+i,{...r,headCommit,snapshotId,selectionId:sha(test),status:file.status,tests:[{...file,test}]});
  });
  const result=spawnSync(process.execPath,[join(dirname(server),"setup.js"),"--root",f.root,...reports.flat()],
    {encoding:"utf8",timeout:30000});
  assert.equal(result.status,0,result.stderr);
  const args=JSON.parse(result.stdout).mcpServers.alchemi.args.slice(3);
  assert.deepEqual(args,reports.flat());
  const {client,read}=await f.open(...args);
  const names=(await client.listTools()).tools.map(t=>t.name);
  assert.ok(names.includes("alchemi_test_actions") && !names.includes("alchemi_recheck_tests"));
  const summary=(await read()).structuredContent;
  assert.equal(summary.reports.length,64);
  const inv="alchemi_test_inventory";
  const firstFiles=(await read(inv)).structuredContent;
  assert.deepEqual([firstFiles.total,firstFiles.missing,firstFiles.incomplete,firstFiles.failed,
    firstFiles.passed,firstFiles.outsideInventory],[66,2,1,6,57,0]);
  assert.deepEqual(firstFiles.files.slice(5,9).map(f=>f.state),["failed","incomplete","missing","missing"]);
  assert.match(firstFiles.next,/failures first/);
  const {inventoryPage}=await import("../dist/test-inventory.js");
  const raw=JSON.parse(execFileSync(binary,["test-inventory",f.root,"--head",headCommit]));
  const firstScan=inventoryPage(raw,{},summary,"scan-one");
  assert.throws(()=>inventoryPage(raw,{cursor:firstScan.nextCursor},summary,"scan-two"));
  const paths=firstFiles.files.map(f=>f.test);
  let page=firstFiles;
  while (page.nextCursor) {
    page=(await read(inv,{cursor:page.nextCursor})).structuredContent;
    assert.equal(page.total,66);
    paths.push(...page.files.map(f=>f.test));
  }
  assert.equal(paths.length,66);
  assert.deepEqual(new Set(paths),new Set([...files,"tests/test_math.py","tests/test_other.py"]));
  assert.equal((await read(inv,{directory:"tests",cursor:firstFiles.nextCursor})).isError,true);
  const tool="alchemi_test_actions";
  const first=(await read(tool)).structuredContent;
  assert.deepEqual([first.status,first.reportFiles,first.observedFiles,first.collected,first.passed,first.failed,first.skipped],
    ["unverified",64,63,120,114,6,0]);
  assert.equal(first.actions[0].reason,"incomplete");
  assert.equal(first.actions[0].file,files[63]);
  assert.equal(first.actions[0].reportSha256,summary.reports[63].reportSha256);
  assert.equal(first.actions[1].reason,"assertion");
  assert.equal(first.verifiedPatch,false);
  assert.equal(first.omittedActions,2);
  const cursor=first.nextCursor;
  const last=(await read(tool,{cursor})).structuredContent;
  assert.deepEqual(last.actions.map(a=>a.file),files.slice(4,6));
  assert.equal(last.reportFiles,64);
  assert.equal(last.failed,6);
  assert.equal(last.nextCursor,undefined);
  assert.equal((await read(tool,{cursor:"10"+cursor.slice(1)})).isError,true);
  // Changing only the image of a passing file preserves the summary and actions.
  const changed=reports.slice();
  changed[22]=f.pin("alternate",{...f.pass,headCommit,snapshotId,selectionId:sha(files[22]),
    image:"sha256:"+sha("another image"),tests:[{...f.pass.tests[0],test:files[22]}]});
  const other=await f.open(...changed.flat());
  assert.equal((await other.read(inv,{cursor:firstFiles.nextCursor})).isError,true);
  const replacement=(await other.read(tool)).structuredContent;
  assert.deepEqual(replacement.actions,first.actions);
  assert.notEqual(replacement.nextCursor,cursor);
  assert.equal((await other.read(tool,{cursor})).isError,true);
  writeFileSync(join(f.home,"run-22"),"changed");
  assert.equal((await read(inv,{cursor:firstFiles.nextCursor})).isError,true);
  assert.equal((await read(tool,{cursor})).isError,true);
  assert.equal((await read()).isError,true);
});

test("a passing selection needs no follow-up and discloses no report content",async t=>{
  const f=project(t);
  const {read}=await f.open(...f.pin("pass",f.pass));
  const result=(await read("alchemi_test_actions")).structuredContent;
  assert.equal(result.status,"passed");
  assert.equal(result.passed,2);
  assert.deepEqual(result.actions,[]);
  assert.equal(result.nextCursor,undefined);
});

test("keep the original aggregate input budget even with more reports",async t=>{
  const {evidencePins,readEvidence}=await import("../dist/evidence.js");
  const f=project(t);
  const pythonPaths=Array.from({length:256},(_,i)=>"x".repeat(3900)+i);
  const pins=Array.from({length:17},(_,i)=>f.pin("big-"+i,{...f.pass,pythonPaths,
    selectionId:sha(String(i)),tests:[{...f.pass.tests[0],test:"tests/test_"+i+".py"}]})[1]);
  let planned=false;
  await assert.rejects(readEvidence(f.root,evidencePins(pins),async()=>{
    planned=true;
    return f.snapshotId;
  }),/budget/);
  assert.equal(planned,false);
});


test("inventory exposes omitted files even when every supplied run passed",async t=>{
  const f=project(t),tool="alchemi_test_inventory";
  const blank=await f.open();
  assert.ok(!(await blank.client.listTools()).tools.some(x=>x.name===tool));
  const {client,read}=await f.open(...f.pin("pass",f.pass));
  assert.equal((await client.listTools()).tools.find(x=>x.name===tool).annotations.readOnlyHint,true);
  writeFileSync(join(f.root,"tests/test_dirty.py"),"raise Exception('PRIVATE_dirty')");
  f.commit(8);
  const page=(await read(tool,{directory:"tests"})).structuredContent;
  assert.equal(page.headCommit,f.headCommit);
  assert.equal(page.selectionStatus,"passed");
  assert.equal(page.behavior,"unverified");
  assert.equal(page.verifiedPatch,false);
  assert.equal(page.source,"operator");
  assert.equal(page.missing,1);
  assert.equal(page.passed,1);
  assert.deepEqual(page.files,[{test:"tests/test_math.py",state:"missing"},{test:"tests/test_other.py",state:"passed"}]);
  for (const bad of [{directory:"tests2"},{directory:"../tests"},{directory:".env"},{head:f.headCommit},
    {source:"integration"},{source:"scheduled"},{cursor:"20:"+sha("forged")}])
    assert.equal((await read(tool,bad)).isError,true);
});

test("reject truncated, reordered, hidden or inconsistent inventory data",async t=>{
  const {inventoryPage}=await import("../dist/test-inventory.js");
  const f=project(t);
  const {read}=await f.open(...f.pin("pass",f.pass));
  const evidence=(await read()).structuredContent;
  const raw=JSON.parse(execFileSync(binary,["test-inventory",f.root,"--head",f.headCommit]));
  const check=edit=>inventoryPage({...raw,...edit},{},evidence);
  assert.equal(check({}).total,2);
  for(const edit of [{total:1},{directory:"tests"},{snapshotId:sha("other")},{headCommit:"1".repeat(40)},
    {behavior:"passed"},{total:1,tests:[raw.tests[0]]},{tests:raw.tests.toReversed()},
    {tests:[raw.tests[1],raw.tests[1]]},{tests:[".hidden/test_one.py",raw.tests[1]]},
    {tests:["tests/helpers.py",raw.tests[1]]},{source:"untrusted"}])
    assert.throws(()=>check(edit));
});

test("test inventory separates custom filenames and excluded directories from missing files",async t=>{
  const f=project(t);
  writeFileSync(join(f.root,"tests/custom.py"),"pass");
  writeFileSync(join(f.root,"test_top.py"),"pass");
  const headCommit=f.commit(5);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",headCommit,"--focus","tests/custom.py"]));
  const pin=f.pin("custom",{...f.pass,headCommit,snapshotId,tests:[{...f.pass.tests[0],test:"tests/custom.py"}]});
  const {read}=await f.open(...pin);
  const inv=(await read("alchemi_test_inventory",{directory:"tests"})).structuredContent;
  assert.deepEqual([inv.total,inv.outsideInventory,inv.missing,inv.passed],[2,1,2,0]);
  assert.ok(inv.files.every(f=>f.test.startsWith("tests/")));
});

function bundle(f,bytes,name="runs.jsonl") {
  const file=join(f.home,name);
  writeFileSync(file,bytes);
  return ["--test-bundle",sha(bytes)+"="+file];
}

test("one bundle binds 256 original digests, the complete inventory and late missing inputs",async t=>{
  const f=project(t),files=Array.from({length:256},(_,i)=>"tests/test_bundle_"+i+".py");
  for (const test of files) writeFileSync(join(f.root,test),"def test_one(): pass\n");
  const headCommit=f.commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",headCommit,"--focus",files[0]]));
  const lines=files.map((test,i)=>{
    const base=i<245?f.pass:f.report;
    const diagnostics=i<245?base.tests[0].diagnostics:{
      state:"repeated",failures:{missingFile:1},next:["PRIVATE_"],
      missingInputs:i===245?[]:[{path:"PRIVATE_"+(i>251?"shared":i)+".json",kind:"fixture",count:1}],
    };
    return encode({...base,headCommit,snapshotId,selectionId:sha(test),...(i>=245 && {diagnoseInputs:true}),
      tests:[{...base.tests[0],test,diagnostics}]});
  });
  const args=bundle(f,lines.join(""));
  const setup=spawnSync(process.execPath,[join(dirname(server),"setup.js"),"--root",f.root,...args],
    {encoding:"utf8",timeout:30000});
  assert.equal(setup.status,0,setup.stderr);
  assert.deepEqual(JSON.parse(setup.stdout).mcpServers.alchemi.args.slice(3),args);
  const {client,read}=await f.open(...args);
  assert.ok(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const summary=(await read()).structuredContent;
  assert.deepEqual(summary.reports.map(r=>r.reportSha256),lines.map(sha));
  assert.equal(summary.reportFiles,256);
  const inventory=(await read("alchemi_test_inventory")).structuredContent;
  assert.deepEqual([inventory.passed,inventory.failed,inventory.missing],[245,11,2]);
  const actions=(await read("alchemi_test_actions")).structuredContent;
  assert.equal(actions.failed,11);
  const tool="alchemi_test_prerequisites";
  const first=(await read(tool)).structuredContent;
  assert.deepEqual([first.totalGroups,first.diagnosedFiles,first.missingFileFailures,first.matchedFailures],[7,11,11,10]);
  assert.equal(first.status,"failed");
  assert.equal(first.verifiedPatch,false);
  const shared=first.groups[0];
  assert.deepEqual([shared.affectedFiles,shared.cases,shared.kind],[4,4,"fixture"]);
  assert.deepEqual(shared.examples.map(e=>e.test),files.slice(252,255));
  assert.ok(shared.examples.every(e=>e.inputIndex===0 && e.cases===1));
  assert.equal(shared.examples[0].reportSha256,sha(lines[252]));
  const query={reportSha256:sha(lines[0])};
  const focused=(await read(key,query)).structuredContent;
  assert.equal(focused.status,"failed");
  assert.equal(focused.reportFiles,256);
  assert.equal(focused.omittedReports,255);
  assert.deepEqual(focused.reports,[summary.reports[0]]);
  assert.equal(focused.reports[0].status,"passed");
  assert.equal((await read(key,{reportSha256:sha("unknown")})).isError,true);
  const cursor=first.nextCursor;
  const last=(await read(tool,{cursor})).structuredContent;
  assert.equal(last.groups.length,2);
  assert.equal(last.nextCursor,undefined);
  assert.equal(last.reportFiles,256);
  assert.equal((await read(tool,{cursor:actions.nextCursor})).isError,true);
  const other=await f.open(...bundle(f,lines.slice(1).join(""),"changed.jsonl"));
  assert.equal((await other.read(tool,{cursor})).isError,true);
  writeFileSync(join(f.home,"runs.jsonl"),lines.slice(0,-1).join(""));
  assert.equal((await read(key,query)).isError,true);
  for (const name of [key,tool,"alchemi_test_inventory","alchemi_test_actions"])
    assert.equal((await read(name,name===tool?{cursor}:{})).isError,true);
});

test("reject malformed or excessive bundles, mismatched snapshots and overlapping selections",async t=>{
  const f=project(t);
  const line=encode(f.report);
  const {readTestSet,evidencePins}=await import("../dist/evidence.js");
  for (const bytes of ["",line.trim(),line+"\n",line+" "+encode(f.pass),line+line,
      line.replace('{"version":','{"version":1,"version":'),
      line+encode({...f.pass,headCommit:"a".repeat(40)}),line+encode({...f.pass,snapshotId:"b".repeat(64)}),
      line+encode({...f.pass,selectionId:f.report.selectionId}),
      line+encode({...f.pass,tests:[{...f.pass.tests[0],test:f.report.tests[0].test}]}),
      line.repeat(257)," ".repeat(1024*1024)+line," ".repeat(16*1024*1024)+line]) {
    const [pin]=evidencePins([bundle(f,bytes)[1]]);
    let planned=false;
    await assert.rejects(readTestSet(f.root,[],async()=>{planned=true;return f.snapshotId;},undefined,undefined,pin));
    assert.equal(planned,false);
  }
  const args=bundle(f,line);
  const config=[join(dirname(server),"setup.js"),"--root",f.root];
  for (const invalid of [[...args,...args],[...args,...f.pin("duplicate",f.report)],
      ["--test-bundle",sha(line)+"=relative"],["--test-bundle",sha(line)+"="+join(f.root,"report.json")]]) {
    writeFileSync(join(f.root,"report.json"),line);
    const result=spawnSync(process.execPath,[...config,...invalid],{encoding:"utf8",timeout:30000});
    assert.equal(result.status,2);
    assert.equal(result.stdout,"");
  }
  const {read}=await f.open(...bundle(f,encode({...f.report,snapshotId:"b".repeat(64)})));
  assert.equal((await read()).isError,true);
});

const changes="alchemi_test_changes";
function paired(f,before,after) {
  return ["--test-baseline",bundle(f,before,"before.jsonl")[1],...bundle(f,after)];
}

test("bundle comparison joins by test, exposes settings names and retains independent verdicts",async t=>{
  const f=project(t),failed=f.report.tests[0],pass=f.pass.tests[0];
  const clean={...failed.first,failed:0};
  delete clean.failureId;
  const fixed={...f.report,fixtures:{"PRIVATE_data.json":sha("fixture")},status:"passed",
    tests:[{...pass,test:failed.test,first:clean,second:clean}]};
  const broken={...pass.first,failed:1,failureId:sha("new")};
  const worse={...f.pass,status:"failed",tests:[{...failed,test:pass.test,first:broken,second:broken}]};
  const args=paired(f,encode(f.report)+encode(f.pass),encode(worse)+encode(fixed));
  const {read}=await f.open(...args);
  const r=(await read(changes)).structuredContent;
  assert.equal(r.verifiedPatch,false);
  assert.deepEqual([r.baseline.status,r.current.status,r.matched.files,r.matched.collected],["failed","failed",2,3]);
  assert.deepEqual(r.files.map(x=>[x.test,x.change,x.differentSettings]),
    [[pass.test,"nowFailing",[]],[failed.test,"nowPassing",["fixtures"]]]);
  assert.equal(r.files[1].baseline.reportSha256,sha(encode(f.report)));
  assert.equal(r.files[1].current.reportSha256,sha(encode(fixed)));
  assert.equal(r.files[0].current.failed,1);
  writeFileSync(join(f.home,"before.jsonl"),encode(f.report));
  assert.equal((await read(changes)).isError,true);
  assert.equal((await read()).structuredContent.reportFiles,2);
  assert.equal((await (await f.open(...args.slice(2))).client.listTools()).tools.some(x=>x.name===changes),false);
});

test("incomplete, changed and absent suites never cancel a failure or inflate matched counts",async t=>{
  const f=project(t),test=f.report.tests[0].test;
  const skip={suiteId:f.report.tests[0].first.suiteId,collected:1,failed:0,skipped:1};
  const skipped={...f.report,status:"unverified",tests:[{...f.pass.tests[0],test,status:"unverified",first:skip,second:skip}]};
  const missing={...skipped,tests:[{...skipped.tests[0],first:null,diagnostics:{state:"incomplete",failures:{},next:[]}}]};
  for (const [report,change] of [[missing,"incomplete"],[skipped,"unverified"],
    [{...f.pass,tests:[{...f.pass.tests[0],test}]},"collectionChanged"],[f.pass,"baselineOnly"]]) {
    const {read}=await f.open(...paired(f,encode(f.report),encode(report)));
    const r=(await read(changes)).structuredContent;
    assert.equal(r.files.find(x=>x.test===test).change,change);
    assert.equal(r.baseline.failed,1);
    assert.equal(r.matched.files,Number(report===skipped));
    if (report===skipped) assert.deepEqual([r.matched.baseline.failed,r.matched.current.skipped],[1,1]);
    if (report===f.pass) assert.equal(r.counts.currentOnly,1);
  }
  const other=f.commit(5);
  const {read}=await f.open(...paired(f,encode({...f.report,headCommit:other}),encode(f.report)));
  assert.equal((await read(changes)).isError,true);
});

test("every page binds both ordered pins, retains failure set changes and rejects contradictory counts",async t=>{
  const f=project(t),files=Array.from({length:22},(_,i)=>"tests/test_pair_"+i+".py");
  for (const test of files) writeFileSync(join(f.root,test),"def test_one(): pass\n");
  const headCommit=f.commit(4);
  const {snapshotId}=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",headCommit,"--focus",files[0]]));
  function line(test,n=1,id="old") {
    const first={suiteId:sha(test),collected:3,failed:n,skipped:0,failureId:sha(id+test)};
    return encode({...f.report,headCommit,snapshotId,selectionId:sha(test),tests:[
      {test,status:"failed",first,second:first,diagnostics:{state:"repeated",failures:{assertion:n},next:[]}}]});
  }
  const lines=files.map(test=>line(test));
  const other=lines.slice();
  other[21]=line(files[21],1,"changed");
  other[20]=line(files[20],2,"changed");
  const left=lines.join(""),right=other.join("");
  const {read}=await f.open(...paired(f,left,right));
  const page=(await read(changes)).structuredContent;
  assert.deepEqual(page.files.slice(0,2).map(x=>x.change),["moreFailures","differentFailures"]);
  assert.deepEqual([page.matched.baseline.failed,page.matched.current.failed],[22,23]);
  const cursor=page.nextCursor;
  assert.equal((await read(changes,{cursor})).structuredContent.files.length,2);
  assert.equal((await read(changes,{cursor:"40"+cursor.slice(2)})).isError,true);
  for (const [a,b] of [[left,left],[right,right],[right,left]]) {
    const next=await f.open(...paired(f,a,b));
    assert.equal((await next.read(changes,{cursor})).isError,true);
    if (a===right && b===left) assert.equal((await next.read(changes)).structuredContent.counts.fewerFailures,1);
  }
  other[21]=line(files[21],2);
  const invalid=await f.open(...paired(f,left,other.join("")));
  assert.equal((await invalid.read(changes)).isError,true);
});
