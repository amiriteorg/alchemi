import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync,writeFileSync,mkdirSync,chmodSync,statSync} from "node:fs";
import {join,dirname} from "node:path";
import {execFileSync} from "node:child_process";
import {setup,sha,binary,file} from "./selected-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";

const encode=r=>JSON.stringify(r)+"\n";
const load=p=>JSON.parse(readFileSync(p));
function integration(t,live=false) {
  const f=setup(t);
  if(live) {
    mkdirSync(join(f.root,".claude-plugin"));
    writeFileSync(join(f.root,".claude-plugin/plugin.json"),'{"name":"PRIVATE_PLUGIN"}');
    writeFileSync(join(f.root,file),`import os, tempfile, unittest
from pathlib import Path
class Generated(unittest.TestCase):
    def test_create(self):
        self.assertIn("PRIVATE_PLUGIN",Path(".claude-plugin/plugin.json").read_text())
        self.assertEqual(tempfile.gettempdir(),"/fixtures")
`);
    f.report.headCommit=f.commit(2);
    f.report.snapshotId=JSON.parse(execFileSync(binary,["test-plan",f.root,"--head",f.report.headCommit,"--focus",file])).snapshotId;
  }
  const s=schedule(f);
  const {headCommit,snapshotId}=f.report;
  const image=live?process.env.ALCHEMI_PYTHON_IMAGE:f.report.image;
  const manifest={version:1,pythonPaths:["tests"],fixtures:{},packageFiles:{".claude-plugin/plugin.json":sha('{"name":"PRIVATE_PLUGIN"}')}};
  const socket=live?process.env.ALCHEMI_DOCKER_SOCKET:"/unused";
  const path=join(s.home,"integration.json");
  const receipt=join(s.home,".local/share/alchemi-integration/sample/shop.json");
  const plan={version:1,repository:"sample/shop",id:9,headCommit,snapshotId,image,framework:"unittest",
    generatedHelpers:true,manifest,tests:[{test:file,collected:1,suiteId:"1".repeat(64)}]};
  const save=(value=plan)=>{
    const bytes=encode(value);
    writeFileSync(path,bytes,{mode:0o600});
    return ["--repo","sample/shop","--id","9","--integration-plan",path,"--sha256",sha(bytes),
      "--sandbox-image",image,"--docker-socket",socket,"--generated-helpers","--package-files"];
  };
  const report={...f.report,generatedHelpers:true,diagnoseInputs:true,failureLines:true,...manifest,
    tests:[{...f.report.tests[0],diagnostics:{...f.report.tests[0].diagnostics,
      missingInputs:[],lines:[{line:7,count:1,kind:"assertion"}]}}]};
  const run=()=>[{code:1,report:structuredClone(report)}];
  const check=(fn=run,args=save())=>s.check(fn,args);
  const open=()=>f.connect(f.report,[...s.flags.slice(0,4),"--inbox-integration",receipt,"--integration-sha256",sha(encode(plan))]);
  return {f,s,plan,path,receipt,save,check,run,open,socket};
}

test("a separately pinned job retains repeated failures and reaches agents without a runtime",async t=>{
  const {plan,check,receipt,open,run}=integration(t);
  const result=await check(input=>{
    assert.equal(input.head,plan.headCommit);
    assert.equal(input.base,input.head);
    assert.deepEqual(Object.keys(input.env),["PATH"]);
    return run();
  });
  assert.equal(result.behavior,"failed");
  assert.equal(result.failed,1);
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  assert.equal(statSync(receipt).mode & 0o777,0o600);
  const {client,call}=await open();
  assert.ok(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const r=(await call("alchemi_inbox")).structuredContent;
  const inv=(await call("alchemi_test_inventory",{source:"integration"})).structuredContent;
  assert.deepEqual([inv.selectionStatus,inv.total,inv.failed,inv.missing],["failed",2,1,1]);
  assert.equal((await call("alchemi_test_inventory",{source:"scheduled"})).isError,true);
  assert.equal(r.integration.failed,1);
  assert.equal(r.integration.verifiedPatch,false);
  assert.equal(r.behavior,"unverified");
  const next=(await call("alchemi_next")).structuredContent;
  assert.equal(next.integration.status,"failed");
  assert.ok(next.actions.some(a=>a.source==="integration" && a.reason==="assertion" && a.line===7));
});

test("approval checks reject implicit privileges and changed revisions before fetching",async t=>{
  const {s,f,plan,path,receipt,save,check}=integration(t);
  const reject=async args=>{
    let called=false;
    const r=await check(()=>{called=true;},args);
    assert.equal(called,false);
    assert.equal(r.behavior,"unverified");
    assert.equal(load(receipt).head,null);
  };
  for (const change of [{repository:"sample/other"},{id:10},{headCommit:sha("x").slice(0,40)},
    {generatedHelpers:false},{tests:[...plan.tests,...plan.tests]},{tests:[]},{version:2},
    {manifest:{...plan.manifest,packageFiles:undefined}},
    {manifest:{...plan.manifest,packageFiles:{"app.js":sha("bad")}}},
    {manifest:{...plan.manifest,pythonPaths:["../outside"]}},{extra:"bad"}])
    await reject(save({...plan,...change}));
  await reject(save(f.report));
  await reject(save().slice(0,-1));
  await reject([...save(),"--generated-helpers"]);
  await reject(save().filter(a=>a!=="--generated-helpers"));
  // Unsupported CLI combinations fail before opening a default-branch job.
  let fetched=false;
  await assert.rejects(check(()=>{fetched=true;},[...save(),"--pr","3"]),/Incomplete contract/);
  assert.equal(fetched,false);
  const args=save();
  writeFileSync(path,encode(plan)+" ");
  await reject(args);
  save();
  chmodSync(path,0o644);
  await reject(args);
  chmodSync(path,0o600);
  const other=f.commit(4);
  const summary=join(dirname(s.inbox),"../summary.json");
  const scan=load(summary);
  scan.repositories[0].head=other;
  s.write(summary,scan);
  s.write(s.inbox,{...s.data,head:other});
  await reject(save());
});

test("the inbox independently checks the local commit against the approved snapshot",async t=>{
  const {check,run,plan,open}=integration(t);
  plan.snapshotId=sha("another snapshot");
  const rows=run();
  rows[0].report.snapshotId=plan.snapshotId;
  assert.equal((await check(()=>rows)).behavior,"failed");
  const {call}=await open();
  const inbox=(await call("alchemi_inbox")).structuredContent;
  assert.equal(inbox.integration,undefined);
  assert.equal((await call("alchemi_test_inventory",{source:"integration"})).isError,true);
  assert.ok(inbox.warnings.includes("integration-unavailable"));
});

test("invalid runs and rotated plans or scans replace previous results with an incomplete record",async t=>{
  const {s,run,check,receipt,save,plan}=integration(t);
  assert.equal((await check()).behavior,"failed");
  for (const mutate of [r=>r.code=0,r=>r.report.image="sha256:"+sha("bad"),
    r=>delete r.report.generatedHelpers,r=>delete r.report.packageFiles,r=>r.report.tests[0].test="tests/other.py",
    r=>r.report.snapshotId=sha("wrong"),r=>r.report.minTests=2,r=>r.report.pythonPaths=["src"]]) {
    const bad=run();
    mutate(bad[0]);
    assert.equal((await check(()=>bad)).behavior,"unverified");
    assert.equal(load(receipt).runs,undefined);
  }
  assert.equal((await check(()=>[])).behavior,"unverified");
  assert.equal((await check(()=>{
    save({...plan,snapshotId:sha("new approval")});
    return run();
  })).behavior,"unverified");
  assert.equal(load(receipt).head,null);
  const result=await check(()=>{
    s.write(s.inbox,{...s.data,generatedAt:"2020-01-01T00:00:00.000Z"});
    return run();
  });
  assert.equal(result.behavior,"unverified");
  assert.equal(load(receipt).head,null);
});

test("incomplete or skipped work stays unverified even when no failures are reported",async t=>{
  const {run,check,open,plan}=integration(t);
  const runs=run(),r=runs[0].report;
  const trial={suiteId:plan.tests[0].suiteId,collected:1,failed:0,skipped:1};
  r.status="unverified";
  runs[0].code=2;
  Object.assign(r.tests[0],{status:"unverified",first:trial,second:trial,
    diagnostics:{state:"repeated",failures:{},next:[],lines:[],missingInputs:[]}});
  const result=await check(()=>runs);
  assert.equal(result.behavior,"unverified");
  assert.equal(result.skipped,1);
  const {call}=await open();
  assert.equal((await call("alchemi_next")).structuredContent.integration.passed,0);
  const inventory=async()=> (await call("alchemi_test_inventory",{source:"integration"})).structuredContent;
  assert.equal((await inventory()).unverified,1);
  Object.assign(r.tests[0],{second:null,diagnostics:{state:"incomplete",failures:{},next:[]}});
  assert.equal((await check(()=>runs)).observedFiles,0);
  assert.equal((await inventory()).incomplete,1);
  assert.equal((await call("alchemi_inbox")).structuredContent.integration.status,"unverified");
});

test("a passing replacement collection cannot clear the scheduled gate",async t=>{
  const {run,check,open}=integration(t);
  const runs=run(),r=runs[0].report;
  const trial={suiteId:sha("different"),collected:1,failed:0,skipped:0};
  r.status="passed";
  runs[0].code=0;
  Object.assign(r.tests[0],{status:"passed",first:trial,second:trial,
    diagnostics:{state:"repeated",failures:{},next:[],lines:[],missingInputs:[]}});
  assert.equal((await check(()=>runs)).behavior,"unverified");
  const {call}=await open();
  const next=(await call("alchemi_next")).structuredContent;
  assert.equal(next.integration.status,"unverified");
  const inventory=(await call("alchemi_test_inventory",{source:"integration"})).structuredContent;
  assert.deepEqual([inventory.selectionStatus,inventory.passed,inventory.unverified],["unverified",0,1]);
  assert.ok(next.actions.some(a=>a.source==="integration" && a.reason==="different-collection"));
});

test("inbox checks the exact plan, all results, local snapshot and scan time on every read",async t=>{
  const {check,open,s,receipt}=integration(t);
  assert.equal((await check()).behavior,"failed");
  const record=load(receipt),{call}=await open();
  for(const mutate of [r=>r.id++,r=>r.behavior="passed",r=>r.plan.tests[0].collected++,
    r=>r.briefAt="2020-01-01T00:00:00.000Z",r=>r.generatedAt="2039-01-01T00:00:00.000Z",
    r=>r.runs=[],r=>r.runs[0].report.fixtures={"other.txt":sha("x")}]) {
    const copy=structuredClone(record);
    mutate(copy);
    s.write(receipt,copy);
    const inbox=(await call("alchemi_inbox")).structuredContent;
    assert.equal(inbox.integration,undefined);
    assert.ok(inbox.warnings.includes("integration-unavailable"));
    assert.equal(inbox.reviewedCommit,record.head);
  }
});

test("run two pinned files in independent Docker guests and publish only a complete result",
  {skip:process.env.ALCHEMI_INTEGRATION_MCP!=="1"},async t=>{
  const {plan,save,check,f,socket,open,receipt}=integration(t,true);
  const ctx={cwd:f.root,env:{PATH:process.env.PATH},binary};
  const files=[file,"tests/test_other.py"];
  plan.tests=files.map(test=>{
    const report=JSON.parse(execFileSync(binary,["run-tests",f.root,"--head",plan.headCommit,
      "--snapshot-id",plan.snapshotId,"--test",test,"--framework","unittest","--diagnose","--input-manifest",
      "--generated-helpers","--docker-socket",socket,"--sandbox-image",plan.image],{input:encode(plan.manifest)}));
    const {suiteId,collected}=report.tests[0].first;
    return {test,suiteId,collected};
  });
  const result=await check(({selected})=>selected(ctx),save());
  assert.equal(result.behavior,"passed",JSON.stringify(result));
  assert.equal(result.passed,2);
  assert.equal(load(receipt).runs.length,2);
  const {call}=await open();
  assert.equal((await call("alchemi_next")).structuredContent.integration.passed,2);
});
