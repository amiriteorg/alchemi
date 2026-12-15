import {test} from "node:test";
import assert from "node:assert/strict";
import {checkRust,parseRust,rustInvocation,summarizeRust} from "../dist/rust.js";

const digest="a".repeat(64),image="sha256:"+digest;
const plan={version:1,headCommit:"b".repeat(40),snapshotId:digest,image,
  package:"app",standalone:null,minTests:2,buildProfile:"large",
  inputs:["Cargo.lock","Cargo.toml","data.json","src/lib.rs"],fixtures:{"data.json":digest},
  attempts:[],reason:"notRun",behavior:"unverified"};
const row={stage:"complete",harnesses:1,passed:2,failed:0,ignored:0};
const pass={...plan,attempts:[row,row],reason:"repeatedPass",behavior:"passed"};

test("Rust rechecks recreate fixture pins and preserve the CLI verdict and scope",()=>{
  const flags=rustInvocation("/root",parseRust(plan));
  assert.equal(flags.allowReport,false);
  assert(flags.args.includes("--plan") && flags.args.includes("--large-build"));
  assert(flags.args.includes("--fixture=data.json="+digest));
  assert(!flags.args.includes("--docker-socket"));
  const rerun=rustInvocation("/root",parseRust(plan),"/socket");
  assert(rerun.allowReport && !rerun.args.includes("--plan"));
  assert.deepEqual(rerun.args.slice(-2),["--docker-socket","/socket"]);
  assert.deepEqual(checkRust(plan,0,pass,false),pass);
  assert.deepEqual(checkRust(pass,0,plan,true),pass);
  for (const [result,reason] of [[{failed:1},"testFailure"],[{ignored:1},"ignoredTests"],[{passed:1},"insufficientTests"]]) {
    const attempt={...row,...result},failed=reason==="testFailure";
    const run={...plan,attempts:[attempt,attempt],behavior:failed?"failed":"unverified",reason};
    assert.equal(checkRust(run,failed?1:2,plan,true).reason,reason);
    assert.throws(()=>checkRust(run,0,plan,true));
    assert.throws(()=>parseRust({...run,behavior:"passed",reason:"repeatedPass"}));
  }
  for(const stage of ["buildUnavailable","executionUnavailable","collectionUnavailable","runnerUnavailable"]) {
    const run={...plan,attempts:[{stage},{stage}],reason:stage};
    assert.equal(checkRust(run,2,plan,true).reason,stage);
  }
  const differing={...pass,reason:"inconsistentRuns",behavior:"unverified"};
  assert.equal(summarizeRust(parseRust(differing),digest,true).observed,undefined);
  for(const change of [{headCommit:"d".repeat(40)},{snapshotId:"b".repeat(64)},{buildProfile:undefined},
    {image:"sha256:"+"f".repeat(64)},{fixtures:{}},{minTests:1},{package:"lib"},{inputs:plan.inputs.slice(1)},
    {attempts:[]},{attempts:[row]},{attempts:[row,{...row,failed:1}]},{attempts:[row,{...row,signature:digest}]},
    {attempts:Array(2).fill({...row,passed:10000,failed:1})},{message:"PRIVATE"}])
    assert.throws(()=>checkRust({...pass,...change},0,plan,true));
  assert.throws(()=>checkRust(plan,0,plan,true));
  assert.throws(()=>checkRust(pass,0,plan,false));
});

test("Rust probes require two comparable pairs and an ordered subset of the planned lines",()=>{
  const probe={file:"src/lib.rs",lines:[3,17],attempts:[],returnedEarly:[]};
  const base={...plan,returnProbe:probe};
  const observed={...probe,attempts:[row,row],returnedEarly:[17]};
  const run={...base,attempts:[row,row],reason:"earlyReturnObserved",returnProbe:observed};
  assert.deepEqual(checkRust(run,2,base,true),run);
  for (const change of [{lines:[3,3]},{returnedEarly:[3,3]},{returnedEarly:[17,3]},{returnedEarly:[]},
    {returnedEarly:[4]},{attempts:[row]},{attempts:[]},{attempts:[row,{...row,passed:1}]},
    {file:"PRIVATE.rs"},{lines:[17,18,19]}])
    assert.throws(()=>checkRust({...run,returnProbe:{...observed,...change}},2,base,true));
  assert.throws(()=>checkRust({...pass,returnProbe:observed},0,base,true));
  const incomplete={...run,reason:"returnProbeIncomplete",returnProbe:{...observed,returnedEarly:[]}};
  assert.equal(checkRust(incomplete,2,base,true).behavior,"unverified");
});

test("Rust deadlines require a matching host budget and pair in a single phase",()=>{
  const hit={stage:"runnerDeadline",limitSeconds:240},missing={stage:"runnerUnavailable"};
  const original={...plan,attempts:[hit,hit],reason:"runnerDeadline"};
  const summary=raw=>summarizeRust(parseRust(raw),digest,false);
  const observed=summary(checkRust(original,2,plan,true));
  assert.deepEqual(observed.runnerDeadline,{phase:"original",limitSeconds:240});
  assert.equal(observed.observed,undefined);
  assert.match(observed.nextStep,/original runs reached the 240-second host deadline/);
  for (const limitSeconds of [undefined,0,60,241,"240",true])
    assert.throws(()=>summary({...original,attempts:[hit,{...hit,limitSeconds}]}));
  assert.throws(()=>summary({...original,attempts:[hit,{...hit,oomLimitMiB:6144}]}));
  assert.throws(()=>summary({...original,buildProfile:undefined}));
  assert.throws(()=>summary({...original,reason:"runnerUnavailable"}));
  assert.throws(()=>summary({...original,behavior:"passed"}));
  for (const attempts of [[missing,hit],[hit,row],[hit,missing]]) {
    assert.throws(()=>summary({...original,attempts}));
    const mixed=summary({...original,attempts,reason:"inconsistentRuns"});
    assert.equal(mixed.runnerDeadline,undefined);
    assert.doesNotMatch(mixed.nextStep,/deadline/);
  }
  const probe={file:"src/lib.rs",lines:[1],attempts:[hit,hit],returnedEarly:[]};
  const incomplete={...pass,behavior:"unverified",reason:"returnProbeIncomplete",returnProbe:probe};
  assert.deepEqual(summary(incomplete).runnerDeadline,{phase:"returnProbe",limitSeconds:240});
  const skipped={...row,ignored:1};
  const replay={...plan,reason:"ignoredTests",attempts:[skipped,skipped],
    ignoredReplay:{status:"inconclusive",attempts:[hit,hit]}};
  const result=summary(replay);
  assert.deepEqual(result.runnerDeadline,{phase:"ignoredReplay",limitSeconds:240});
  assert.equal(result.reason,"ignoredTests");
  assert.equal(result.observed.ignored,1);
  assert.match(result.nextStep,/expanded runs/);
  assert.throws(()=>summary({...replay,buildProfile:undefined}));
});

test("Rust memory evidence requires the pinned limit and two observations in the same build phase",()=>{
  const plain={stage:"buildUnavailable"},hit={...plain,oomLimitMiB:6144};
  const failed={...plan,attempts:[hit,hit],reason:"buildUnavailable"};
  const summary=raw=>summarizeRust(checkRust(raw,2,plan,true),digest,false);
  const observed=summary(failed);
  assert.deepEqual(observed.buildOom,{phase:"original",limitMiB:6144});
  assert.equal(observed.behavior,"unverified");
  assert.match(observed.nextStep,/6 GiB/);
  assert.match(observed.nextStep,/--lean-build/);
  const lean={...plan,buildProfile:"lean",snapshotId:"c".repeat(64)};
  const options=rustInvocation("/root",parseRust(lean),"/socket");
  assert(options.args.includes("--lean-build") && !options.args.includes("--large-build"));
  assert.equal(options.timeout,540000);
  const retry={...failed,buildProfile:"lean",snapshotId:lean.snapshotId};
  assert.throws(()=>checkRust(retry,2,plan,true));
  assert.throws(()=>parseRust({...lean,standalone:"src/main.rs",package:null}));
  assert.throws(()=>parseRust({...lean,buildProfile:"other"}));
  assert.throws(()=>parseRust({...retry,attempts:[hit,{...hit,oomLimitMiB:2048}]}));
  const evidence=summarizeRust(checkRust(retry,2,lean,true),digest,false);
  assert.deepEqual(evidence.buildOom,observed.buildOom);
  assert.doesNotMatch(evidence.nextStep,/--lean-build/);
  assert.match(evidence.nextStep,/rust-check --plan.*still needs rust-test/);
  assert.doesNotMatch(observed.nextStep,/rust-check/);
  for(const pair of [[plain,hit],[hit,plain],[plain,plain]]) {
    const single=summary({...failed,attempts:pair});
    assert.equal(single.buildOom,undefined);
    assert.doesNotMatch(single.nextStep,/GiB/);
  }
  for(const oomLimitMiB of [null,0,2048,6145,"6144",true])
    assert.throws(()=>summary({...failed,attempts:[hit,{...plain,oomLimitMiB}]}));
  for(const stage of ["executionUnavailable","collectionUnavailable","runnerUnavailable","complete"])
    assert.throws(()=>parseRust({...plan,attempts:Array(2).fill({...hit,stage}),reason:stage}));
  const probe={file:"src/lib.rs",lines:[1],attempts:[hit,hit],returnedEarly:[]};
  const incomplete={...pass,behavior:"unverified",reason:"returnProbeIncomplete",returnProbe:probe};
  const report=parseRust(incomplete);
  assert.deepEqual(summarizeRust(report,digest,false).buildOom,{phase:"returnProbe",limitMiB:6144});
  assert.throws(()=>parseRust({...incomplete,buildProfile:undefined}));
  assert.throws(()=>parseRust({...incomplete,returnProbe:{...probe,attempts:[hit]}}));
});

test("Rust build storage and memory observations repeat independently",()=>{
  const plain={stage:"buildUnavailable"},space={...plain,lowSpaceLimitMiB:3072};
  const both={...space,oomLimitMiB:6144};
  const summary=attempts=>summarizeRust(checkRust({...plan,reason:"buildUnavailable",attempts},2,plan,true),digest,false);
  for (const pair of [[space,both],[both,space],[both,both]]) {
    const r=summary(pair);
    assert.deepEqual(r.buildLowSpace,{phase:"original",limitMiB:3072});
    assert.equal(!!r.buildOom,pair.every(x=>x===both));
    assert.equal(r.behavior,"unverified");
    assert.match(r.nextStep,/1% free.*3 GiB/);
  }
  for (const pair of [[plain,space],[space,plain],[space,{...plain,oomLimitMiB:6144}]])
    assert.equal(summary(pair).buildLowSpace,undefined);
  for (const lowSpaceLimitMiB of [null,0,1024,3073,"3072",false])
    assert.throws(()=>summary([space,{...plain,lowSpaceLimitMiB}]));
  assert.throws(()=>parseRust({...plan,reason:"collectionUnavailable",
    attempts:Array(2).fill({...space,stage:"collectionUnavailable"})}));
});

test("ignored replay requires a distinct plan, matching expanded counts and the original gate",()=>{
  const approved={...plan,buildProfile:"release",ignoredReplay:{status:"notRun",attempts:[]}};
  const base={...row,passed:1,ignored:1};
  const replay={status:"passed",attempts:[row,row]};
  const run={...approved,reason:"ignoredTests",attempts:[base,base],ignoredReplay:replay};
  const flags=rustInvocation("/root",parseRust(approved),"/socket");
  assert(flags.args.includes("--release-build") && flags.args.includes("--check-ignored"));
  assert.equal(flags.timeout,1_020_000);
  assert.deepEqual(checkRust(run,2,approved,true),run);
  const summary=summarizeRust(parseRust(run),digest,false);
  assert.deepEqual(summary.ignoredReplay,replay);
  assert.equal(summary.behavior,"unverified");
  assert.match(summary.nextStep,/default suite/);
  const failure={...row,passed:1,failed:1};
  const failed={...run,reason:"ignoredReplayFailure",behavior:"failed",
    ignoredReplay:{status:"failed",attempts:[failure,failure]}};
  assert.deepEqual(checkRust(failed,1,approved,true),failed);
  assert.throws(()=>checkRust(failed,2,approved,true));
  assert.throws(()=>checkRust(run,2,{...plan,buildProfile:"release"},true));
  const unknown={...run,ignoredReplay:{...replay,status:"inconclusive"}};
  assert.equal(parseRust(unknown).ignoredReplay.status,"inconclusive");
  const hit={stage:"buildUnavailable",oomLimitMiB:6144};
  const oom=parseRust({...unknown,ignoredReplay:{status:"inconclusive",attempts:[hit,hit]}});
  assert.deepEqual(summarizeRust(oom,digest,true).buildOom,{phase:"ignoredReplay",limitMiB:6144});
  const low={stage:"buildUnavailable",lowSpaceLimitMiB:3072};
  const storage=parseRust({...unknown,ignoredReplay:{status:"inconclusive",attempts:[low,low]}});
  assert.deepEqual(summarizeRust(storage,digest,true).buildLowSpace,{phase:"ignoredReplay",limitMiB:3072});
  for (const change of [{behavior:"passed"},{minTests:3},{reason:"repeatedPass"},
    {returnProbe:{file:"src/lib.rs",lines:[1],attempts:[],returnedEarly:[]}},
    {ignoredReplay:approved.ignoredReplay},{ignoredReplay:failed.ignoredReplay},
    ...[[row],[base,base],[row,failure],...[{passed:1},{harnesses:2},{control:digest},{ignored:1}]
      .map(x=>Array(2).fill({...row,...x}))].map(attempts=>({ignoredReplay:{...replay,attempts}}))])
    assert.throws(()=>parseRust({...run,...change}));
});
