import test from "node:test";
import assert from "node:assert/strict";
import {mkdirSync,readFileSync,renameSync,symlinkSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {spawnSync} from "node:child_process";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {setup,sha} from "./selected-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
test("handoff mode requires an absolute external project directory and an explicit repository",()=>{
  for(const flags of [[],["--inbox-repo","sample/shop","--inbox","/brief"],
    ["--inbox-repo","sample/shop","--inbox-tests","/tests"],["--inbox-repo","sample/shop","--inbox-selected","/run"]]) {
    const child=spawnSync(process.execPath,[server,"--root","/project","--inbox-handoff","/private",...flags],{encoding:"utf8"});
    assert.equal(child.status,2);
    assert.match(child.stderr,/--inbox-handoff/);
  }
});

async function project(t,framework="unittest") {
  const fixture=setup(t),{report,headCommit:head}=fixture;
  const first={suiteId:"1".repeat(64),collected:1,failed:0,skipped:0};
  Object.assign(report.tests[0],{status:"passed",first,second:first,diagnostics:{state:"repeated",failures:{},next:["PRIVATE_"]}});
  report.status="passed";
  report.framework=framework;
  const f=schedule(fixture);
  const base={baseCommit:head,baseSnapshotId:report.snapshotId,files:[]};
  const replay={...report,testReplay:base,selectionId:"e".repeat(64)};
  const result=await f.check(async()=>({code:0,report:replay,changedTests:[]}),[...f.args,"--replay-original"]);
  assert.equal(result.behavior,"passed");
  const dir=join(f.home,"export"),repository="sample/shop",id=9;
  for(const folder of ["agents","metadata","selected","challenges"]) mkdirSync(join(dir,folder),{recursive:true});
  const save=(path,data)=>{
    const bytes=JSON.stringify(data)+"\n";
    writeFileSync(join(dir,path),bytes);
    return sha(bytes);
  };
  const brief=save("agents/shop.json",f.data);
  const selected=JSON.parse(readFileSync(f.file));
  const selectionSha256=save("selected/shop.json",selected);
  const contract={version:1,kind:"contract",repository,id,head,behavior:"passed",reviewedAt:f.data.generatedAt,
    generatedAt:f.data.generatedAt,image:report.image,contractSha256:sha("spec"),total:1,failed:0,failures:[],passed:["price case 1"]};
  const tests=save("shop.json",contract);
  const trial={id:sha("mutation"),file:"mathlib.py",line:1,column:24,kind:"arithmetic",status:"gap",
    witnesses:[{requirement:1,case:1}],testAttemptsPerFile:2};
  const challenge={version:1,repository,id,head,contractAt:contract.generatedAt,selectionSha256,report:{
    version:1,headCommit:head,image:report.image,reportSha256:f.digest,specSha256:contract.contractSha256,
    snapshotId:report.snapshotId,selectionId:report.selectionId,baseline:{attempts:2,testFiles:1,collected:1,contractCases:1},
    summary:{available:3,sampled:1,gaps:1,detected:0,unverified:0},trials:[trial],behavior:"unverified",verifiedPatch:false}};
  const entry={repository,id,head,verdict:f.data.verdict,behavior:"passed",total:1,failed:0,
    selection:{behavior:"passed",approvalSha256:f.digest,receiptSha256:selectionSha256,files:1,changedTestFiles:0},
    challenge:{status:"gap",limit:1,selectionId:report.selectionId,receiptSha256:save("challenges/shop.json",challenge)}};
  const metadata={version:1,scope:"handoff",generatedAt:new Date().toISOString(),embeddedPython:false,
    digests:{brief,tests},repositories:[entry],exitCode:1};
  save("metadata/heads.json",{[repository]:{head,id}});
  const publish=()=>save("metadata/summary.json",metadata);
  publish();
  const connect=(folder=dir)=>fixture.connect(report,["--inbox-handoff",folder,"--inbox-repo",repository]);
  return {fixture,dir,entry,metadata,contract,challenge,selected,save,publish,connect};
}

test("a private challenge reaches both MCP views with locally generated advice and no execution",async t=>{
  const f=await project(t);
  const {client,call}=await f.connect();
  assert.ok(!(await client.listTools()).tools.some(x=>x.name==="alchemi_recheck_tests"));
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const r=await read();
  assert.equal(r.challenge.status,"gap");
  assert.equal(r.challenge.gaps,1);
  assert.equal(r.scheduled.behavior,"passed");
  assert.equal(r.selected.behavior,"passed");
  assert.equal(r.verifiedPatch,false);
  const next=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const task=(await next()).actions[0];
  assert.equal(task.reason,"test-gap");
  assert.equal(task.file,"mathlib.py");
  assert.equal(task.column,24);
  assert.equal(task.mutationId,sha("mutation"));
  assert.deepEqual(task.witnesses,[{requirement:1,case:1}]);
  assert.match(task.suggestion,/result/);
  assert.match(task.suggestion,/test-strengthen --mutation-id/);
  assert.match(task.verify,/same mutation/);
  const report=f.challenge.report;
  report.trials[0].status="detected";
  Object.assign(report.summary,{gaps:0,detected:1});
  f.entry.challenge.status="detected";
  f.metadata.exitCode=0;
  f.entry.challenge.receiptSha256=f.save("challenges/shop.json",f.challenge);
  f.publish();
  assert.equal((await read()).challenge.status,"detected");
  assert(!(await next()).actions.some(a=>a.reason==="test-gap"));
  report.trials[0].status="unverified";
  report.trials[0].witnesses=[];
  report.trials[0].testAttemptsPerFile=0;
  Object.assign(report.summary,{detected:0,unverified:1});
  f.entry.challenge.status="unverified";
  f.metadata.exitCode=2;
  f.entry.challenge.receiptSha256=f.save("challenges/shop.json",f.challenge);
  f.publish();
  assert.equal((await read()).challenge.unverified,1);
  assert.equal((await next()).actions[0].reason,"challenge-inconclusive");
});

test("altered challenge records never displace independent passing controls",async t=>{
  const f=await project(t);
  const {call}=await f.connect();
  for (const edit of [
    c=>c.id++,c=>c.repository="sample/other",c=>c.head="a".repeat(40),
    c=>c.contractAt="2020-01-01T00:00:00.000Z",c=>c.selectionSha256=sha("other"),
    c=>c.report.selectionId=sha("different"),c=>c.report.reportSha256=sha("wrong"),
    c=>c.report.specSha256=sha("wrong"),c=>c.report.snapshotId=sha("wrong"),
    c=>c.report.image="sha256:"+sha("bad"),c=>c.report.baseline.collected++,
    c=>c.report.summary.gaps=0,c=>c.report.verifiedPatch=true,
    c=>c.report.trials[0].witnesses=[],c=>c.report.trials[0].testAttemptsPerFile=1,
    c=>c.report.trials[0].file="../PRIVATE_.py",c=>c.report.trials[0].guidance="PRIVATE_UNTRUSTED",
    c=>c.report.trials[0].witnesses[0].case=2,c=>c.report.trials[0].kind="PRIVATE_LOG",
  ]) {
    const data=structuredClone(f.challenge);
    edit(data);
    f.entry.challenge.receiptSha256=f.save("challenges/shop.json",data);
    f.publish();
    const r=(await call("alchemi_inbox")).structuredContent;
    assert.equal(r.challenge,undefined);
    assert(r.warnings.includes("challenge-unavailable"));
    assert.equal(r.scheduled.behavior,"passed");
    assert.equal(r.selected.behavior,"passed");
  }
  f.save("challenges/shop.json",f.challenge);
  assert.equal((await call("alchemi_next")).structuredContent.actions[0].reason,"refresh");
});

test("handoffs reject mismatched projects and preserve unrelated evidence on receipt drift",async t=>{
  const f=await project(t);
  const {call}=await f.connect();
  const read=()=>call("alchemi_inbox");
  f.save("shop.json",{...f.contract,id:10});
  const missing=(await read()).structuredContent;
  assert.equal(missing.challenge,undefined);
  assert.equal(missing.selected.behavior,"passed");
  assert(missing.warnings.includes("tests-unavailable"));
  f.save("shop.json",f.contract);
  f.save("selected/shop.json",{...f.selected,id:10});
  const drift=(await read()).structuredContent;
  assert.equal(drift.selected,undefined);
  assert.equal(drift.scheduled.behavior,"passed");
  assert.equal(drift.challenge,undefined);
  f.save("metadata/heads.json",{"sample/shop":{head:f.entry.head,id:10}});
  assert((await read()).isError);
  f.save("metadata/heads.json",{"sample/shop":{head:f.entry.head,id:f.entry.id}});
  f.metadata.repositories.push(f.entry);
  f.publish();
  assert((await read()).isError);
  f.metadata.repositories.pop();
  f.publish();
  renameSync(join(f.dir,"agents"),join(f.dir,"other"));
  symlinkSync("other",join(f.dir,"agents"));
  assert((await read()).isError);
});

test("changed inputs require agreement with the local Git comparison",async t=>{
  const f=await project(t);
  const {root,report,commit,connect}=f.fixture;
  const approval={...report,pythonPaths:["tests","mathlib.py"],
    fixtures:{"sample.yaml":sha("count: 2\n")},shellSources:{"example.sh":sha("echo PRIVATE_BODY\n")}};
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_CHANGED\n");
  const head=commit(4);
  const {repository,id,verdict}=f.entry;
  const inputChanges={baselineCommit:report.headCommit,changed:1,total:2};
  delete f.entry.challenge;
  f.entry.selection={behavior:"unverified",inputChanges};
  f.entry.head=head;
  f.metadata.exitCode=2;
  f.save("metadata/heads.json",{[repository]:{head,id}});
  f.metadata.digests.brief=f.save("agents/shop.json",{version:1,repository,head,base:null,verdict,
    generatedAt:f.contract.generatedAt,behavior:"unverified",findings:1,blockers:0,verifiedPatch:false,tasks:[]});
  f.metadata.digests.tests=f.save("shop.json",{...f.contract,head});
  f.publish();
  const {call}=await connect(approval,["--inbox-handoff",f.dir,"--inbox-repo",repository]);
  const read=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const first=await read();
  assert.equal(first.actions[0].reason,"selection-inputs");
  assert.match(first.actions[0].suggestion,/1 of 2/);
  assert.match(first.actions[0].verify,/test-input-impact/);
  assert.doesNotMatch(JSON.stringify(first),/example\.sh|sample\.yaml/);
  assert.deepEqual((await call("alchemi_inbox")).structuredContent.selectionDrift,inputChanges);
  inputChanges.changed=2;
  f.publish();
  assert.equal((await read()).actions[0].reason,"refresh");
  assert.equal((await call("alchemi_inbox")).structuredContent.selectionDrift,undefined);
});

test("incomplete or stale generations cannot present a passing challenge",async t=>{
  const f=await project(t);
  const {call}=await f.connect();
  const read=()=>call("alchemi_inbox");
  const generatedAt=f.metadata.generatedAt;
  f.metadata.generatedAt="2001-01-01T00:00:00.000Z";
  f.publish();
  assert((await read()).isError);
  f.metadata.generatedAt=generatedAt;
  f.metadata.digests.tests=f.save("shop.json",{...f.contract,behavior:"failed",failed:1,failures:["price case 1"],passed:[]});
  Object.assign(f.entry,{behavior:"failed",failed:1});
  f.publish();
  const data=(await read()).structuredContent;
  assert.equal(data.scheduled.failed,1);
  assert.equal(data.challenge,undefined);
  assert(data.warnings.includes("challenge-unavailable"));
  assert((await call("alchemi_next")).structuredContent.actions.some(a=>a.reason==="failedChecks"));
  f.metadata.digests.brief=sha("changed");
  f.publish();
  assert((await read()).isError);
});

test("a handoff cannot grant test approval and changes are picked up between requests",async t=>{
  const f=await project(t);
  const client=new Client({name:"no-approval",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",
    args:[server,"--root",f.fixture.root,"--inbox-handoff",f.dir,"--inbox-repo",f.entry.repository]}));
  const read=async()=> (await client.callTool({name:"alchemi_inbox",arguments:{}})).structuredContent;
  const before=await read();
  assert.equal(before.selected,undefined);
  assert.equal(before.challenge,undefined);
  assert.equal(before.scheduled.behavior,"passed");
  assert.deepEqual(before.warnings,["selected-unavailable","challenge-unavailable"]);
  assert(!(await client.listTools()).tools.some(t=>["alchemi_recheck_tests","alchemi_test_inputs"].includes(t.name)));
  delete f.entry.selection;
  delete f.entry.challenge;
  f.metadata.exitCode=0;
  f.publish();
  const after=await read();
  assert.deepEqual(after.warnings,[]);
  assert.equal(after.scheduled.behavior,"passed");
});

test("in-tree handoffs cannot supply a trusted operator summary",async t=>{
  const f=await project(t);
  const nested=join(f.fixture.root,"review");
  renameSync(f.dir,nested);
  const {call}=await f.connect(nested);
  assert((await call("alchemi_inbox")).isError);
  assert((await call("alchemi_next")).isError);
  assert((await call("alchemi_test_inputs")).isError);
});

test("integration handoff rechecks both trials, local snapshot and digest without granting execution",async t=>{
  const f=await project(t);
  mkdirSync(join(f.dir,"integrations"));
  const {head,id,repository}=f.entry;
  const {image,snapshotId,selectionId}=f.fixture.report;
  const at=f.contract.generatedAt;
  const sample={suiteId:sha("cases"),failureId:sha("cases"),failed:1,collected:1,skipped:0};
  const record={version:1,kind:"integration",repository,id,head,snapshotId,image,framework:"unittest",
    generatedHelpers:true,packageFileCount:2,planSha256:sha("approval"),behavior:"failed",
    reviewedAt:at,briefAt:at,generatedAt:at,files:[{test:"tests/test_math.py",status:"failed",
      first:sample,second:sample,diagnostics:{state:"repeated",failures:{assertion:1},lines:[{line:7,count:1,kind:"assertion"}]},
      minTests:1,suiteId:sample.suiteId,selectionId,reportSha256:sha("report")}]};
  const publish=r=>{
    f.entry.integration={planSha256:record.planSha256,behavior:record.behavior,
      receiptSha256:f.save("integrations/shop.json",r)};
    f.publish();
  };
  publish(record);
  const {client,call}=await f.connect();
  assert.ok(!(await client.listTools()).tools.some(x=>x.name==="alchemi_recheck_tests"));
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const r=await read();
  assert.equal(r.integration.failed,1);
  assert.equal(r.selected.behavior,"passed");
  assert.equal(r.challenge.gaps,1);
  const next=(await call("alchemi_next")).structuredContent;
  assert.ok(next.actions.some(a=>a.source==="integration" && a.reason==="assertion" && a.line===7));
  for (const edit of [r=>r.files[0].second.failed=0,r=>r.id++,r=>r.snapshotId=sha("wrong"),r=>r.files=[],
    r=>r.files[0].suiteId=sha("other"),r=>r.files[0].diagnostics.lines[0].count++,r=>r.planSha256=sha("new"),
    r=>r.generatedAt="2040-01-01T00:00:00.000Z",r=>r.files[0].diagnostics.next=["PRIVATE_"]]){
    const copy=JSON.parse(JSON.stringify(record));
    edit(copy);
    publish(copy);
    const bad=await read();
    assert.equal(bad.integration,undefined);
    assert(bad.warnings.includes("integration-unavailable"));
    assert.equal(bad.challenge.gaps,1);
  }
  publish(record);
  f.save("integrations/shop.json",{...record,packageFileCount:3});
  assert.equal((await read()).integration,undefined);
});

test("only a bound regression proof guides the agent and a missing proof retains the gap",async t=>{
  const f=await project(t,"pytest");
  const c=f.challenge.report;
  mkdirSync(join(f.dir,"regressions"));
  const proof={version:1,headCommit:c.headCommit,selectionId:c.selectionId,snapshotId:c.snapshotId,
    reportSha256:c.reportSha256,specSha256:c.specSha256,image:c.image,originalFiles:1,originalCollectionPreserved:true,
    mutationId:c.trials[0].id,witness:c.trials[0].witnesses[0],contractMismatches:1,attemptsPerControl:2,
    controls:{original:"passed",mutant:"failed",invertedOriginal:"failed",invertedMutant:"passed"},
    suiteId:sha("test"),testFile:"test_alchemi_0123456789abcdef.py",assertionLine:32,
    behavior:"unverified",verifiedPatch:true,diffId:sha("patch")};
  const save=data=>{
    f.entry.challenge.regression={status:"proven",diffId:proof.diffId,receiptSha256:f.save("regressions/shop.json",data)};
    f.publish();
  };
  save(proof);
  const {call}=await f.connect();
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const next=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const valid=await read();
  assert.equal(valid.challenge.regression.diffId,proof.diffId);
  assert.equal(valid.verifiedPatch,false);
  const task=(await next()).actions[0];
  assert.equal(task.regression.testFile,proof.testFile);
  assert.match(task.suggestion,/private regression/);
  assert.doesNotMatch(task.suggestion,/run test-strengthen/);
  assert.match(task.verify,/test-strengthen --adopted-head .*--diff-id/);
  assert.match(task.verify,/discovery/);
  assert.match(task.verify,/--verify-pytest-discovery after reviewing the full tracked tree/);
  assert.doesNotMatch(task.verify,/--test-directory/);
  save({...proof,testFile:"tests/"+proof.testFile});
  const nested=(await next()).actions[0];
  assert.equal(nested.regression.testFile,"tests/"+proof.testFile);
  assert.match(nested.verify,/--test-directory tests /);
  for(const edit of [p=>p.mutationId=sha("wrong"),p=>p.image="sha256:"+sha("other"),p=>p.snapshotId=sha("other"),
    p=>p.witness.case++,p=>p.originalFiles++,p=>p.controls.invertedOriginal="passed",p=>p.diffId=sha("wrong"),
    p=>p.testFile="../PRIVATE_.py",p=>p.testFile="PRIVATE_/"+proof.testFile,p=>p.testFile="tests/../"+proof.testFile,p=>p.patch="PRIVATE_",p=>p.originalCollectionPreserved=false]) {
    const bad=structuredClone(proof);
    edit(bad);
    save(bad);
    const r=await read();
    assert.equal(r.challenge.gaps,1);
    assert(!r.challenge.regression);
    assert(r.warnings.includes("regression-unavailable"));
    assert.doesNotMatch(JSON.stringify(r),/PRIVATE_/);
  }
  const pytestDiscovery={attemptsPerSnapshot:2,beforeCollected:10,afterCollected:11,
    beforeSuiteId:sha("before"),afterSuiteId:sha("after"),originalCollectionPreserved:true,
    original:"passed",mutation:"detected",otherTestsExecuted:false};
  const proposed={...proof,pytestDiscovery};
  save(proposed);
  assert((await read()).warnings.includes("regression-unavailable"));
  const pin=data=>{
    save(data);
    f.entry.challenge.regression.pytestDiscovery=true;
    f.publish();
  };
  pin(proposed);
  const discovered=(await next()).actions[0];
  assert.equal(discovered.regression.pytestDiscovery.afterCollected,11);
  assert.match(discovered.suggestion,/retained 10 cases/);
  assert.doesNotMatch(JSON.stringify(discovered),/beforeSuiteId|afterSuiteId/);
  for (const edit of [r=>delete r.pytestDiscovery,r=>r.pytestDiscovery.afterCollected++,
    r=>r.pytestDiscovery.beforeSuiteId=r.pytestDiscovery.afterSuiteId,r=>r.pytestDiscovery.otherTestsExecuted=true,
    r=>r.pytestDiscovery.mutation="unknown",r=>r.pytestDiscovery.attemptsPerSnapshot=1]) {
    const bad=structuredClone(proposed);
    edit(bad);
    pin(bad);
    const retained=await read();
    assert.equal(retained.challenge.gaps,1);
    assert(!retained.challenge.regression && retained.warnings.includes("regression-unavailable"));
  }
  const before={passed:10,failed:0,skipped:0,xfailed:0,xpassed:0};
  const pytestSuite={attemptsPerSnapshot:2,before,after:{...before,passed:11},
    addedTest:"passed",originalOutcomesPreserved:true,verdict:"passed"};
  pin({...proposed,pytestSuite});
  assert((await read()).warnings.includes("regression-unavailable"));
  f.entry.challenge.regression.pytestSuite="passed";
  f.publish();
  const passed=(await next()).actions[0];
  assert.match(passed.verify,/--verify-pytest-suite/);
  assert.match(passed.suggestion,/11 pytest cases passed twice/);
  const withheld={...proposed,verifiedPatch:false,pytestSuite:{...pytestSuite,
    before:{...before,passed:9,failed:1},after:{...before,failed:1},verdict:"failed"}};
  pin(withheld);
  Object.assign(f.entry.challenge.regression,{status:"withheld",pytestSuite:"failed"});
  f.publish();
  const failed=(await next()).actions[0];
  assert.match(failed.suggestion,/Patch withheld.*Original outcomes were preserved/);
  assert.doesNotMatch(failed.verify,/--adopted-head/);
  assert.equal(failed.regression.pytestSuite.after.failed,1);
  f.entry.challenge.regression={status:"unverified"};
  f.metadata.exitCode=2;
  f.publish();
  assert((await read()).warnings.includes("regression-unverified"));
  const retry=(await next()).actions.find(a=>a.reason==="test-gap");
  assert.match(retry.suggestion,/test-strengthen/);
  assert.doesNotMatch(retry.verify,/--adopted-head/);
  assert(!retry.regression);
});

test("one-setting comparisons require repeated results tied to the same passing collection",async t=>{
  const f=await project(t);
  for(const name of ["integrations","isolation"]) mkdirSync(join(f.dir,name));
  const {head,id,repository}=f.entry;
  const {image,snapshotId,selectionId}=f.fixture.report;
  const at=f.contract.generatedAt,test="tests/test_math.py";
  const sample={suiteId:sha("cases"),failed:0,collected:3,skipped:0};
  const r={version:1,kind:"integration",repository,id,head,snapshotId,image,framework:"unittest",
    generatedHelpers:true,packageFileCount:2,planSha256:sha("approval"),behavior:"passed",
    reviewedAt:at,briefAt:at,generatedAt:at,files:[{test,status:"passed",
      first:sample,second:sample,diagnostics:{state:"repeated",failures:{},lines:[]},
      minTests:3,suiteId:sample.suiteId,selectionId,reportSha256:sha("report")}]};
  const receiptSha256=f.save("integrations/shop.json",r);
  f.entry.integration={planSha256:r.planSha256,behavior:r.behavior,receiptSha256};
  const failed={...sample,failed:1,skipped:1,failureId:sha("failed")};
  const trial={factor:"generatedHelpers",image,generatedHelpers:false,packageFileCount:2,planSha256:sha("trial"),
    result:{test,status:"unverified",first:failed,second:{...failed},selectionId:sha("probe"),reportSha256:sha("receipt"),
      diagnostics:{state:"repeated",failures:{permission:1},lines:[{line:7,count:1,kind:"permission"}]}}};
  const evidence={version:1,referenceId:selectionId,integrationSha256:receiptSha256,trials:[trial]};
  const publish=(data,status="observed")=>{
    f.entry.isolation={status,factors:["generatedHelpers"],receiptSha256:f.save("isolation/shop.json",data)};
    f.metadata.exitCode=status==="observed"?1:2;
    f.publish();
  };
  publish(evidence);
  const {call}=await f.connect();
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const next=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const inbox=await read();
  assert.equal(inbox.integration.passed,3);
  assert.equal(inbox.integration.isolation.trials[0].skipped,1);
  assert.equal(inbox.integration.isolation.trials[0].failed,1);
  assert.equal(inbox.verifiedPatch,false);
  const action=(await next()).actions.find(x=>x.reason==="integration-sensitivity");
  assert.match(action.suggestion,/temporary commands.*1 failure and 1 skip/);
  assert.equal(action.file,test);
  for(const edit of [x=>x.referenceId=sha("wrong"),x=>x.integrationSha256=sha("other"),
    x=>x.trials.push(trial),x=>x.trials[0].generatedHelpers=true,x=>x.trials[0].image="sha256:"+sha("image"),
    x=>x.trials[0].packageFileCount++,x=>x.trials[0].factor="image",x=>x.trials[0].result.test="PRIVATE_.py",
    x=>x.trials[0].result.diagnostics.lines[0].count++,x=>x.trials[0].result.first.skipped++,
    x=>x.trials[0].result.selectionId=selectionId,x=>x.trials[0].result.reportSha256=sha("report"),
    x=>x.trials[0].result.diagnostics.next=["PRIVATE_"],x=>x.trials[0].result=null,
    x=>{for(const t of ["first","second"])x.trials[0].result[t].suiteId=sha("other");}]) {
    const bad=structuredClone(evidence);
    edit(bad);
    publish(bad);
    const rejected=await read();
    assert.equal(rejected.integration.passed,3);
    assert.equal(rejected.challenge.gaps,1);
    assert.equal(rejected.integration.isolation,undefined);
    assert(rejected.warnings.includes("isolation-unavailable"));
  }
  const sourceCommit="c".repeat(40);
  const prior={...trial,factor:"priorShell",generatedHelpers:true,sourceCommit};
  const {validatePrior}=await import("../dist/isolation.js");
  const {reportSha256,...result}=trial.result;
  const sampleRun={code:2,report:{version:1,kind:"inputControl",headCommit:head,sourceCommit,
    referenceId:selectionId,snapshotId,inputRole:"shell",behavior:"unverified",verifiedPatch:false,result}};
  const validate=run=>validatePrior(run,r.files[0],head,snapshotId,sourceCommit,true);
  assert.deepEqual(validate(sampleRun),result);
  for(const edit of [x=>x.report.referenceId=sha("wrong"),x=>x.report.headCommit=sourceCommit,x=>x.code=0,
    x=>x.report.sourceCommit=head,x=>x.report.snapshotId=sha("bad"),x=>x.report.inputRole="fixture",
    x=>x.report.verifiedPatch=true,x=>x.report.result.second.failed++,x=>x.report.result.selectionId=selectionId,
    x=>x.report.result.diagnostics.next=[],x=>x.report.result.test="other.py",
    x=>{for(const t of ["first","second"])x.report.result[t].suiteId=sha("different");}]) {
    const bad=structuredClone(sampleRun);
    edit(bad);
    assert.throws(()=>validate(bad));
  }
  const publishPrior=(t,source=sourceCommit)=>{
    f.entry.isolation={status:"observed",factors:[t.factor],sourceCommit:source,
      receiptSha256:f.save("isolation/shop.json",{...evidence,trials:[t]})};
    f.publish();
  };
  publishPrior(prior);
  assert.equal((await read()).integration.isolation.trials[0].sourceCommit,sourceCommit);
  const advice=(await next()).actions.find(x=>x.reason==="integration-sensitivity");
  assert.match(advice.suggestion,/shell helper from c{12} produced 1 failure and 1 skip/);
  for(const [t,pin] of [[prior,"d".repeat(40)],[{...prior,sourceCommit:head},head],
    [{...prior,sourceCommit:undefined},sourceCommit],[{...prior,generatedHelpers:false},sourceCommit],
    [{...prior,factor:"fixture1"},sourceCommit],[{...prior,path:"private.sh"},sourceCommit]]) {
    publishPrior(t,pin);
    const rejected=await read();
    assert.equal(rejected.integration.passed,3);
    assert(rejected.warnings.includes("isolation-unavailable"));
    assert(!rejected.integration.isolation);
  }
  publish({...evidence,trials:[{...trial,result:null}]},"unverified");
  const incomplete=await read();
  assert.equal(incomplete.integration.passed,3);
  assert.deepEqual(incomplete.integration.isolation.unavailable,["generatedHelpers"]);
  assert(incomplete.warnings.includes("isolation-unverified"));
  assert(!(await next()).actions.some(a=>a.reason==="integration-sensitivity"));
});

test("setup retains an unavailable challenge when approved inputs changed, including during image recovery", async t=>{
  const f=await project(t);
  const {root,report,commit,path}=f.fixture;
  const approval=JSON.stringify({...report,pythonPaths:["tests","mathlib.py"],
    fixtures:{"sample.yaml":sha("count: 2\n")},shellSources:{"example.sh":sha("echo PRIVATE_BODY\n")}})+"\n";
  writeFileSync(path,approval);
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_CHANGED\n");
  const head=commit(4);
  f.entry.verdict="no-new-findings";
  const {repository,id,verdict}=f.entry;
  const inputChanges={baselineCommit:report.headCommit,changed:1,total:2};
  const git=spawnSync("git",["remote","add","origin","https://github.com/"+repository+".git"],{cwd:root});
  assert.equal(git.status,0);
  const tool=fileURLToPath(new URL("../../../tools/alchemi-agent",import.meta.url));
  function run(approved=true) {
    f.publish();
    return spawnSync(tool,["--handoff",f.dir,...(approved?["--test-report",path,"--test-report-sha256",sha(approval)]:[])],
      {cwd:root,env:{PATH:process.env.PATH},encoding:"utf8",timeout:30000});
  }
  const accepted=()=>{
    const result=run();
    assert.equal(result.status,0,result.stderr);
    assert.doesNotMatch(result.stdout+result.stderr,/PRIVATE_|example\.sh|sample\.yaml/);
    assert.ok(JSON.parse(result.stdout).mcpServers.alchemi.args.includes("--test-report"));
  };
  const rejected=(approved=true)=>{
    const result=run(approved);
    assert.equal(result.status,2);
    assert.equal(result.stdout,"");
  };
  f.entry.head=head;
  f.entry.selection={behavior:"unverified",inputChanges};
  f.entry.challenge={status:"unverified"};
  f.metadata.exitCode=2;
  const generatedAt=f.contract.generatedAt;
  f.save("metadata/heads.json",{[repository]:{head,id}});
  const review={version:1,repository,head,base:null,verdict,generatedAt,behavior:"unverified",
    findings:0,blockers:0,verifiedPatch:false,tasks:[]};
  const receipt={...f.contract,head};
  f.metadata.digests.brief=f.save("agents/shop.json",review);
  f.metadata.digests.tests=f.save("shop.json",receipt);
  mkdirSync(join(f.dir,"files"));
  f.entry.filesSha256=f.save("files/shop.json",{version:1,repository,id,head,
    briefSha256:sha(JSON.stringify(review)),testsSha256:sha(JSON.stringify(receipt)),findings:[],examples:[]});
  renameSync(join(f.dir,"selected/shop.json"),join(f.dir,"old-selection"));
  renameSync(join(f.dir,"challenges/shop.json"),join(f.dir,"old-challenge"));
  accepted();
  rejected(false);
  inputChanges.changed=2;
  rejected();
  inputChanges.changed=1;
  delete f.entry.filesSha256;
  delete f.entry.total;
  delete f.entry.failed;
  Object.assign(f.entry,{behavior:"unverified",reason:"review",imageIssue:{status:"unlisted",roles:["contract"]}});
  f.metadata.digests.tests=f.save("shop.json",{version:1,kind:"contract",repository,generatedAt,
    head:null,behavior:"unverified",stage:"review"});
  accepted();
  f.entry.challenge={status:"detected"};
  rejected();
  f.entry.challenge={status:"unverified"};
  f.save("challenges/shop.json",f.challenge);
  rejected();
});
