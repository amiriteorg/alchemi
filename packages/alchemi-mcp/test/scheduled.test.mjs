import {test} from "node:test";
import assert from "node:assert/strict";
import {mkdirSync,readFileSync,statSync} from "node:fs";
import {spawnSync} from "node:child_process";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {binary,setup,sha} from "./selected-fixture.mjs";
import {schedule} from "./scheduled-fixture.mjs";

test("scheduled results need a separate approved report and static brief",()=>{
  const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
  const brief=["--inbox","/brief.json","--inbox-repo","sample/shop"];
  const approval=["--test-report","/base.json","--test-report-sha256","1".repeat(64)];
  for (const flags of [brief,approval,[...brief,...approval]]) {
    const file=flags.length===8?"relative.json":"/selection.json";
    const child=spawnSync(process.execPath,[server,"--root","/project",...flags,"--inbox-selected",file],{encoding:"utf8"});
    assert.equal(child.status,2);
    assert.match(child.stderr,/--inbox-selected/);
  }
});

test("scheduled selections are bound to a single scan and never turn stale evidence into a pass",async t=>{
  const fixture=setup(t);
  const {report}=fixture;
  const f=schedule(fixture);
  let calls=0;
  const simulate=async({repository,head,base,env})=>{
    calls++;
    assert.equal(repository,"sample/shop");
    assert.equal(head,report.headCommit);
    assert.equal(base,report.headCommit);
    assert.deepEqual(Object.keys(env),["PATH"]);
    return {code:1,report,changedTests:[]};
  };
  const result=await f.check(simulate);
  assert.equal(result.behavior,"failed");
  assert.equal(calls,1);
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  const {call,client}=await f.open();
  assert.ok(!(await client.listTools()).tools.some(t=>t.name==="alchemi_recheck_tests"));
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const accepted=await read();
  assert.equal(accepted.behavior,"unverified");
  assert.equal(accepted.selected.behavior,"failed");
  assert.equal(accepted.selected.results.failed,1);
  assert.deepEqual(accepted.selected.results.files[0].failures,{assertion:1});
  const inventory=()=>call("alchemi_test_inventory",{source:"scheduled",directory:"tests"});
  const inv=(await inventory()).structuredContent;
  assert.deepEqual([inv.selectionStatus,inv.total,inv.failed,inv.missing],["failed",2,1,1]);
  assert.equal((await call("alchemi_test_inventory",{})).isError,true);
  const saved=JSON.parse(readFileSync(f.file));
  for (const change of [{head:"a".repeat(40)},{approvalSha256:"1".repeat(64)},
      {briefAt:"2001-01-01T00:00:00.000Z"},{behavior:"passed"},{repository:"sample/other"},
      {generatedAt:"2100-01-01T00:00:00.000Z"},{pull:{}},{report:{...report,fixtures:{"a.txt":sha("x")}}}]) {
    f.write(f.file,{...saved,...change});
    const rejected=await read();
    assert.equal((await inventory()).isError,true);
    const compact=(await call("alchemi_next")).structuredContent;
    assert.equal(compact.selected,undefined);
    assert.equal(compact.actions[0].reason,"refresh");
    assert.equal(rejected.selected,undefined);
    assert.ok(rejected.warnings.includes("selected-unavailable"));
  }
  for(const [key,value] of [["--sha256","1".repeat(64)],["--id","11"],["--sandbox-image","sha256:"+"2".repeat(64)]]) {
    const args=f.args.slice();
    args[args.indexOf(key)+1]=value;
    assert.equal((await f.check(simulate,args)).behavior,"unverified");
  }
  assert.equal(calls,1);
  const changed=await f.check(async request=>{
    f.write(f.inbox,{...f.data,head:"b".repeat(40)});
    return simulate(request);
  });
  assert.equal(changed.behavior,"unverified");
  assert.equal(JSON.parse(readFileSync(f.file)).report,undefined);
});

test("PR selection follows both static reports and cannot be reused for a different target",async t=>{
  const fixture=setup(t);
  const base=fixture.headCommit,head=fixture.commit(4);
  const f=schedule(fixture,fixture.report,head);
  const share=join(f.home,".local/share");
  const root=join(share,"alchemi/sample");
  const dir=join(root,"latest");
  const folder=join(dir,"pulls/repo-9/pr-7/repo-9");
  mkdirSync(join(dir,"pulls/repo-9/pr-7"),{recursive:true});
  const inventory=(output,args)=>{
    const child=spawnSync(binary,["ci",fixture.root,"--head",head,...args,"--output",output]);
    assert.ok([0,1].includes(child.status),child.stderr.toString());
    const r=JSON.parse(readFileSync(join(output,"review.json")));
    return {verdict:r.verdict,behavior:r.behavior,findings:r.findings.length,
      blockers:r.findings.filter(f=>f.priority==="blocker").length};
  };
  const full=inventory(folder,["--nightly"]);
  const changes=inventory(join(folder,"changes"),["--base",base]);
  const pull={number:7,id:80,repositoryId:9,draft:false,target:base,newBlockers:changes.blockers};
  const inbox="pulls/inbox/shop/pr-7.json";
  const request={...full,head,base,number:7,id:80,target:base,draft:false,changes,inbox};
  const at=new Date().toISOString();
  const brief={...f.data,...full,head,base,pull,tasks:[],generatedAt:at,
    comparison:changes.verdict,newFindings:changes.findings};
  mkdirSync(join(dir,"pulls/inbox/shop"),{recursive:true});
  f.write(join(dir,inbox),brief);
  f.write(join(dir,"summary.json"),{version:1,org:"sample",repositories:[{name:"shop",id:9,head:base,verdict:"review"}],
    pulls:{exitCode:1,projects:[{name:"shop",id:9,requests:[request]}]}});
  const status=join(root,"status.json");
  f.write(status,{...JSON.parse(readFileSync(status)),pulls:1,finishedAt:at});
  const result=spawnSync(binary,["test-plan",fixture.root,"--head",head,"--focus",fixture.report.tests[0].test]);
  const report={...fixture.report,headCommit:head,snapshotId:JSON.parse(result.stdout).snapshotId,selectionId:"8".repeat(64)};
  const flags=[...f.args,"--pr","7"];
  let calls=0;
  const simulate=async input=>{
    calls++;
    assert.equal(input.head,head);
    return {report,code:1,changedTests:[]};
  };
  const job=await f.check(simulate,flags);
  assert.equal(job.behavior,"failed",JSON.stringify(job));
  const file=join(share,"alchemi-selected/sample/pulls/tests/shop/pr-7.json");
  assert.equal(statSync(file).mode&0o777,0o600);
  const {call}=await fixture.connect(fixture.report,["--inbox",join(dir,inbox),"--inbox-repo","sample/shop","--inbox-selected",file]);
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  assert.equal((await read()).selected.results.headCommit,head);
  f.write(join(dir,inbox),{...brief,pull:{...pull,target:"f".repeat(40)}});
  assert.equal((await read()).selected,undefined);
  assert.equal((await f.check(simulate,flags)).stage,"inventory");
  assert.equal(calls,1);
});

test("a passing fixture experiment never clears the scheduled failure or authorizes another pin",async t=>{
  const fixture=setup(t);
  const a=fixture.report.tests[0];
  const clean={suiteId:a.first.suiteId,collected:1,failed:0,skipped:0};
  const pass={...a,status:"passed",first:clean,second:clean,diagnostics:{state:"repeated",failures:{},next:[]}};
  const probe={selectionId:"8".repeat(64),fixtures:{"sample.yaml":sha("count: 2\n")},
    tests:[pass],changes:[{nowPassing:1,nowFailing:0,stillFailing:0}]};
  const report={...fixture.report,pythonPaths:["tests"],fixtureProbe:probe};
  const f=schedule(fixture,report);
  const result=await f.check(async()=>({code:1,report,changedTests:[]}));
  assert.equal(result.behavior,"failed");
  const {call}=await f.open();
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  const accepted=await read();
  assert.equal(accepted.selected.behavior,"failed");
  assert.equal(accepted.selected.results.fixtureProbe.expanded.passed,1);
  assert.deepEqual(accepted.selected.results.files[0].fixtureProbe.change,probe.changes[0]);
  const next=async()=> (await call("alchemi_next")).structuredContent;
  const compact=await next();
  assert.equal(compact.selected,"failed");
  assert.equal(compact.behavior,"unverified");
  assert.equal(compact.actions[0].reason,"assertion");
  assert.equal(compact.actions[1].reason,"nowPassing");
  assert.equal(compact.actions[1].source,"fixtureProbe");
  const saved=JSON.parse(readFileSync(f.file));
  for (const patch of [{fixtures:{"sample.yaml":sha("different")}},{changes:[null]}]){
    f.write(f.file,{...saved,report:{...report,fixtureProbe:{...probe,...patch}}});
    const rejected=await read();
    assert.equal(rejected.selected,undefined);
    assert.ok(rejected.warnings.includes("selected-unavailable"));
  }
});

test("next keeps independent path and line counts, ranks matches and limits disclosure",async t=>{
  const fixture=setup(t);
  const a=fixture.report.tests[0];
  const missingInputs=[1,4,2,3].map((count,i)=>({path:i+".json",kind:"fixture",count}));
  const lines=[{line:2,kind:"missingFile",count:1},{line:5,kind:"missingFile",count:8}];
  const trial={...a.first,collected:12,failed:11,skipped:1,failureId:sha("eleven")};
  const diagnostics={...a.diagnostics,failures:{missingFile:11},lines,missingInputs};
  const report={...fixture.report,status:"unverified",diagnoseInputs:true,failureLines:true,
    tests:[{...a,status:"unverified",first:trial,second:trial,diagnostics}]};
  const f=schedule(fixture,report);
  const result=await f.check(async()=>({code:2,report,changedTests:[]}));
  assert.equal(result.behavior,"unverified");
  const {call}=await f.open();
  const r=(await call("alchemi_next")).structuredContent;
  assert.equal(r.selected,"unverified");
  assert.equal(r.verifiedPatch,false);
  const first=r.actions[0];
  assert.equal(first.cases,11);
  assert.equal(first.line,5);
  assert.equal(first.lineCases,8);
  assert.equal(first.omittedInputs,1);
  assert.deepEqual(first.inputMatches.map(m=>m.count),[4,3,2]);
  assert.match(first.inputMatches[0].suggestion,/SHA-256/);
  assert.ok(r.actions.some(a=>a.reason==="skipped"));
});
