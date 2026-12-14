import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { setup } from "./selected-fixture.mjs";
import { checkedReplay, parseSelected, summarizeSelected } from "../dist/selected.js";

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

test("agents read a pinned local report without enabling a runtime",async t=>{
  const {connect,path,report}=setup(t);
  const {client,call,digest}=await connect();
  const names=(await client.listTools()).tools.map(tool=>tool.name);
  assert.match(client.getInstructions(),/alchemi_test_results/);
  assert.ok(names.includes("alchemi_test_results"));
  assert.ok(!names.includes("alchemi_recheck_tests"));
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
