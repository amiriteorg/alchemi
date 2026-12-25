import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { prioritize } from "../dist/next.js";
import { compareSelection } from "../dist/scheduled.js";
import { setup, sha } from "./selected-fixture.mjs";
import { checkInputReview, checkedReplay, parseSelected, replaySelected, summarizeSelected } from "../dist/selected.js";

test("reject partial startup approvals before connecting",()=>{
  const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
  const args=["--test-report","/report.json","--test-report-sha256","1".repeat(64)];
  for(const flags of [["--test-report","/report.json"],[...args,"--test-candidate","main"],
    [...args,"--test-docker-socket","/docker.sock"],[...args,"--test-image","sha256:"+"2".repeat(64)]]) {
    const child=spawnSync(process.execPath,[server,"--root","/project",...flags],{encoding:"utf8"});
    assert.equal(child.status,2);
    assert.match(child.stderr,/--test-report/);
  }
});

test("only a Linux machine can run checks in itself",()=>{
  const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
  const start=image=>spawnSync(process.execPath,[server,"--root","/project","--sandbox-backend","enclosing-vm",
    "--sandbox-endpoint","/etc/alchemi/enclosure.json","--sandbox-image",image],{encoding:"utf8",input:""});
  const image="sha256:"+"2".repeat(64);
  assert.equal(start(image).status,process.platform==="linux" ? 0 : 2);
  assert.equal(start("latest").status,2);
  assert.match(start("latest").stderr,/supported startup backend/);
});

test("a report from an enclosing machine keeps its backend",async t=>{
  const {connect,report}=setup(t);
  const {call}=await connect({...report,backend:"enclosing-vm"});
  const {structuredContent:summary}=await call("alchemi_test_results");
  assert.equal(summary.headCommit,report.headCommit);
  assert.equal(summary.failed,1);
  assert.throws(()=>parseSelected({...report,backend:"host"}));
});

test("agents read a pinned local report without enabling a runtime",async t=>{
  const {connect,path,report}=setup(t);
  const {client,call,digest}=await connect();
  const names=(await client.listTools()).tools.map(tool=>tool.name);
  assert.match(client.getInstructions(),/alchemi_test_results/);
  assert.ok(names.includes("alchemi_test_results"));
  assert.ok(!names.includes("alchemi_recheck_tests"));
  assert.ok(!names.includes("alchemi_test_inputs"));
  const result=await call("alchemi_test_results");
  assert.ok(!result.isError,JSON.stringify(result.content));
  const summary=result.structuredContent;
  assert.equal(summary.headCommit,report.headCommit);
  assert.equal(summary.reportSha256,digest);
  assert.equal(summary.status,"failed");
  assert.equal(summary.failed,1);
  assert.deepEqual(summary.files[0].failures,{assertion:1});
  assert.match(summary.files[0].next[0],/expected/);
  writeFileSync(path,JSON.stringify(report)+"  ");
  assert.equal((await call("alchemi_test_results")).isError,true);
});

test("generated helper evidence is readable but grants no replay or scheduling",async t=>{
  const {root,report,connect}=setup(t);
  const raw={...report,pythonPaths:["tests"],generatedHelpers:true};
  const {call,digest}=await connect(raw,["--test-image",report.image,"--test-docker-socket","/unused.sock"]);
  const {structuredContent:summary}=await call("alchemi_test_results");
  assert.equal(summary.generatedHelpers,true);
  assert.equal(summary.candidate,null);
  assert.equal(summary.failed,1);
  assert.equal((await call("alchemi_recheck_tests",{reportSha256:digest,candidate:raw.headCommit})).isError,true);
  assert.throws(()=>replaySelected(root,raw,raw.headCommit,raw.snapshotId,"/unused.sock"),/operator/);
  assert.throws(()=>checkedReplay(raw,1,raw,raw.headCommit,raw.snapshotId),/helper/);
  const {approve}=await import("../../../tools/scheduled-selection.mjs");
  const bytes=Buffer.from(JSON.stringify(raw)+"\n");
  assert.throws(()=>approve(bytes,sha(bytes),report.image),/operator/);
  for(const patch of [{backend:"rootless"},{pythonPaths:undefined},{generatedHelpers:false},
    {tests:[...raw.tests,{...raw.tests[0],test:"tests/test_other.py"}]}])
    assert.throws(()=>parseSelected({...raw,...patch}));
});

test("reject reports in the checkout, wrong snapshot, duplicate keys and inflated passes",async t=>{
  const {connect,root,report}=setup(t);
  for(const [data,path] of [[report,join(root,"report.json")],[{...report,snapshotId:"3".repeat(64)}],
    [JSON.stringify(report).replace('"version":1','"version":2,"version":1')],[{...report,status:"passed"}]]) {
    const {call}=await connect(data,[],path);
    assert.equal((await call("alchemi_test_results")).isError,true);
  }
});

test("reject impossible trials, changed inputs and inconsistent rerun exits",t=>{
  const {report}=setup(t);
  const a=report.tests[0];
  const script={"test.sh":"a".repeat(64)};
  assert.throws(()=>parseSelected({...report,shellSources:script}));
  assert.throws(()=>parseSelected({...report,fixtures:script}));
  const approved={...report,pythonPaths:["tests"],shellSources:script};
  parseSelected(approved);
  assert.throws(()=>parseSelected({...approved,shellSources:{"other.py":"a".repeat(64)}}));
  assert.throws(()=>parseSelected({...approved,shellSources:{".git/file.sh":"a".repeat(64)}}));
  assert.throws(()=>checkedReplay({...approved,shellSources:{"other.sh":"a".repeat(64)}},
    1,parseSelected(approved),report.headCommit,report.snapshotId));
  const base=parseSelected(report);
  const read=(...files)=>parseSelected({...report,tests:files});
  assert.throws(()=>read(a,a));
  assert.throws(()=>read({...a,first:{...a.first,failed:2}}));
  assert.throws(()=>read({...a,diagnostics:{...a.diagnostics,failures:{assertion:2}}}));
  assert.throws(()=>read({...a,diagnostics:{...a.diagnostics,failures:{unknown:1}}}));
  assert.throws(()=>read({...a,second:null}));
  const check=(r,code=1)=>checkedReplay(r,code,base,base.headCommit,base.snapshotId);
  assert.deepEqual(check(report),base);
  assert.throws(()=>check(report,0));
  for (const patch of [{selectionId:"9".repeat(64)},{pythonPaths:["tests"]},{framework:"pytest"},
      {minTests:3},{image:"sha256:"+"f".repeat(64)},{fixtures:{"data.yaml":"7".repeat(64)}},
      {tests:[{...a,test:"tests/different.py"}]}]) assert.throws(()=>check({...report,...patch}));
});

test("incomplete or changing observations never contribute to totals",t=>{
  const {report}=setup(t);
  const original=report.tests[0];
  for (const state of ["changed","incomplete"]) {
    const changed={...original,status:"unverified",second:state==="changed"?original.second:null,
      diagnostics:{state,failures:{},next:[]}};
    const r=parseSelected({...report,status:"unverified",tests:[changed]});
    const result=summarizeSelected(r,"0".repeat(64),null,report);
    assert.equal(result.observedFiles,0);
    assert.equal(result.files[0].change,"unverified");
    assert.equal(result.files[0].observation,null);
  }
  const first={suiteId:"6".repeat(64),collected:1,failed:0,skipped:0};
  const pass={...original,status:"passed",first,second:first,diagnostics:{state:"repeated",failures:{},next:[]}};
  const r=parseSelected({...report,status:"passed",tests:[pass]});
  assert.equal(summarizeSelected(r,"0".repeat(64),null,report).files[0].change,"collectionChanged");
});

test("missing inputs require approval, plausible counts, eligible paths and commit binding",t=>{
  const {report}=setup(t);
  const a=report.tests[0];
  const match={path:"data/foo.yaml",kind:"fixture",count:1};
  const data=(missingInputs)=>({...report,diagnoseInputs:true,tests:[{...a,
    diagnostics:{...a.diagnostics,failures:{missingFile:1},missingInputs}}]});
  const base=parseSelected(data([match]));
  assert.throws(()=>parseSelected({...base,diagnoseInputs:undefined}));
  assert.throws(()=>parseSelected(data(undefined)));
  assert.throws(()=>parseSelected({...base,fixtures:{[match.path]:"b".repeat(64)}}));
  for (const patch of [{count:2},{count:0},{kind:"python"},{kind:"other"},{path:"../data.json"},
    {path:"tests/.secret/foo.yaml"},{path:"target/foo.json"},{path:"a".repeat(510)+".json"},
    {path:a.test,kind:"python"},{path:"input.env"},{text:"PRIVATE_MESSAGE"}]) {
    assert.throws(()=>parseSelected(data([{...match,...patch}])));
  }
  const head="a".repeat(40);
  assert.throws(()=>checkedReplay({...base,headCommit:head},1,base,head,base.snapshotId));
  const rerun=checkedReplay({...data([]),headCommit:head,selectionId:"8".repeat(64)},1,base,head,base.snapshotId);
  assert.equal(summarizeSelected(rerun,"9".repeat(64),head,base).files[0].change,"differentFailures");
});

test("original replay requires the exact approval, full repeated groups and matching verdict",t=>{
  const {report}=setup(t);
  const approved=parseSelected(report);
  const head="a".repeat(40),snapshot="3".repeat(64);
  const a=report.tests[0];
  const clean={suiteId:a.first.suiteId,collected:1,failed:0,skipped:0};
  const pass={...a,first:clean,second:clean,status:"passed",diagnostics:{state:"repeated",failures:{},next:[]}};
  const proof={baseCommit:report.headCommit,baseSnapshotId:report.snapshotId,files:[a.test],
    control:{tests:[a],selectionId:report.selectionId},
    original:{tests:[a],selectionId:"8".repeat(64)}};
  const candidate={...report,headCommit:head,snapshotId:snapshot,selectionId:"9".repeat(64),tests:[pass],testReplay:proof};
  const check=(r,code=1)=>checkedReplay(r,code,approved,head,snapshot,undefined,true);
  const result=summarizeSelected(check(candidate),"0".repeat(64),null,approved);
  assert.equal(result.testReplay.currentStatus,"passed");
  assert.equal(result.testReplay.original.failed,1);
  const inbox={repository:"sample/shop",reviewedCommit:head,previousCommit:approved.headCommit,
    generatedAt:new Date().toISOString(),warnings:[],behavior:"unverified",verifiedPatch:false,
    working:{tasks:[],findings:0,snapshotId:snapshot,changedFiles:0},autopilot:{tasks:[],findings:0}};
  const compact=prioritize(inbox,{...compareSelection(check(candidate),approved,"0".repeat(64),[a.test]),
    changedTests:[a.test]});
  assert.equal(compact.originalCommit,approved.headCommit);
  assert.equal(compact.reviewedCommit,head);
  assert.equal(compact.selected,"failed");
  assert.equal(compact.actions[0].source,"original");
  assert.equal(compact.actions[0].cases,1);
  assert.equal(compact.actions[1].reason,"changedTests");
  assert(!JSON.stringify(compact).includes("PRIVATE_"));
  assert.equal(result.status,"failed");
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  assert.throws(()=>parseSelected(candidate));
  assert.throws(()=>check({...candidate,status:"passed"},0));
  assert.throws(()=>check({...candidate,testReplay:undefined}));
  for (const patch of [
    {files:[]},{files:[a.test,a.test]},{files:["mathlib.py"]},{files:[".hidden/test.py"]},
    {baseCommit:head},{baseSnapshotId:snapshot},{original:undefined},{control:undefined},
    {control:{...proof.control,tests:[pass]}},{original:{...proof.original,selectionId:report.selectionId}},
    {original:{...proof.original,tests:[{...a,second:clean}]}},
    {original:{...proof.original,tests:[{...a,test:"tests/other.py"}]}},
  ]) assert.throws(()=>check({...candidate,testReplay:{...proof,...patch}}));
  const other={...clean,suiteId:"b".repeat(64)};
  const changed={...candidate,tests:[{...pass,first:other,second:other}]};
  assert.throws(()=>check(changed));
  const different=check({...changed,status:"unverified"},2);
  assert.equal(different.status,"unverified");
  const scheduled=compareSelection(different,approved,"0".repeat(64),[a.test]);
  assert.equal(scheduled.behavior,"unverified");
  assert.doesNotMatch(scheduled.results.files[0].next.join(" "),/rerun the original/);
  const fixed=check({...candidate,status:"passed",testReplay:{...proof,
    original:{...proof.original,tests:[pass]}}},0);
  assert.equal(compareSelection(fixed,approved,"0".repeat(64),[a.test]).behavior,"unverified");
  assert.throws(()=>compareSelection({...fixed,testReplay:{...fixed.testReplay,files:[]}},
    approved,"0".repeat(64),[a.test]));
});

test("selected failure locations require opt-in and stay scoped to the tested commit",async t=>{
  const {report,connect}=setup(t);
  const a=report.tests[0];
  const row={line:6,kind:"assertion",count:1};
  const data=lines=>({...report,failureLines:true,tests:[{...a,diagnostics:{...a.diagnostics,lines}}]});
  const approved=data([row]);
  const {call}=await connect(approved);
  const result=await call("alchemi_test_results");
  assert.deepEqual(result.structuredContent.files[0].locations,{commit:report.headCommit,lines:[row]});
  assert.throws(()=>parseSelected({...approved,failureLines:undefined}));
  assert.throws(()=>parseSelected(data(undefined)));
  for (const patch of [{line:0},{line:0.5},{line:2**22},{count:2},{count:0},
    {kind:"other"},{path:"PRIVATE_name"},{message:"PRIVATE_log"}])
    assert.throws(()=>parseSelected(data([{...row,...patch}])));
  const larger=lines=>{
    const f=data(lines).tests[0];
    const trial={...f.first,failed:2,collected:2};
    return parseSelected({...approved,tests:[{...f,first:trial,second:trial,
      diagnostics:{...f.diagnostics,failures:{assertion:2}}}]});
  };
  assert.throws(()=>larger([row,row]));
  assert.throws(()=>larger([row,{...row,line:5}]));
  larger([{...row,line:5},row]);
  const changed={...report.tests[0],status:"unverified",second:null,
    diagnostics:{state:"incomplete",failures:{},next:[],lines:[]}};
  assert.throws(()=>parseSelected({...approved,tests:[changed],status:"unverified"}));
  const rerun={...approved,headCommit:"a".repeat(40),snapshotId:"b".repeat(64),selectionId:"c".repeat(64)};
  const original={tests:approved.tests,selectionId:"d".repeat(64)};
  const replay={...rerun,testReplay:{baseCommit:report.headCommit,baseSnapshotId:report.snapshotId,
    files:[a.test],control:{selectionId:report.selectionId,tests:data([{...row,line:5}]).tests},original}};
  assert.throws(()=>checkedReplay(replay,1,approved,rerun.headCommit,rerun.snapshotId,undefined,true),
    /control did not reproduce/);
});

test("fixture comparisons reject invented recoveries, scope changes and unapproved inputs",t=>{
  const {report}=setup(t);
  const a=report.tests[0];
  const clean={suiteId:a.first.suiteId,collected:1,failed:0,skipped:0};
  const pass={...a,status:"passed",first:clean,second:clean,diagnostics:{state:"repeated",failures:{},next:[]}};
  const fixtures={"sample.yaml":"a".repeat(64)};
  const delta={nowPassing:1,nowFailing:0,stillFailing:0};
  const proof={selectionId:"8".repeat(64),fixtures,tests:[pass],changes:[delta]};
  const raw={...report,pythonPaths:["tests"],fixtureProbe:proof};
  const versions={"pkg/versions.env":"b".repeat(64)};
  const probe=parseSelected({...raw,fixtureProbe:{...proof,fixtures:versions}});
  assert.deepEqual(probe.fixtureProbe.fixtures,versions);
  const approved=parseSelected(raw);
  assert.throws(()=>parseSelected({...raw,status:"passed"}));
  assert.throws(()=>parseSelected({...raw,fixtures}));
  assert.throws(()=>parseSelected({...raw,pythonPaths:undefined}));
  for (const patch of [
    {fixtures:{}},{fixtures:{"a.sh":"1".repeat(64)}},{fixtures:{"a.env":"1".repeat(64)}},
    {fixtures:{"../sample.yaml":"1".repeat(64)}},{selectionId:report.selectionId},
    {changes:[]},{changes:[null]},{changes:[{...delta,nowPassing:2}]},{changes:[{...delta,nowFailing:1}]},
    {tests:[{...pass,test:"tests/fake.py"}]},{tests:[{...pass,first:{...clean,suiteId:"3".repeat(64)}}]},
    {tests:[a],changes:[{...delta,nowFailing:1}]},
  ]) assert.throws(()=>parseSelected({...raw,fixtureProbe:{...proof,...patch}}));
  const rerun=data=>checkedReplay(data,1,approved,approved.headCommit,approved.snapshotId);
  assert.deepEqual(rerun(raw),approved);
  assert.throws(()=>rerun({...raw,fixtureProbe:undefined}));
  assert.throws(()=>rerun({...raw,fixtureProbe:{...proof,fixtures:{"other.yaml":"a".repeat(64)}}}));
  const r=summarizeSelected(approved,"a".repeat(64),null);
  assert.equal(r.status,"failed");
  assert.equal(r.fixtureProbe.expanded.status,"passed");
  assert.deepEqual(r.files[0].fixtureProbe.change,delta);
  assert.equal(r.verifiedPatch,false);
  assert.ok(!JSON.stringify(r).includes("PRIVATE_"));
});

test("image tools stay bound to the approved Docker selection and agent replay",t=>{
  const {report,root}=setup(t);
  const pin="a".repeat(64),tools={"kit/bin/run":pin,"ops.sh":pin};
  const base=parseSelected({...report,pythonPaths:["tests"],imageTools:tools});
  const rerun=replaySelected(root,base,base.headCommit,base.snapshotId,"/socket");
  assert.deepEqual(JSON.parse(rerun.stdin).imageTools,tools);
  assert.deepEqual(summarizeSelected(base,pin,null).imageTools,tools);
  const missing=parseSelected({...base,status:"unverified",tests:[{test:base.tests[0].test,
    status:"unverified",first:null,second:null,diagnostics:{state:"incomplete",failures:{},next:[]}}]});
  const summary=summarizeSelected(missing,pin,null);
  assert.equal(summary.observedFiles,0);
  assert.match(summary.files[0].next.join(" "),/imageTools/);
  for (const update of [{backend:"macos-vm"},{pythonPaths:undefined},{imageTools:{}},
      {shellSources:{"ops.sh":pin}},{fixtures:{"kit/bin/run":pin}},
      {imageTools:Object.fromEntries(Array.from({length:9},(_,i)=>["bin/tool"+i,pin]))},
      ...["file","../bin/run","bin/.hidden","bin/app.py","src/a.json"].map(p=>({imageTools:{[p]:pin}}))])
    assert.throws(()=>parseSelected({...base,...update}));
  for (const imageTools of [undefined,{"bin/run":pin},{"kit/bin/run":"b".repeat(64),"ops.sh":pin}])
    assert.throws(()=>checkedReplay({...base,imageTools},1,base,base.headCommit,base.snapshotId));
});

test("numeric versions require a visible manifest fixture on replay",t=>{
  const {root,report}=setup(t);
  const pin="a".repeat(64), fixtures={"pkg/versions.env":pin};
  const approved=parseSelected({...report,pythonPaths:["tests"],fixtures});
  const m=JSON.parse(replaySelected(root,approved,approved.headCommit,approved.snapshotId,"/socket").stdin);
  assert.deepEqual(m.fixtures,fixtures);
  assert.throws(()=>parseSelected({...report,fixtures}));
  for (const path of [".env","pkg/subversions.env",".private/versions.env","other.env"])
    assert.throws(()=>parseSelected({...approved,fixtures:{[path]:pin}}));
});

test("package hooks retain their source role and VERSION needs manifest approval",t=>{
  const {root,report}=setup(t);
  const pin="a".repeat(64), hook="kit/hooks/pre-commit", version="kit/VERSION";
  const approved=parseSelected({...report,pythonPaths:["tests"],fixtures:{[version]:pin},
    shellSources:{[hook]:pin,"hooks/pre-push":pin}});
  const m=JSON.parse(replaySelected(root,approved,approved.headCommit,approved.snapshotId,"/socket").stdin);
  assert.deepEqual(m.shellSources,approved.shellSources);
  assert.deepEqual(m.fixtures,approved.fixtures);
  for(const patch of [{fixtures:{[hook]:pin}},{fixtures:{".git/VERSION":pin}},
    {pythonPaths:undefined,shellSources:undefined},
    ...["hooks/other",".git/hooks/pre-commit","kit/not-hooks/pre-push",version].map(p=>({shellSources:{[p]:pin}}))])
    assert.throws(()=>parseSelected({...approved,...patch}));
  const row=report.tests[0];
  const missing=(path,kind)=>parseSelected({...report,diagnoseInputs:true,tests:[{...row,
    diagnostics:{...row.diagnostics,failures:{missingFile:1},missingInputs:[{path,kind,count:1}]}}]});
  for (const kind of ["shellSource","executable","unsupported"]) missing(hook,kind);
  for (const kind of ["fixture","unsupported"]) missing(version,kind);
  assert.throws(()=>missing(hook,"fixture"));
  assert.throws(()=>missing(version,"shellSource"));
  assert.throws(()=>missing("hooks/unknown","shellSource"));
  assert.throws(()=>missing("kit/BADVERSION","fixture"));
});

test("case comparisons require the approved control and reconcile exchanges before ranking",t=>{
  const {root,report}=setup(t);
  const a=report.tests[0];
  const row=trial=>({...a,first:trial,second:trial});
  const first={...a.first,collected:2,failureId:"6".repeat(64)};
  const base=parseSelected({...report,tests:[row(first)]});
  const head="a".repeat(40),snapshot="3".repeat(64);
  const delta={nowPassing:1,nowFailing:1,stillFailing:0};
  const proof={baseCommit:base.headCommit,baseSnapshotId:base.snapshotId,files:[],
    control:{tests:base.tests,selectionId:base.selectionId},caseChanges:[delta]};
  const candidate={...base,headCommit:head,snapshotId:snapshot,selectionId:"9".repeat(64),
    tests:[row({...first,failureId:"4".repeat(64)})],testReplay:proof};
  const check=(patch={},mode="cases")=>checkedReplay({...candidate,testReplay:{...proof,...patch}},
    1,base,head,snapshot,undefined,mode);
  const valid=check();
  const summary=compareSelection(valid,base,"5".repeat(64),[]);
  assert.equal(summary.behavior,"failed");
  assert.deepEqual(summary.results.files[0].caseChange,delta);
  assert.equal(summary.results.verifiedPatch,false);
  const inbox={repository:"sample/shop",reviewedCommit:head,previousCommit:base.headCommit,
    generatedAt:new Date().toISOString(),warnings:[],behavior:"unverified",verifiedPatch:false,
    working:{tasks:[],findings:0,snapshotId:snapshot,changedFiles:0},autopilot:{tasks:[],findings:0}};
  const ranked=prioritize(inbox,{...summary,changedTests:[]});
  assert.equal(ranked.actions[0].reason,"nowFailing");
  assert.equal(ranked.actions[0].cases,1);
  assert.ok(ranked.actions.some(a=>a.reason==="nowPassing"));
  assert.ok(replaySelected(root,base,head,snapshot,"/socket","cases").args.includes("--compare-cases"));
  assert.throws(()=>check({},true));
  assert.throws(()=>check({caseChanges:undefined,control:undefined}));
  assert.throws(()=>check({control:undefined}));
  assert.throws(()=>check({control:{...proof.control,tests:candidate.tests}}));
  assert.throws(()=>check({files:[a.test]}));
  for (const caseChanges of [[],[null],[delta,delta],[{...delta,nowPassing:0}],[{...delta,nowFailing:2}],
    [{nowPassing:0,nowFailing:0,stillFailing:1}],[{...delta,positions:[0]}]])
    assert.throws(()=>check({caseChanges}));
});

test("agents can check input drift at the inbox commit without a runtime or private paths",async t=>{
  const {root,report,commit,connect,path}=setup(t);
  const approved={...report,pythonPaths:["tests","mathlib.py"],
    fixtures:{"sample.yaml":sha("count: 2\n")},shellSources:{"example.sh":sha("echo PRIVATE_BODY\n")}};
  writeFileSync(join(root,"example.sh"),"echo PRIVATE_CHANGED\n");
  const head=commit(4);
  const inbox=join(root,"..","inbox.json");
  const brief={version:1,repository:"example/app",head,base:null,generatedAt:new Date().toISOString(),
    verdict:"no-new-findings",behavior:"unverified",findings:0,blockers:0,verifiedPatch:false,tasks:[]};
  const save=patch=>writeFileSync(inbox,JSON.stringify({...brief,...patch}));
  save({});
  const {client,call,digest}=await connect(approved,["--inbox",inbox,"--inbox-repo",brief.repository]);
  const name="alchemi_test_inputs";
  assert.match(client.getInstructions(),/alchemi_test_inputs/);
  const result=await call(name);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/example\.sh|sample\.yaml|tests\/|report\.json/);
  const data=result.structuredContent;
  assert.equal(data.headCommit,head);
  assert.equal(data.baseCommit,report.headCommit);
  assert.equal(data.reportSha256,digest);
  assert.equal(data.matches,false);
  assert.equal(data.behavior,"unverified");
  assert.equal(data.verifiedPatch,false);
  assert.equal(data.shellSources.changed,1);
  assert.equal(data.fixtures.matched,1);
  for(const patch of [{paths:[]},{matches:true},{behavior:"passed"},{verifiedPatch:true},
      {headCommit:report.headCommit},{baseCommit:head},{reportSha256:"2".repeat(64)},
      {fixtures:data.imageTools},{shellSources:data.fixtures}])
    assert.throws(()=>checkInputReview({...data,...patch},1,head,digest,approved));
  assert.throws(()=>checkInputReview(data,0,head,digest,approved));
  assert.equal((await call(name,{showPaths:true})).isError,true);
  save({head:report.headCommit});
  assert.equal((await call(name)).structuredContent.matches,true);
  for(const patch of [{repository:"wrong/app"},{warnings:["stale"]},{verdict:"incomplete"},
    {generatedAt:new Date(0).toISOString()},{generatedAt:new Date(Date.now()+120000).toISOString()}]){
    save(patch);
    assert.equal((await call(name)).isError,true);
  }
  save({});
  writeFileSync(path,JSON.stringify(approved)+" ");
  assert.equal((await call(name)).isError,true);
});

test("package reports bind every role and grant no replay or scheduling",async t=>{
  const {root,report,connect}=setup(t);
  const pin="3".repeat(64), descriptor="kit/.codex-plugin/plugin.json";
  const fixtures={"kit/skills/check/SKILL.md":pin};
  const packageFiles={skills:sha("kit/skills"),[descriptor]:pin,"qa-fixtures/one.js":pin};
  const raw={...report,pythonPaths:["tests"],fixtures,packageFiles};
  const {call,digest}=await connect(raw,["--test-image",report.image,"--test-docker-socket","/unused.sock"]);
  const {structuredContent:summary}=await call("alchemi_test_results");
  assert.deepEqual(summary.packageFiles,packageFiles);
  assert.equal(summary.candidate,null);
  assert.equal((await call("alchemi_recheck_tests",{reportSha256:digest,candidate:raw.headCommit})).isError,true);
  assert.throws(()=>replaySelected(root,raw,raw.headCommit,raw.snapshotId,"/unused.sock"),/operator/);
  assert.throws(()=>checkedReplay(raw,1,raw,raw.headCommit,raw.snapshotId),/package/);
  const {approve}=await import("../../../tools/scheduled-selection.mjs");
  const bytes=Buffer.from(JSON.stringify(raw)+"\n");
  assert.throws(()=>approve(bytes,sha(bytes),report.image),/operator/);
  const zero={matched:0,changed:0,missing:0,invalid:0};
  const review={version:1,headCommit:raw.headCommit,baseCommit:raw.headCommit,reportSha256:digest,
    fixtures:{...zero,matched:1},shellSources:zero,imageTools:zero,packageFiles:{...zero,matched:3},
    matches:true,behavior:"unverified",verifiedPatch:false};
  assert.deepEqual(checkInputReview(review,0,raw.headCommit,digest,raw),review);
  for (const group of [undefined,zero])
    assert.throws(()=>checkInputReview({...review,packageFiles:group},0,raw.headCommit,digest,raw));
  for (const patch of [{backend:"rootless"},{pythonPaths:undefined},{fixtures:{}},{packageFiles:{}},
    {packageFiles:undefined,fixtures:packageFiles},{packageFiles:{...packageFiles,skills:sha("else/skills")}},
    {packageFiles:Object.fromEntries(Array.from({length:33},(_,i)=>["fixtures/"+i+".js",pin]))},
    ...[".env",".git/fixtures/a.js","target/fixtures/a.js","kit/.codex-plugin/other.json","app.js",
      "kit/skills","skills/skills","fixtures/"+"é".repeat(251)+".js"].map(p=>({packageFiles:{[p]:pin}}))])
    assert.throws(()=>parseSelected({...raw,...patch}));
});

test("JSON Lines require a manifest and remain eligible for missing fixture diagnostics",t=>{
  const {report}=setup(t);
  const path="data/events.jsonl",fixtures={[path]:sha("PRIVATE_stream")};
  const pythonPaths=["tests"];
  const pinned=parseSelected({...report,pythonPaths,fixtures});
  assert.deepEqual(pinned.fixtures,fixtures);
  assert.throws(()=>parseSelected({...pinned,pythonPaths:undefined}));
  assert.throws(()=>parseSelected({...pinned,fixtures:{"data/.hidden/events.jsonl":sha("bad")}}));
  const a=report.tests[0];
  const match={path,kind:"fixture",count:1};
  const data={...report,pythonPaths,diagnoseInputs:true,tests:[{...a,
    diagnostics:{...a.diagnostics,failures:{missingFile:1},missingInputs:[match]}}]};
  assert.deepEqual(parseSelected(data).tests[0].diagnostics.missingInputs,[match]);
  assert.throws(()=>parseSelected({...data,fixtures}));
});
