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
  writeFileSync(path,encode({...report,snapshotId:sha("other")}));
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
