import {autopilotConnection,readAutopilot} from "../dist/autopilot.js";
import {fingerprint} from "../dist/fingerprint.js";
import {brief,writeBrief} from "../../../tools/agent-brief.mjs";
import {pullBrief} from "../../../tools/github-pulls.mjs";
import test from "node:test";
import assert from "node:assert/strict";
import {execFileSync,spawnSync} from "node:child_process";
import {mkdirSync,readFileSync,realpathSync,statSync,symlinkSync,unlinkSync,writeFileSync} from "node:fs";
import {join,dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {binary,setup,sha} from "./selected-fixture.mjs";

const tool=fileURLToPath(new URL("../../../tools/alchemi-agent",import.meta.url));
const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const env={PATH:process.env.PATH,ALCHEMI_GITHUB_TOKEN:"PRIVATE_TOKEN"};
const run=(cwd,...args)=>spawnSync(tool,args,{cwd,encoding:"utf8",env,timeout:30000});
const encode=r=>JSON.stringify(r)+"\n";
function reportPins(root,report) {
  const pin=(flag,name,data)=>{
    const file=join(dirname(root),name),bytes=encode(data);
    writeFileSync(file,bytes);
    return [flag,sha(bytes)+"="+file];
  };
  const test=(name,data)=>pin("--test-evidence",name,data);
  const compare=(name,afterId)=>{
    const {headCommit,snapshotId,framework,backend,minTests,fixtures,image,selectionId,status}=report;
    const before={image,selectionId,status};
    const after={image:"sha256:"+sha(afterId),selectionId:sha(afterId),status};
    const same={passed:0,failed:1,skipped:0},empty={passed:0,failed:0,skipped:0};
    const transitions={fromPassed:empty,fromFailed:same,fromSkipped:empty};
    const file=report.tests[0];
    return pin("--python-comparison",name,{version:1,kind:"pythonImageComparison",headCommit,snapshotId,
      framework,backend,minTests,fixtures,extendedImageCheck:false,diagnoseInputs:false,pytestAsyncio:false,
      failureLines:false,pythonRoot:null,pythonPaths:null,imageTools:{},packageFiles:{},shellSources:{},
      before,after,status,verifiedPatch:false,files:[{test:file.test,before:file,after:file,transitions}],
      comparisonId:fingerprint("python-image-comparison/v1",headCommit,selectionId,after.selectionId)});
  };
  const first=test("one file=1.json",report);
  const second=test("two.json",{...report,selectionId:sha("second"),tests:[{...report.tests[0],test:"tests/test_other.py"}]});
  const pair=compare("pair.json","after");
  return {first,second,pair,all:[...first,...second,...pair,...compare("pair2.json","other")]};
}
function failed(r) {
  assert.equal(r.status,2,r.stderr);
  assert.equal(r.stdout,"");
  assert.doesNotMatch(r.stderr,/PRIVATE_|\.js:\d+/);
}
async function connect(t,options) {
  const client=new Client({name:"setup-test",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({...options,stderr:"pipe"}));
  const tools=(await client.listTools()).tools;
  assert.ok(tools.every(tool=>tool.annotations.readOnlyHint));
  assert.ok(!tools.some(tool=>tool.name==="alchemi_recheck_tests"));
  return (name,args={})=>client.callTool({name,arguments:args});
}

test("setup verifies a real diff and emits only a working read-only configuration",async t=>{
  const {root}=setup(t);
  writeFileSync(join(root,"private.ts"),"debugger; // PRIVATE_SOURCE");
  const output=run(root);
  assert.equal(output.status,0,output.stderr);
  assert.doesNotMatch(output.stdout+output.stderr,/PRIVATE_|private.ts/);
  const config=JSON.parse(output.stdout);
  const options={command:process.execPath,args:[server,"--root",realpathSync(root)]};
  assert.deepEqual(config,{mcpServers:{alchemi:options}});
  const call=await connect(t,options);
  const result=await call("alchemi_check_diff");
  assert.equal(result.structuredContent.findings[0].location.file,"private.ts");
  const codex=run(dirname(root),"--root",root,"--format","codex");
  assert.equal(codex.status,0,codex.stderr);
  assert.equal(codex.stdout,'[mcp_servers.alchemi]\ncommand = '+JSON.stringify(process.execPath)+'\nargs = '+JSON.stringify(options.args)+'\n');
});

test("setup keeps files private, refuses overwrites, in-tree outputs, ambiguous options and runtime flags",t=>{
  const {root}=setup(t);
  const parent=dirname(root),out=join(parent,"client config.json");
  const ok=run(root,"--output",out);
  assert.equal(ok.status,0,ok.stderr);
  assert.equal(ok.stdout,"");
  assert.equal(statSync(out).mode & 0o777,0o600);
  const original=readFileSync(out);
  const alias=join(parent,"linked");
  symlinkSync(root,alias);
  for (const flags of [["--output",out],["--output",join(root,"config")],["--output",join(alias,"config")],
    ["--test-report",out],["--test-report-sha256",sha(original)],["--docker-socket","/unused"],
    ["--format","json","--format","codex"],["--binary","/PRIVATE_SERVER"],["--format","sh"],
    ["--root",join(root,"tests")],["--root",parent],["--handoff","relative"],["--output","relative"]])
    failed(run(root,...flags));
  assert.deepEqual(readFileSync(out),original);
  assert.throws(()=>statSync(join(root,"config")),/ENOENT/);
});

function handoffs(t,cargo=false) {
  const {root,headCommit,commit,report}=setup(t);
  if (cargo) {
    mkdirSync(join(root,"src"));
    writeFileSync(join(root,"src/lib.rs"),"#[test] #[ignore] fn optional() {}");
    writeFileSync(join(root,"Cargo.toml"),'[package]\nname="shop"\nversion="0.1.0"\nedition="2024"\n');
    writeFileSync(join(root,"Cargo.lock"),'version=4\n[[package]]\nname="shop"\nversion="0.1.0"\n');
  }
  const head=cargo?commit(4):headCommit;
  const parent=dirname(root),current=join(parent,"current review");
  const git=(...args)=>execFileSync("git",args,{cwd:root,env});
  git("config","remote.origin.url","git@github.com:Sample/Shop.git");
  function deliver(id,at=new Date().toISOString(),approval) {
    const dir=join(parent,"delivery-"+id+(approval?"-selected":""));
    for(const folder of ["metadata","agents","files"]) mkdirSync(join(dir,folder),{recursive:true});
    const save=(path,data)=>{
      const bytes=encode(data);writeFileSync(join(dir,path),bytes);
      return sha(bytes);
    };
    const repository="sample/shop",identity={repository,id,head};
    const review={version:1,repository,head,base:null,generatedAt:at,verdict:"no-new-findings",
      behavior:"unverified",findings:0,blockers:0,verifiedPatch:false,tasks:[]};
    const result={version:1,kind:"contract",...identity,behavior:"failed",reviewedAt:at,
      generatedAt:at,image:"sha256:"+sha("image"),contractSha256:sha("spec"),total:1,
      failed:1,failures:["price case 1"],passed:[]};
    const brief=save("agents/shop.json",review),tests=save("shop.json",result);
    const filesSha256=save("files/shop.json",{version:1,...identity,briefSha256:sha(JSON.stringify(review)),
      testsSha256:sha(JSON.stringify(result)),findings:[],examples:[]});
    const entry={...identity,verdict:review.verdict,behavior:"failed",total:1,failed:1,filesSha256};
    if (approval) {
      mkdirSync(join(dir,"selected"));
      const replay={...report,selectionId:sha("replay"),testReplay:{
        baseCommit:head,baseSnapshotId:report.snapshotId,files:[],
      }};
      const receipt={version:1,kind:"selection",...identity,behavior:"failed",briefAt:at,
        reviewedAt:at,generatedAt:at,approvalSha256:approval,code:1,report:replay,
        changedTests:[],replayOriginal:true};
      entry.selection={behavior:"failed",approvalSha256:approval,receiptSha256:save("selected/shop.json",receipt),
        files:1,changedTestFiles:0};
    }
    save("metadata/heads.json",{[repository]:{head,id}});
    save("metadata/summary.json",{version:1,scope:"handoff",generatedAt:at,embeddedPython:false,
      digests:{brief,tests},repositories:[entry],exitCode:1});
    symlinkSync(dir,current);
    return dir;
  }
  return {root,head,commit,git,current,deliver,report};
}

test("a real failure reaches the agent and a replacement project cannot inherit the connection",async t=>{
  const {root,current,deliver,head}=handoffs(t);
  deliver(9);
  const result=run(root,"--handoff",current);
  assert.equal(result.status,0,result.stderr);
  assert.doesNotMatch(result.stdout+result.stderr,/price case|PRIVATE_|delivery-9/);
  const options=JSON.parse(result.stdout).mcpServers.alchemi;
  assert.deepEqual(options.args,[server,"--root",realpathSync(root),"--inbox-repo","sample/shop",
    "--inbox-handoff",current,"--handoff-id","9"]);
  const call=await connect(t,options);
  const before=await call("alchemi_inbox");
  assert.equal(before.structuredContent.scheduled.failed,1);
  assert.equal(before.structuredContent.reviewedCommit,head);
  unlinkSync(current);
  deliver(10);
  assert.equal((await call("alchemi_next")).isError,true);
  assert.equal((await call("alchemi_inbox")).isError,true);
});

test("operator reports travel with a handoff without replacing its scheduled failure",async t=>{
  const {root,report,deliver,current}=handoffs(t);
  deliver(9);
  const {all}=reportPins(root,report);
  const flags=["--handoff",current,...all];
  const result=run(root,...flags);
  assert.equal(result.status,0,result.stderr);
  const call=await connect(t,JSON.parse(result.stdout).mcpServers.alchemi);
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  assert.equal((await inbox()).scheduled.failed,1);
  assert.equal((await inbox()).operatorTests.failed,2);
  writeFileSync(join(dirname(root),"pair.json"),"PRIVATE_TEXT");
  failed(run(root,...flags));
  const r=await inbox();
  assert.equal(r.scheduled.failed,1);
  assert.equal(r.operatorTests.failed,2);
  assert.equal(r.pythonComparisons,undefined);
  assert.ok(r.warnings.includes("python-comparisons-unavailable"));
});

test("a pending Rust approval connects to independent evidence without granting a Rust tool",async t=>{
  const {root,current,deliver}=handoffs(t);
  const dir=deliver(9);
  const path=join(dir,"metadata/summary.json");
  const summary=JSON.parse(readFileSync(path));
  const publish=rust=>{
    summary.repositories[0].rust=rust;
    summary.exitCode=2;
    writeFileSync(path,encode(summary));
  };
  const pending={behavior:"unverified",approvalRequired:true};
  publish(pending);
  const args=["--handoff",current];
  const result=run(root,...args);
  assert.equal(result.status,0,result.stderr);
  assert.match(result.stderr,/Rust approval/);
  assert.doesNotMatch(result.stdout,/--rust-|--.*socket|PRIVATE_/);
  const options=JSON.parse(result.stdout).mcpServers.alchemi;
  const call=await connect(t,options);
  const inbox=(await call("alchemi_inbox")).structuredContent;
  assert.equal(inbox.scheduled.failed,1);
  assert.equal(inbox.rust,undefined);
  assert.ok(inbox.warnings.includes("rust-approval-required"));
  const next=(await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  assert.equal(next.rust,undefined);
  assert.ok(next.warnings.includes("rust-approval-required"));
  assert.ok(next.actions.some(a=>a.suggestion.includes("Rust approval")));
  failed(run(root,...args,"--rust-report",join(dir,"shop.json"),"--rust-report-sha256",sha("old")));
  for (const invalid of [{behavior:"unverified"},{...pending,approvalRequired:false},
      {...pending,receiptSha256:sha("bad")},{...pending,approvalRequired:1}]) {
    publish(invalid);
    failed(run(root,...args));
  }
  publish({behavior:"unverified",approvalSha256:sha("new"),receiptSha256:sha("receipt")});
  const rotated=(await call("alchemi_inbox")).structuredContent;
  assert.equal(rotated.rust,undefined);
  assert.ok(rotated.warnings.includes("rust-unavailable"));
  failed(run(root,...args));
});

test("setup validates inconclusive Rust replays and independently checks the approved profile",t=>{
  const {root,head,current,deliver}=handoffs(t,true);
  const at=new Date().toISOString(),dir=deliver(9,at);
  const path=join(dir,"metadata/summary.json"),summary=JSON.parse(readFileSync(path));
  const plan=execFileSync(binary,["rust-test",root,"--head",head,"--package","shop","--lean-build",
    "--check-ignored","--sandbox-image","sha256:"+sha("image"),"--plan"]);
  const approval=join(dirname(root),"approved.json"),approvalSha256=sha(plan);
  writeFileSync(approval,plan,{mode:0o600});
  const args=["--handoff",current,"--rust-report",approval,"--rust-report-sha256",approvalSha256];
  const {snapshotId,minTests,buildProfile}=JSON.parse(plan);
  mkdirSync(join(dir,"rust"));
  const publish=report=>{
    const bytes=encode({version:1,kind:"rust",repository:"sample/shop",id:9,head,briefAt:at,
      reviewedAt:at,generatedAt:at,approvalSha256,behavior:"unverified",code:2,report});
    writeFileSync(join(dir,"rust/shop.json"),bytes);
    summary.repositories[0].rust={behavior:"unverified",approvalSha256,receiptSha256:sha(bytes)};
    summary.exitCode=2;
    writeFileSync(path,encode(summary));
  };
  const low={stage:"buildUnavailable",lowSpaceLimitMiB:3072};
  const skipped={stage:"complete",harnesses:1,passed:0,failed:0,ignored:1};
  const replay={snapshotId,minTests,buildProfile,attempts:[skipped,skipped],reason:"ignoredTests",
    ignoredReplay:{status:"inconclusive",attempts:[low,low]}};
  for (const report of [replay,{...replay,reason:"buildUnavailable",attempts:[low,low],
    ignoredReplay:{status:"notRun",attempts:[]}}]) {
    publish(report);
    const config=run(root,...args);
    assert.equal(config.status,0,config.stderr);
    assert.doesNotMatch(config.stdout,/socket|--rust-image/);
  }
  // Both profiles have the same limits. The receipt still needs its own plan.
  publish({...replay,buildProfile:"large"});
  failed(run(root,...args));
  publish(replay);
  failed(run(root,"--handoff",current));
  failed(run(root,...args.slice(0,-1),sha("wrong")));
});

test("a selected suite requires a separate private approval and a matching local snapshot",async t=>{
  const {root,current,deliver,report}=handoffs(t);
  const path=join(dirname(root),"approved.json"),bytes=encode(report);
  writeFileSync(path,bytes);
  deliver(9,undefined,sha(bytes));
  const args=["--handoff",current];
  failed(run(root,...args));
  args.push("--test-report",path,"--test-report-sha256");
  failed(run(root,...args,sha("wrong")));
  const result=run(root,...args,sha(bytes));
  assert.equal(result.status,0,result.stderr);
  assert.doesNotMatch(result.stdout+result.stderr,/PRIVATE_/);
  const call=await connect(t,JSON.parse(result.stdout).mcpServers.alchemi);
  const read=async()=> (await call("alchemi_inbox")).structuredContent;
  assert.equal((await read()).selected.behavior,"failed");
  const inv=()=>call("alchemi_test_inventory",{source:"scheduled"});
  assert.equal((await inv()).structuredContent.failed,1);
  writeFileSync(path,encode({...report,snapshotId:sha("other")}));
  assert.equal((await inv()).isError,true);
  const changed=await read();
  assert.equal(changed.selected,undefined);
  assert.equal(changed.scheduled.failed,1);
  assert.ok(changed.warnings.includes("selected-unavailable"));
});

test("setup refuses stale generations, missing approvals, damaged receipts and checkout mismatches",t=>{
  const {root,git,commit,current,deliver}=handoffs(t);
  const check=(...args)=>failed(run(root,"--handoff",current,...args));
  deliver(8,"2020-01-01T00:00:00.000Z");
  check();
  unlinkSync(current);
  const dir=deliver(9);
  check("--test-report",join(dir,"shop.json"),"--test-report-sha256",sha("bad"));
  git("config","remote.origin.url","https://github.com/sample/other.git");
  check();
  git("config","remote.origin.url","https://github.com/sample/shop.git");
  const path=join(dir,"shop.json"),original=readFileSync(path);
  writeFileSync(path,"{}\n");
  check();
  writeFileSync(path,original);
  commit(13);
  check();
});

function hourly(t) {
  const {root,headCommit,commit,report}=setup(t);
  const home=dirname(root),reports=join(home,".local/share/alchemi/sample");
  const latest=join(reports,"latest");
  mkdirSync(reports,{recursive:true});
  const git=(...args)=>execFileSync("git",args,{cwd:root,env});
  git("config","remote.origin.url","git@github.com:Sample/Shop.git");
  const run=(...flags)=>spawnSync(tool,["--autopilot",...flags],{cwd:root,encoding:"utf8",
    env:{...env,HOME:home},timeout:30000});
  const row={head:headCommit,name:"Shop",verdict:"review",behavior:"unverified",findings:1,blockers:0};
  const full={findings:[{rule:"quality.empty-catch",file:"app.ts",line:4,priority:"review"}]};
  let index=0;
  function publish(value=row) {
    const dir=join(reports,"scan-"+(++index));
    mkdirSync(dir);
    writeBrief(dir,"sample",value,full);
    if (index>1) unlinkSync(latest);
    symlinkSync(dir,latest);
    return join(dir,"agents/shop.json");
  }
  return {root,home,git,commit,run,publish,latest,row,full,report};
}

test("local JSON and Codex setup verify each report and reject mixed revisions or ambiguous flags",async t=>{
  const {root,report,commit}=setup(t),{first,pair,all}=reportPins(root,report);
  const result=run(root,...all);
  assert.equal(result.status,0,result.stderr);
  assert.doesNotMatch(result.stdout+result.stderr,/PRIVATE_|--test-report|--test-candidate|socket/);
  const opts=JSON.parse(result.stdout).mcpServers.alchemi;
  assert.deepEqual(opts.args.slice(3),all);
  const codex=run(root,"--format","codex",...all);
  assert.equal(codex.status,0,codex.stderr);
  assert.ok(codex.stdout.includes(JSON.stringify(opts.args)));
  const call=await connect(t,opts);
  assert.equal((await call("alchemi_python_comparisons")).structuredContent.reports.length,2);
  assert.equal((await call("alchemi_test_evidence")).structuredContent.failed,2);
  const out=join(dirname(root),"settings");
  const otherHead=commit(8);
  const other=encode({...report,headCommit:otherHead,snapshotId:JSON.parse(
    execFileSync(binary,["test-plan",root,"--head",otherHead,"--focus",report.tests[0].test])).snapshotId});
  const otherFile=join(dirname(root),"other.json");
  writeFileSync(otherFile,other);
  const otherFlags=["--test-evidence",sha(other)+"="+otherFile];
  assert.equal(run(root,...otherFlags).status,0);
  for (const flags of [[...otherFlags,...pair],[...first,...first],[...all,"--root",root,"--root",root],
    [first[0],sha("bad")+"="+otherFile],[pair[0],sha(other)+"=relative"],
    Array.from({length:17},()=>first).flat()]) failed(run(root,...flags,"--output",out));
  assert.throws(()=>statSync(out),/ENOENT/);
});

test("hourly bundle pins are checked on setup, inbox reads and ranked tools",async t=>{
  const {root,run,report,publish,commit,row,home}=hourly(t);
  const bytes=encode(report),file=join(home,"operator.jsonl");
  const previous=join(home,"prior.jsonl");
  const prior=encode({...report,minTests:2,status:"unverified",tests:[{...report.tests[0],status:"unverified"}]});
  writeFileSync(previous,prior);
  const baseline=["--test-baseline",sha(prior)+"="+previous];
  const flags=["--test-bundle",sha(bytes)+"="+file,...baseline];
  writeFileSync(file,bytes);
  publish();
  failed(run(...baseline));
  failed(run(...flags,...baseline));
  failed(run(...flags,"--feedback-template",join(home,"template")));
  const codex=run("--format","codex",...flags);
  assert.equal(codex.status,0,codex.stderr);
  assert.ok(codex.stdout.includes(JSON.stringify(flags[1])));
  assert.ok(codex.stdout.includes(JSON.stringify(baseline[1])));
  const result=run(...flags);
  assert.equal(result.status,0,result.stderr);
  const call=await connect(t,JSON.parse(result.stdout).mcpServers.alchemi);
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  assert.equal((await inbox()).operatorTests.reports[0].reportSha256,sha(bytes));
  const tools=["alchemi_test_changes","alchemi_test_actions","alchemi_test_inventory","alchemi_test_prerequisites","alchemi_test_evidence"];
  for (const name of tools) assert.equal((await call(name)).structuredContent.headCommit,row.head);
  const pair=(await call("alchemi_test_changes")).structuredContent;
  assert.equal(pair.current.bundleSha256,sha(bytes));
  assert.equal(pair.baseline.bundleSha256,sha(prior));
  assert.equal(pair.counts.unverified,1);
  writeFileSync(previous,bytes);
  failed(run(...flags));
  assert.equal((await call("alchemi_test_changes")).isError,true);
  assert.ok((await inbox()).operatorTests);
  writeFileSync(previous,prior);
  writeFileSync(file,bytes+" ");
  assert.ok((await inbox()).warnings.includes("operator-tests-unavailable"));
  failed(run(...flags));
  writeFileSync(file,bytes);
  publish({...row,head:commit(7)});
  for (const name of tools) assert.equal((await call(name)).isError,true);
  assert.equal((await inbox()).operatorTests,undefined);
});

test("hourly connections validate report tools across origin and commit changes",async t=>{
  const {root,git,run,report,publish,commit,row,home}=hourly(t);
  const {all}=reportPins(root,report);
  publish();
  failed(run(...all,"--feedback-template",join(home,"template")));
  const result=run(...all);
  assert.equal(result.status,0,result.stderr);
  const opts=JSON.parse(result.stdout).mcpServers.alchemi;
  const call=await connect(t,opts);
  const tools=["alchemi_test_evidence","alchemi_test_actions","alchemi_test_prerequisites","alchemi_test_inventory","alchemi_python_comparisons","alchemi_python_actions"];
  for (const name of tools) assert.equal((await call(name)).structuredContent.headCommit,row.head);
  const next=(await call("alchemi_next")).structuredContent;
  assert.ok(next.actions.some(a=>a.comparisonIds?.length===2));
  git("config","remote.origin.url","git@github.com:Other/Shop.git");
  for (const name of tools) assert.equal((await call(name)).isError,true);
  git("config","remote.origin.url","git@github.com:Sample/Shop.git");
  const head=commit(7);
  publish({...row,head});
  for (const name of tools) assert.equal((await call(name)).isError,true);
  const inbox=(await call("alchemi_inbox")).structuredContent;
  assert.equal(inbox.reviewedCommit,head);
  assert.equal(inbox.operatorTests,undefined);
  assert.equal(inbox.pythonComparisons,undefined);
  assert.ok(inbox.warnings.includes("operator-tests-unavailable"));
  assert.ok(inbox.warnings.includes("python-comparisons-unavailable"));
  failed(run(...all));
  for (const flags of [["--inbox-scope","branch"],["--enable-repairs"],["--test-report","/unused"]]) {
    const p=spawnSync(opts.command,[...opts.args,...flags],{timeout:10000,env,encoding:"utf8"});
    assert.equal(p.status,2);
  }
});

test("hourly reads cannot reuse a good result after a stale or inconsistent replacement",t=>{
  const {root,publish,latest,row,commit}=hourly(t);
  const base=row.head,head=commit(8);
  const path=publish({...row,head,base,changes:{verdict:"review",findings:1}});
  const valid=JSON.parse(readFileSync(path));
  valid.tasks[0].scope="new";
  const replace=change=>writeFileSync(path,JSON.stringify({...valid,...change},null,2)+"\n");
  replace({});
  const pin=autopilotConnection(root,latest);
  const read=()=>readAutopilot(root,pin.file,pin.repository,pin.scope);
  assert.equal(read().head,head);
  for (const change of [{generatedAt:new Date(Date.now()-7300000).toISOString()},
    {generatedAt:new Date(Date.now()+120000).toISOString()},{behavior:"passed"},{comparison:"blocked"},
    {comparison:"unchanged"},{comparison:"incomplete"},{newFindings:0},{repository:"other/shop"}]) {
    replace(change);
    assert.throws(read,JSON.stringify(change));
  }
  replace({comparison:"blocked",newFindings:14});
  assert.equal(read().comparison,"blocked");
  replace({});
  assert.equal(read().head,head);
});

test("hourly setup follows the project's latest scan and rechecks origin and local ancestry",async t=>{
  const {root,git,commit,run,publish,latest,row}=hourly(t);
  const original=publish();
  const report=JSON.parse(readFileSync(original));
  report.tasks[0].suggestion="PRIVATE_TEXT";
  writeFileSync(original,JSON.stringify(report,null,2)+"\n");
  writeFileSync(join(root,"private.ts"),"debugger; // PRIVATE_SOURCE");
  const configured=run();
  assert.equal(configured.status,0,configured.stderr);
  assert.doesNotMatch(configured.stdout+configured.stderr,/PRIVATE_|scan-1|--test-|socket/);
  const options=JSON.parse(configured.stdout).mcpServers.alchemi;
  assert.deepEqual(options.args.slice(3),["--inbox-repo","sample/shop","--inbox",join(latest,"agents/shop.json"),
    "--inbox-scope","branch"]);
  const call=await connect(t,options);
  const first=(await call("alchemi_inbox")).structuredContent;
  assert.equal(first.reviewedCommit,row.head);
  assert.deepEqual(first.warnings,["working-changes"]);
  assert.match(first.autopilot.tasks[0].suggestion,/caller/);
  assert.doesNotMatch(JSON.stringify(first),/PRIVATE_/);
  const head=commit(4);
  assert.equal((await call("alchemi_next")).structuredContent.reviewedCommit,row.head);
  publish({...row,base:row.head,changes:{verdict:"unchanged"}});
  assert.equal((await call("alchemi_inbox")).structuredContent.autopilot.comparison,"unchanged");
  const path=publish({...row,head,base:row.head,changes:{verdict:"no-new-findings",findings:0}});
  assert.equal((await call("alchemi_next")).structuredContent.reviewedCommit,head);
  git("checkout","-q","--detach",row.head);
  assert.equal((await call("alchemi_inbox")).isError,true);
  failed(run());
  git("checkout","-q","--detach",head);
  git("config","--add","remote.origin.url","https://github.com/sample/shop.git");
  assert.equal((await call("alchemi_next")).isError,true);
  failed(run());
  git("config","--replace-all","remote.origin.url","https://github.com/sample/other");
  assert.equal((await call("alchemi_inbox")).isError,true);
  git("config","remote.origin.url","ssh://git@github.com/Sample/Shop");
  assert.equal((await call("alchemi_inbox")).structuredContent.reviewedCommit,head);
  unlinkSync(path);
  assert.equal((await call("alchemi_next")).isError,true);
});

test("hourly PR setup binds both numeric identities and checks the requested target on rotation",async t=>{
  const {root,home,commit,publish,latest,row,full,report}=hourly(t);
  const head=commit(4),target="b".repeat(40);
  const branch=publish({...row,head});
  const folder=join(latest,"pulls/inbox/shop");
  mkdirSync(folder,{recursive:true});
  const file=join(folder,"pr-7.json");
  const flags=["--autopilot","--directory",latest,"--pr","7"];
  failed(run(root,...flags));
  const pr={number:7,id:82,draft:false,base:row.head,target,head,changes:{findings:1,verdict:"review",blockers:0}};
  const data=pullBrief("sample",{name:"Shop",id:9},pr,brief("sample",{...row,...pr},full,full,new Date().toISOString()));
  const write=(value,path=file)=>writeFileSync(path,JSON.stringify(value,null,2)+"\n");
  data.tasks[0].rule="CUSTOM.Rule";
  write(data);
  failed(run(root,...flags,"--target",row.head));
  const plan=JSON.parse(execFileSync(binary,["test-plan",root,"--head",head,"--focus",report.tests[0].test]));
  const {pair}=reportPins(root,{...report,headCommit:head,snapshotId:plan.snapshotId});
  const generated=run(root,...flags,"--target",target,...pair);
  assert.equal(generated.status,0,generated.stderr);
  const call=await connect(t,JSON.parse(generated.stdout).mcpServers.alchemi);
  const controls=()=>call("alchemi_python_comparisons");
  assert.equal((await controls()).structuredContent.headCommit,head);
  assert.equal((await call("alchemi_inbox")).structuredContent.autopilot.tasks[0].rule,"CUSTOM.Rule");
  const next=()=>call("alchemi_next",{focus:"reviewed"});
  assert.deepEqual((await next()).structuredContent.pull,data.pull);
  const codex=join(home,"agent.toml");
  assert.equal(run(root,...flags,"--output",codex,"--format","codex").status,0);
  assert.match(readFileSync(codex,"utf8"),/"pr:7:82:9"/);
  const rotating=await connect(t,JSON.parse(run(root,...flags).stdout).mcpServers.alchemi);
  for (const change of [{repositoryId:10},{id:83},{number:8}]) {
    write({...data,pull:{...data.pull,...change}});
    assert.equal((await controls()).isError,true);
    for (const read of [call,rotating]) assert.equal((await read("alchemi_inbox")).isError,true);
  }
  write({...data,pull:{...data.pull,target:row.head}});
  assert.equal((await controls()).isError,true);
  assert.equal((await next()).isError,true);
  assert.equal((await rotating("alchemi_inbox")).structuredContent.pull.target,row.head);
  write(JSON.parse(readFileSync(branch)));
  assert.equal((await next()).isError,true);
  write(data,branch);
  failed(run(root,"--autopilot","--directory",latest));
});

test("hourly setup rejects unsafe paths, stale or mixed evidence and ambiguous setup flags",async t=>{
  const {root,run,publish,latest,row}=hourly(t);
  const path=publish(),original=JSON.parse(readFileSync(path));
  for (const flags of [["--directory",latest],["--pr","7"],["--target",row.head]]) {
    failed(spawnSync(tool,flags,{cwd:root,env,encoding:"utf8"}));
  }
  const opts=JSON.parse(run().stdout).mcpServers.alchemi;
  for (const flags of [["--inbox-scope","branch"],["--enable-repairs"],["--inbox-tests",path]]) {
    const proc=spawnSync(opts.command,[...opts.args,...flags],{timeout:5000,env,encoding:"utf8"});
    assert.equal(proc.status,2);
    assert.match(proc.stderr,/static inbox scope/);
  }
  for (const flags of [["--pr","0"],["--pr","../1"],["--target",row.head],["--directory","relative"],
    ["--handoff",latest],["--test-report",path,"--test-report-sha256",sha("report")],["--autopilot"]]) failed(run(...flags));
  for (const change of [{repository:"sample/other"},{head:"a".repeat(40)},{behavior:"passed"},{verifiedPatch:true},
    {generatedAt:new Date(Date.now()-7300000).toISOString()},{verdict:"incomplete"},{verdict:"blocked"},
    {comparison:"incomplete"},{comparison:"review",base:row.head,newFindings:1},{findings:0},{regressions:0}]) {
    writeFileSync(path,JSON.stringify({...original,...change},null,2)+"\n");
    failed(run());
  }
  writeFileSync(path,'{\n  "version": 1,'+JSON.stringify(original,null,2).slice(1)+"\n");
  failed(run());
  mkdirSync(join(root,"agents"));
  const file=join(root,"agents/shop.json");
  writeFileSync(file,JSON.stringify(original,null,2)+"\n");
  failed(run("--directory",root));
  unlinkSync(path);
  symlinkSync(file,path);
  failed(run());
});

test("hourly feedback ranks exact inventory sites and expires on rotation without hiding the inbox",async t=>{
  const {home,run,publish,row,full,commit}=hourly(t);
  const feedback=join(home,"decisions.json");
  full.findings=[
    ...Array.from({length:5},(_,i)=>({rule:"quality.empty-catch",file:"src/app.ts",line:i+1,priority:"review"})),
    {rule:"quality.empty-catch",file:"other/app.ts",line:6,priority:"review"},
    {rule:"testing.no-import",file:"src/b.ts",line:7,priority:"review"},
    {rule:"alchemi.security.dynamic-code",file:"src/a.ts",line:8,priority:"review"},
    {rule:"testing.skipped",file:"test.ts",line:9,priority:"blocker"},
  ];
  const batch={...row,findings:9,blockers:1,verdict:"blocked"};
  const path=publish(batch);
  const template=run("--feedback-template",feedback);
  assert.equal(template.status,0,template.stderr);
  assert.equal(template.stdout,"");
  assert.equal(statSync(feedback).mode&0o777,0o600);
  const data=JSON.parse(readFileSync(feedback));
  assert.equal(data.head,row.head);
  assert.deepEqual(data.sites.map(s=>s.line).sort(),[1,2,3,4,5,6,7]);
  const save=(value=data)=>writeFileSync(feedback,JSON.stringify(value,null,2)+"\n");
  const label=(line,value)=>data.sites.find(s=>s.line===line).decision=value;
  for (const n of [1,2,3]) label(n,"intentional");
  save();
  const configured=run("--feedback",feedback);
  assert.equal(configured.status,0,configured.stderr);
  const call=await connect(t,JSON.parse(configured.stdout).mcpServers.alchemi);
  const next=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const before=(await call("alchemi_inbox")).structuredContent;
  const first=await next();
  assert.equal(first.reviewedFindings,9);
  assert.equal(first.omittedActions,4);
  assert.equal(first.nextCursor,undefined);
  assert.deepEqual(first.actions.map(a=>a.line),[9,8,4,5,6]);
  label(4,"intentional");
  save();
  const after=await next();
  assert.deepEqual(after.actions.map(a=>a.line),[9,8,6,7,5]);
  assert.deepEqual(after.actions.map(a=>a.reviewState),[undefined,undefined,undefined,undefined,"lowered"]);
  assert.equal(after.feedback.status,"applied");
  const stats=after.feedback.rules.find(r=>r.rule==="quality.empty-catch");
  assert.equal(stats.dismissed,4);
  assert.equal(stats.lowered,1);
  assert.equal(stats.precision,null);
  assert.deepEqual((await call("alchemi_inbox")).structuredContent,before);
  label(5,"confirmed");
  save();
  assert.equal((await next()).actions[2].reviewState,"confirmed");
  label(5,"unreviewed");
  label(4,"false-positive");
  label(3,"confirmed");
  save();
  const changed=await next();
  assert.equal(changed.actions[2].line,3);
  assert.equal(changed.actions[2].reviewState,"confirmed");
  assert.equal(changed.feedback.rules.find(r=>r.rule==="quality.empty-catch").precision,0.5);
  assert.doesNotMatch(JSON.stringify(changed),/intentional|false-positive|decisions.json/);
  const plain=run();
  const normal=await connect(t,JSON.parse(plain.stdout).mcpServers.alchemi);
  const expected=(await normal("alchemi_next",{focus:"reviewed"})).structuredContent;
  assert.equal(expected.feedback,undefined);
  for (const bad of [{...data,repository:"other/shop"},{...data,sites:[...data.sites,data.sites[0]]},
    {...data,sites:data.sites.slice(1)},{...data,sites:data.sites.map(s=>({...s,decision:"PRIVATE_TEXT"}))},
    {...data,sites:data.sites.map(s=>({...s,line:8}))},{...data,comment:"PRIVATE_TEXT"}]) {
    save(bad);
    const fallback=await next();
    assert.deepEqual(fallback.actions,expected.actions);
    assert.deepEqual(fallback.feedback,{status:"unavailable"});
    assert.doesNotMatch(JSON.stringify(fallback),/PRIVATE_TEXT/);
  }
  failed(run("--feedback",feedback));
  writeFileSync(feedback,JSON.stringify(data,null,2).replace('"version": 1','"version": 1, "version": 1')+"\n");
  assert.deepEqual((await next()).feedback,{status:"unavailable"});
  save();
  publish({...batch,base:row.head,changes:{verdict:"unchanged"}});
  assert.equal((await next()).feedback.status,"applied");
  publish({...batch,head:commit(7)});
  const rotated=await next();
  assert.deepEqual(rotated.feedback,{status:"outdated"});
  assert.deepEqual(rotated.actions,expected.actions);
  failed(run("--feedback",feedback));
  unlinkSync(feedback);
  symlinkSync(path,feedback);
  assert.deepEqual((await next()).feedback,{status:"unavailable"});
});

test("feedback never generalizes through a confirmed peer or a different reason",async t=>{
  const {home,run,publish,row,full}=hourly(t);
  full.findings=Array.from({length:6},(_,i)=>({
    rule:"quality.stub",file:"app.ts",line:i+1,priority:"review",
  }));
  publish({...row,findings:6});
  const file=join(home,"decisions.json");
  const created=run("--feedback-template",file);
  assert.equal(created.status,0,created.stderr);
  const data=JSON.parse(readFileSync(file));
  const connected=run("--feedback",file);
  assert.equal(connected.status,0,connected.stderr);
  const call=await connect(t,JSON.parse(connected.stdout).mcpServers.alchemi);
  for (const [fourth,fifth,lowered] of [
    ["intentional","confirmed",0],["covered-elsewhere","unreviewed",0],["intentional","unreviewed",2],
  ]) {
    const decisions=["intentional","intentional","intentional",fourth,fifth,"unreviewed"];
    data.sites.forEach((s,i)=>s.decision=decisions[i]);
    writeFileSync(file,JSON.stringify(data,null,2)+"\n");
    const next=(await call("alchemi_next")).structuredContent;
    assert.equal(next.feedback.rules[0].lowered,lowered);
    assert.equal(next.actions.find(a=>a.line===6).reviewState,lowered?"lowered":undefined);
    assert.equal(next.actions.at(-1).reviewState,"dismissed");
    assert.equal(next.omittedActions,1);
    assert.equal(next.verifiedPatch,false);
  }
});

test("feedback setup is branch only and cannot overwrite files or enable execution",t=>{
  const {home,root,publish,run}=hourly(t);
  publish();
  const out=join(home,"labels.json");
  const flags=["--feedback-template",out];
  for (const args of [["--feedback-template","relative"],["--feedback-template",join(root,"labels")],
    [...flags,"--output",out],[...flags,"--format","codex"],[...flags,"--feedback",out],
    [...flags,"--pr","3"],["--feedback",out,"--pr","3"],["--feedback","relative"]]) failed(run(...args));
  writeFileSync(out,"existing");
  failed(run(...flags));
  assert.equal(readFileSync(out,"utf8"),"existing");
});

test("full feedback promotes a site outside the brief and reverts on drift without altering raw reports",async t=>{
  const {home,root,run,publish,row,full,commit}=hourly(t);
  const file=join(home,"decisions.json"),flags=["--inventory","--feedback-template",file];
  const source="try { PRIVATE_READ() } catch {}\n";
  writeFileSync(join(root,"app.ts"),source.repeat(610));
  const head=commit(8);
  const scan=spawnSync(binary,["inventory",root,"--head",head],{env});
  assert.equal(scan.status,1);
  const original=JSON.parse(scan.stdout);
  full.findings=original.findings;
  const batch={...row,head,findings:full.findings.length};
  publish(batch);
  writeFileSync(join(root,"app.ts"),source);
  const result=run(...flags);
  assert.equal(result.status,0,result.stderr);
  assert.equal(result.stdout,"");
  assert.equal(statSync(file).mode&0o777,0o600);
  assert.ok(statSync(file).size>65536);
  const data=JSON.parse(readFileSync(file));
  assert.equal(data.version,2);
  assert.equal(data.snapshotId,original.snapshotId);
  const catches=data.sites.filter(s=>s.file==="app.ts" && s.rule==="quality.empty-catch");
  assert.equal(catches.length,610);
  assert.doesNotMatch(JSON.stringify(data),/PRIVATE_/);
  failed(run(...flags));
  failed(run("--feedback",file));
  failed(run("--working-inventory","--feedback-template",join(home,"working")));
  const save=(value=data)=>writeFileSync(file,JSON.stringify(value,null,2)+"\n");
  const end=catches.find(s=>s.line===610);
  end.decision="confirmed";
  save();
  const connected=run("--working-inventory","--feedback",file);
  assert.equal(connected.status,0,connected.stderr);
  const call=await connect(t,JSON.parse(connected.stdout).mcpServers.alchemi);
  const next=async()=> (await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  const page=async()=> (await call("alchemi_inventory")).structuredContent;
  const before=await inbox(),raw=await page(),priority=await next();
  assert.equal(before.autopilot.tasks.length,12);
  assert.ok(!before.autopilot.tasks.some(t=>t.line===610));
  assert.equal(priority.feedback.status,"applied");
  assert.equal(priority.actions[0].line,610);
  assert.equal(priority.actions[0].reviewState,"confirmed");
  assert.equal(priority.actions.length+priority.omittedActions,full.findings.length);
  assert.equal(priority.verifiedPatch,false);
  assert.doesNotMatch(JSON.stringify(priority),/PRIVATE_|inventorySha256/);
  const more=(cursor,focus="reviewed")=>call("alchemi_next",{focus,cursor});
  assert.match(priority.nextCursor,/^5:/);
  const second=(await more(priority.nextCursor)).structuredContent;
  assert.equal(second.omittedActions,priority.omittedActions-5);
  assert.equal(new Set([...priority.actions,...second.actions].map(a=>a.line)).size,10);
  assert.equal((await more(priority.nextCursor,"all")).isError,true);
  assert.equal((await more("10:"+priority.nextCursor.split(":")[1])).isError,true);
  end.decision="unreviewed";
  for (const s of catches.filter(s=>s.line>=607)) s.decision="intentional";
  save();
  const adjusted=await next();
  assert.equal((await more(priority.nextCursor)).isError,true);
  assert.equal(adjusted.feedback.rules.find(r=>r.rule==="quality.empty-catch").lowered,606);
  assert.doesNotMatch(JSON.stringify(adjusted),/intentional/);
  for (const [status,change] of [
    ["outdated",{snapshotId:sha("other")}],["outdated",{inventorySha256:sha("different tail")}],
    ["unavailable",{sites:data.sites.slice(1)}],["unavailable",{sites:[...data.sites,end]}],
    ["unavailable",{sites:[...data.sites.slice(1),{...end,line:611}]}],
  ]) {
    save({...data,...change});
    const restored=await next();
    assert.deepEqual(restored.feedback,{status});
    assert.equal(restored.omittedActions,7);
    assert.equal(restored.nextCursor,undefined);
    assert.equal(restored.actions.some(a=>a.reviewState),false);
  }
  failed(run("--inventory","--feedback",file));
  assert.deepEqual(await inbox(),before);
  assert.deepEqual(await page(),raw);
  save();
  publish({...batch,head:commit(9)});
  assert.deepEqual((await next()).feedback,{status:"outdated"});
});

test("hourly inventory replays every location and binds pages to filters and generation",async t=>{
  const {root,run,publish,row,full,commit,git}=hourly(t);
  const input="try { PRIVATE_CODE() } catch {}\n";
  writeFileSync(join(root,"app.ts"),input.repeat(45));
  writeFileSync(join(root,"test.js"),"test.only('PRIVATE_LABEL',()=>{});");
  const head=commit(8);
  const bundle=join(dirname(root),"inventory");
  const ci=spawnSync(binary,["ci","--nightly","--head",head,"--output",bundle],{cwd:root,env});
  assert.equal(ci.status,1);
  const nightly=JSON.parse(readFileSync(join(bundle,"review.json")));
  full.findings=nightly.findings;
  const n=full.findings.length;
  const batch={...row,head,findings:n,blockers:full.findings.filter(f=>f.priority==="blocker").length,
    verdict:nightly.verdict};
  const file=publish(batch);
  const saved=JSON.parse(readFileSync(file));
  assert.equal(saved.tasks.length,12);
  saved.tasks[0].suggestion="PRIVATE_ADVICE";
  writeFileSync(file,JSON.stringify(saved,null,2)+"\n");
  writeFileSync(join(root,"app.ts"),"const changed = 0;");
  const generated=run("--inventory");
  assert.equal(generated.status,0,generated.stderr);
  const options=JSON.parse(generated.stdout).mcpServers.alchemi;
  const call=await connect(t,options);
  const read=async args=>{
    const r=await call("alchemi_inventory",args);
    assert.equal(r.isError,undefined,JSON.stringify(r.content));
    assert.doesNotMatch(JSON.stringify(r),/PRIVATE_|PRIVATE_ADVICE/);
    return r.structuredContent;
  };
  const page=await read({});
  assert.equal(page.total,n);
  assert.equal(page.matched,n);
  assert.equal(page.findings.length,20);
  assert.equal(page.snapshotId,nightly.snapshotId);
  assert.equal(page.reviewedCommit,head);
  assert.equal(page.behavior,"unverified");
  assert.equal(page.verifiedPatch,false);
  const rows=[...page.findings];
  let cursor=page.nextCursor;
  for(let i=0;cursor && i<4;i++) {
    const more=await read({cursor});
    rows.push(...more.findings);
    cursor=more.nextCursor;
  }
  assert.equal(cursor,undefined);
  assert.deepEqual(rows.map(({ordinal,rule,file,line,priority})=>({ordinal,rule,file,line,priority})),
    nightly.findings.map(({rule,file,line,priority},i)=>({ordinal:i+1,rule,file,line,priority})));
  const filters={file:"app.ts",rule:"quality.empty-catch",priority:"review"};
  const subset=await read(filters);
  assert.equal(subset.matched,45);
  assert.equal((await read({...filters,cursor:subset.nextCursor})).findings[0].line,21);
  assert.equal((await read({priority:"blocker"})).matched,batch.blockers);
  assert.equal((await read({file:"none.ts"})).matched,0);
  const reject=async q=>assert.equal((await call("alchemi_inventory",q)).isError,true);
  await reject({working:true});
  const enabled=run("--working-inventory");
  assert.equal(enabled.status,0,enabled.stderr);
  const working=await connect(t,JSON.parse(enabled.stdout).mcpServers.alchemi);
  const recheck=async args=>{
    const r=await working("alchemi_inventory",{working:true,...args});
    assert.equal(r.isError,undefined,JSON.stringify(r.content));
    assert.doesNotMatch(JSON.stringify(r),/PRIVATE_/);
    return r.structuredContent;
  };
  assert.deepEqual((await working("alchemi_inventory")).structuredContent,page);
  const cleared=await recheck(filters);
  assert.equal(cleared.matched,0);
  assert.equal(cleared.comparison.fewer,45);
  assert.equal(cleared.comparison.reviewedSnapshotId,page.snapshotId);
  assert.equal(cleared.comparison.reviewedVerdict,"blocked");
  assert.equal(cleared.behavior,"unverified");
  assert.equal(cleared.verifiedPatch,false);
  writeFileSync(join(root,"app.ts"),"\n"+input.repeat(35));
  const live=await recheck(filters);
  assert.equal(live.matched,35);
  assert.equal(live.comparison.fewer,10);
  assert.equal(live.findings[0].line,2);
  assert.equal((await recheck({...filters,cursor:live.nextCursor})).findings.length,15);
  writeFileSync(join(root,"app.ts"),"\n"+input.repeat(35)+"// same diagnostics");
  assert.equal((await working("alchemi_inventory",{...filters,working:true,cursor:live.nextCursor})).isError,true);
  unlinkSync(join(root,"app.ts"));
  const gone=await recheck(filters);
  assert.equal(gone.comparison.fewer,0);
  assert.equal(gone.comparison.removedFileFindings,45);
  writeFileSync(join(root,"app.ts"),"function {");
  assert.equal((await working("alchemi_inventory",{working:true})).isError,true);
  assert.deepEqual((await working("alchemi_inventory")).structuredContent,page);
  writeFileSync(join(root,"app.ts"),"const changed = 0;");
  await reject({cursor:subset.nextCursor});
  await reject({cursor:page.nextCursor.replace(/^20:/,"40:")});
  await reject({cursor:page.nextCursor,rule:"quality.empty-catch"});
  await reject({file:"../bad"});
  await reject({head:row.head});
  const rotated=publish({...batch,base:head,changes:{verdict:"unchanged"}});
  await reject({cursor:page.nextCursor});
  assert.equal((await read({})).total,n);
  const latest=JSON.parse(readFileSync(rotated));
  const change=v=>writeFileSync(rotated,JSON.stringify({...latest,...v},null,2)+"\n");
  change({findings:n+1});
  await reject({});
  failed(run("--inventory"));
  assert.equal((await call("alchemi_inbox")).structuredContent.autopilot.findings,n+1);
  change({tasks:latest.tasks.map(t=>({...t,line:t.line+1}))});
  await reject({});
  change({generatedAt:new Date(Date.now()-7300000).toISOString()});
  await reject({});
  change({});
  git("config","remote.origin.url","https://github.com/sample/other");
  await reject({});
});

test("inventory requires explicit hourly setup and retains PR identity",async t=>{
  const {root,run:hourlyRun,latest,publish,row,commit}=hourly(t);
  failed(run(root,"--inventory"));
  failed(run(root,"--working-inventory"));
  failed(hourlyRun("--inventory","--working-inventory"));
  failed(hourlyRun("--inventory","--feedback-template",join(root,"bad")));
  const head=commit(6);
  const bundle=join(dirname(root),"inventory");
  const ci=spawnSync(binary,["ci","--nightly","--head",head,"--output",bundle],{cwd:root,env});
  assert.equal(ci.status,0,ci.stderr.toString());
  publish({...row,head});
  const folder=join(latest,"pulls/inbox/shop");
  mkdirSync(folder,{recursive:true});
  const file=join(folder,"pr-5.json");
  const pr={number:5,id:91,draft:false,base:row.head,target:"b".repeat(40),head,
    changes:{findings:0,verdict:"no-new-findings",blockers:0}};
  const data=pullBrief("sample",{name:"Shop",id:9},pr,brief("sample",
    {...row,...pr,verdict:"no-new-findings",findings:0},{findings:[]},{findings:[]},new Date().toISOString()));
  const write=()=>writeFileSync(file,JSON.stringify(data,null,2)+"\n");
  write();
  const configured=hourlyRun("--pr","5","--inventory");
  assert.equal(configured.status,0,configured.stderr);
  const call=await connect(t,JSON.parse(configured.stdout).mcpServers.alchemi);
  const result=(await call("alchemi_inventory")).structuredContent;
  assert.deepEqual(result.pull,data.pull);
  assert.equal(result.total,0);
  assert.deepEqual(result.findings,[]);
  data.pull.id++;
  write();
  assert.equal((await call("alchemi_inventory")).isError,true);
});

test("PR replay pages the exact diff, shows growth and refuses a rotated comparison",async t=>{
  const {root,git,commit,latest,run,publish,row}=hourly(t);
  const target=commit(8);
  git("checkout","-q","--detach",row.head);
  writeFileSync(join(root,"tests/test_math.py"),`def test_PRIVATE():
    import ast
    from pathlib import Path
    p = Path(__file__).parent.parent / "mathlib.py"
    assert ast.parse(p.read_text()).body
`);
  for (let i=0;i<24;i++) writeFileSync(join(root,"line"+i+".js"),"debugger; // PRIVATE");
  writeFileSync(join(root,"Scale.swift"),"func scale() -> Int { 2 }");
  writeFileSync(join(root,"ScaleTests.swift"),"func testScale() { scale() }");
  const head=commit(10);
  publish();
  const folder=join(latest,"pulls/inbox/shop");
  mkdirSync(folder,{recursive:true});
  const file=join(folder,"pr-5.json");
  const review=(name,args)=>{
    const dest=join(dirname(root),name);
    const r=spawnSync(binary,["ci","--head",head,...args,"--output",dest],{cwd:root,env});
    assert.equal(r.status,1,r.stderr.toString());
    return JSON.parse(readFileSync(join(dest,"review.json")));
  };
  const full=review("nightly",["--nightly"]);
  const delta=review("diff",["--base",target,"--merge-base"]);
  const counts=r=>({findings:r.findings.length,verdict:r.verdict,
    blockers:r.findings.filter(f=>f.priority==="blocker").length});
  const pr={number:5,id:91,draft:false,base:row.head,target,head,changes:counts(delta)};
  const data=pullBrief("sample",{name:"Shop",id:9},pr,brief("sample",
    {...row,...pr,...counts(full)},full,delta,new Date().toISOString()));
  const write=v=>writeFileSync(file,JSON.stringify(v,null,2)+"\n");
  write(data);
  const flags=["--pr","5","--pr-review"];
  failed(run("--pr-review"));
  const configured=run(...flags,"--target",target);
  assert.equal(configured.status,0,configured.stderr);
  assert.doesNotMatch(configured.stdout,/PRIVATE|socket|sandbox/);
  const call=await connect(t,JSON.parse(configured.stdout).mcpServers.alchemi);
  const page=async(args={})=>{
    const r=await call("alchemi_pr_review",args);
    assert.ok(!r.isError,JSON.stringify(r.content));
    assert.doesNotMatch(JSON.stringify(r),/PRIVATE/);
    return r.structuredContent;
  };
  const rejected=async(args={})=>assert.equal((await call("alchemi_pr_review",args)).isError,true);
  const first=await page();
  assert.equal(first.reviewedCommit,head);
  assert.equal(first.baseCommit,row.head);
  assert.equal(first.pull.target,target);
  assert.equal(first.verdict,delta.verdict);
  assert.equal(first.behavior,"unverified");
  assert.equal(first.findings.length,20);
  assert.equal(first.totals.findings,delta.findings.length);
  const plan=async()=>await call("alchemi_pr_test_plan",{});
  const result=await plan();
  assert.ok(!result.isError,JSON.stringify(result.content));
  const paired=result.structuredContent;
  assert.equal(paired.verifiedPatch,false);
  assert.equal(paired.behavior,"unverified");
  assert.deepEqual(paired.pull,data.pull);
  assert.equal(paired.before.headCommit,row.head);
  assert.equal(paired.after.headCommit,head);
  assert.ok(paired.changes.some(c=>c.kind==="added" && c.file==="Scale.swift"));
  assert.equal(paired.after.tests.find(t=>t.test==="ScaleTests.swift").paths[0].steps[0].kind,"swiftCall");
  assert.doesNotMatch(JSON.stringify(paired),/PRIVATE/);
  assert.equal((await call("alchemi_pr_test_plan",{head:target})).isError,true);
  const cursor=first.nextCursor;
  assert.ok(cursor);
  const all=[...first.findings];
  for (let next=cursor;next;) {
    const result=await page({cursor:next});
    assert.equal(result.offset,all.length);
    all.push(...result.findings);
    next=result.nextCursor;
  }
  const site=({file,rule,line,priority})=>({file,rule,line,priority});
  assert.deepEqual(all.map(site),delta.findings.map(site));
  await rejected({cursor,section:"growth"});
  await rejected({head:target});
  const growth=await page({section:"growth"});
  const price=growth.growth.find(g=>g.file==="mathlib.py");
  assert.ok(price.lostTestPath);
  assert.equal(price.references.inspection.parseLine,5);
  assert.equal(price.references.inspection.test,"tests/test_math.py");
  for (const section of ["tests","changed","dependents"])
    assert.deepEqual((await page({section})).files,delta.impact[section].slice(0,100));
  writeFileSync(join(root,"mathlib.py"),"def PRIVATE_BROKEN(");
  assert.deepEqual(await page(),first);
  assert.deepEqual((await plan()).structuredContent,paired);
  write({...data,generatedAt:new Date(Date.now()-10000).toISOString()});
  await rejected({cursor});
  assert.equal((await page()).totals.findings,delta.findings.length);
  for (const change of [{base:target},{pull:{...data.pull,id:123}},{pull:{...data.pull,target:row.head}},
    {tasks:data.tasks.map(t=>({...t,line:t.line+1}))},{newFindings:data.newFindings+1}]) {
    write({...data,...change});
    await rejected();
    assert.equal((await plan()).isError,true);
  }
  write({...data,pull:{...data.pull,target:"b".repeat(40)}});
  failed(run(...flags));
  unlinkSync(file);
  await rejected();
  assert.equal((await plan()).isError,true);
});

function cargoCheck(root,head,changes) {
  const plan=JSON.parse(execFileSync(binary,["rust-check",root,"--head",head,"--package","shop",
    "--sandbox-image","sha256:"+sha("image"),"--plan"],{env}));
  const file=join(dirname(root),"compiler.json");
  const merged={...plan,...changes};
  const text=JSON.stringify(Object.fromEntries(Object.keys(merged).sort().map(k=>[k,merged[k]])),null,2)+"\n";
  writeFileSync(file,text);
  return {file,text,flags:["--rust-check-evidence",sha(text)+"="+file]};
}

test("pinned Cargo diagnostics reach setup, inbox and actions without replacing test failures",async t=>{
  const {root,head,current,deliver}=handoffs(t,true);
  deliver(9);
  const diagnostics=[{code:"E0308",file:"src/lib.rs",line:1}];
  const {flags,file,text}=cargoCheck(root,head,{attempts:["diagnostics","diagnostics"],status:"diagnostics",diagnostics});
  const result=run(root,"--handoff",current,...flags);
  assert.equal(result.status,0,result.stderr);
  assert.match(result.stderr,/alchemi_rust_check/);
  const options=JSON.parse(result.stdout).mcpServers.alchemi;
  assert.ok(!options.args.some(a=>a.includes("docker") || a.includes("--rust-report")));
  const call=await connect(t,options);
  const direct=(await call("alchemi_rust_check")).structuredContent;
  assert.deepEqual(direct.diagnostics,diagnostics);
  assert.equal(direct.behavior,"unverified");
  assert.equal(direct.verifiedPatch,false);
  for(const key of ["inputs","fixtures","image","canRun"]) assert.ok(!(key in direct));
  const inbox=async()=> (await call("alchemi_inbox")).structuredContent;
  const r=await inbox();
  assert.equal(r.scheduled.failed,1);
  assert.equal(r.rust,undefined);
  assert.deepEqual(r.rustCheck,direct);
  const next=(await call("alchemi_next",{focus:"reviewed"})).structuredContent;
  const action=next.actions.find(a=>a.source==="rust-check");
  assert.equal(action.file,"src/lib.rs");
  assert.equal(action.line,1);
  assert.match(action.suggestion,/E0308/);
  assert.equal(next.rustCheck.reportSha256,sha(text));
  assert.equal(next.contract,"failed");
  assert.equal((await call("alchemi_rust_check",{run:true})).isError,true);
  writeFileSync(file,text+"PRIVATE_DATA");
  const error=await call("alchemi_rust_check");
  assert.equal(error.isError,true);
  assert.doesNotMatch(JSON.stringify(error),/PRIVATE_DATA|compiler\.json/);
  const after=await inbox();
  assert.equal(after.scheduled.failed,1);
  assert.equal(after.rustCheck,undefined);
  assert.ok(after.warnings.includes("rust-check-unavailable"));
  assert.equal((await call("alchemi_next")).structuredContent.actions.some(a=>a.source==="rust-check"),false);
  failed(run(root,...flags));
  writeFileSync(file,text);
  const local=run(root,"--format","codex",...flags);
  assert.equal(local.status,0,local.stderr);
  assert.match(local.stdout,/--rust-check-evidence/);
  failed(run(root,...flags,...flags));
  failed(run(root,...cargoCheck(root,head,{}).flags));
});

test("hourly Cargo evidence follows origin and commit checks across rotation",async t=>{
  const {root,git,run,publish,commit,row}=hourly(t);
  writeFileSync(join(root,"Cargo.toml"),'[package]\nname="shop"\nversion="1.0.0"\n');
  writeFileSync(join(root,"Cargo.lock"),'version=4\n[[package]]\nname="dep"\nversion="1.0.0"\nsource="git+PRIVATE_REMOTE"\n');
  writeFileSync(join(root,"build.rs"),'fn main(){panic!("PRIVATE_CODE")}');
  const head=commit(8);
  publish({...row,head});
  const {flags}=cargoCheck(root,head,{attempts:["buildUnavailable","buildUnavailable"],status:"unverified",
    oomLimitMiB:6144,largeCompilerCandidate:{name:"dep",version:"1.0.0"}});
  const result=run(...flags);
  assert.equal(result.status,0,result.stderr);
  const call=await connect(t,JSON.parse(result.stdout).mcpServers.alchemi);
  const r=await call("alchemi_rust_check");
  assert.equal(r.structuredContent.headCommit,head);
  assert.match(r.structuredContent.nextStep,/candidate dependency/);
  const next=(await call("alchemi_next")).structuredContent;
  const action=next.actions.find(a=>a.source==="rust-check");
  assert.equal(action.reason,"compilerMemory");
  assert.match(action.suggestion,/dep 1\.0\.0/);
  assert.doesNotMatch(JSON.stringify(r),/PRIVATE/);
  git("config","remote.origin.url","git@github.com:Other/Shop.git");
  assert.equal((await call("alchemi_rust_check")).isError,true);
  git("config","remote.origin.url","git@github.com:Sample/Shop.git");
  publish({...row,head:commit(9)});
  assert.equal((await call("alchemi_rust_check")).isError,true);
  const inbox=(await call("alchemi_inbox")).structuredContent;
  assert.equal(inbox.rustCheck,undefined);
  assert.ok(inbox.warnings.includes("rust-check-unavailable"));
  failed(run(...flags));
});

test("opt-in usage survives setup and starts empty in the actual agent session",async t=>{
  const {root}=setup(t);
  const output=run(root,"--session-usage");
  assert.equal(output.status,0,output.stderr);
  const options=JSON.parse(output.stdout).mcpServers.alchemi;
  assert.deepEqual(options.args,[server,"--root",realpathSync(root),"--session-usage"]);
  const call=await connect(t,options);
  const read=async()=> (await call("alchemi_session_usage")).structuredContent;
  assert.ok((await read()).tools.every(t=>t.requests===0));
  await call("alchemi_check_diff");
  assert.deepEqual((await read()).tools.filter(t=>t.requests),[{name:"alchemi_check_diff",requests:1}]);
  failed(run(root,"--session-usage","--session-usage"));
});
