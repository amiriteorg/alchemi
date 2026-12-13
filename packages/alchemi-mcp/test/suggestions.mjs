import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentSuggestion, suggestionReport } from "../dist/repair.js";
import { consistentReviews } from "../dist/audit.js";

const server = fileURLToPath(new URL("../dist/server.js",import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/"+file,import.meta.url));
const image=process.env.ALCHEMI_SANDBOX_IMAGE;
const execution=["--audit-spec",fixture("audit-store/alchemi.audit.json"),"--sandbox-image",image,
  "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET];
const enable="--enable-review-repairs";
const tool="alchemi_verify_suggestion";

test("the operator controls the review export and execution",()=>{
  const github=["--audit-github-reviews",fixture("reports/postage-reviews.json")];
  for (const flags of [github,execution,[...github,...execution,"--enable-repairs"],[...github,...execution,"--compare-against",tmpdir()]]){
    const out=spawnSync(process.execPath,[server,"--root",tmpdir(),enable,...flags],{encoding:"utf8"});
    assert.equal(out.status,2);
    assert.match(out.stderr,/--audit-spec|--audit-github-reviews|separate session/);
  }
});

test("only pinned suggestions from the failed audit can be tried and no diff is returned",async t=>{
  const dir=mkdtempSync(join(tmpdir(),"alchemi-edits-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), file=join(dir,"comments.json");
  cpSync(fixture("audit-store"),root,{recursive:true});
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  const head=git("rev-parse","HEAD");
  const data=JSON.parse(readFileSync(fixture("reports/postage-reviews.json"),"utf8"));
  for (const c of data)c.commit_id=head;
  writeFileSync(file,JSON.stringify(data));
  async function connect(live) {
    const client=new Client({name:"suggestions",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath,stderr:"pipe",
      args:[server,"--root",root,"--audit-github-reviews",file,...(live?[...execution,enable]:[])],
    }));
    const tools=(await client.listTools()).tools;
    assert.equal(tools.some(t=>t.name===tool),live);
    assert.ok(!tools.some(t=>t.name==="alchemi_verify_suggestions"));
    assert.ok(!tools.some(t=>t.name==="alchemi_verify_repair"));
    return async (args)=>{
      const result=await client.callTool({name:args?tool:"alchemi_audit",arguments:args??{}},undefined,{timeout:150000});
      assert.doesNotMatch(JSON.stringify(result),/Synthetic proposal|return subtotal|diff --git|PRIVATE_/);
      return result;
    };
  }
  const offline=await connect(false);
  assert.equal((await offline()).structuredContent.reviewInputs.suggestions,undefined);
  const call=await connect(true);
  assert.equal((await call({snapshotId:"a".repeat(64),reviewId:"b".repeat(64),commentId:"301"})).isError,true);
  const response=await call();
  assert.ok(!response.isError,JSON.stringify(response.content));
  const audit=response.structuredContent;
  assert.equal(audit.verdict,"failed");
  const inputs=audit.reviewInputs;
  assert.equal(inputs.suggestions.length,2);
  const pins={snapshotId:audit.snapshotId,reviewId:inputs.id,commentId:"301"};
  for(const change of [{reviewId:"a".repeat(64)},{snapshotId:"a".repeat(64)},{commentId:"999"},{unifiedDiff:"PRIVATE_DIFF"}]){
    assert.equal((await call({...pins,...change})).isError,true);
  }
  const validate=r=>consistentReviews(r,0,true,undefined,true);
  assert.ok(validate(audit));
  for (const tamper of [s=>s.line++,s=>s.endLine++,s=>s.source="other",s=>s.commentId="302",s=>s.file="unknown.mjs"]) {
    const copy=structuredClone(audit);
    tamper(copy.reviewInputs.suggestions[0]);
    assert.equal(validate(copy),false);
  }
  const rejected=await call({...pins,commentId:"302"});
  assert.ok(!rejected.isError,JSON.stringify(rejected.content));
  assert.equal(rejected.structuredContent.verified,false);
  assert.deepEqual(rejected.structuredContent.attempts[0].regressions,["POST-1 case 1"]);
  const verified=await call(pins);
  assert.ok(!verified.isError,JSON.stringify(verified.content));
  const proof=verified.structuredContent;
  const outcomes=new Map(audit.requirements.flatMap(r=>r.cases.map((c,i)=>[r.id+" case "+(i+1),c.status])));
  const checks=new Map(audit.checks.map(c=>[c.name,c.status]));
  const check=r=>consistentSuggestion(r,0,pins.snapshotId,image,pins.reviewId,inputs.suggestions[0],undefined,{},outcomes,checks);
  assert.equal(proof.verified,true);
  assert.ok(check(proof));
  for(const tamper of [
    r=>r.suggestion.commentId="302",r=>r.reviewId="b".repeat(64),r=>r.attempts[0].diffId="a".repeat(64),
    r=>r.attempts[0].files.push("extra.mjs"),r=>r.attempts[0].confirmation=null,
    r=>r.submissionId="a".repeat(64),r=>delete r.baseline.outcomes["POST-1 case 1"],
    r=>r.attempts[0].confirmation.checks.test="failed",r=>r.attempts[0].regressions.push("extra"),
  ]) {
    const copy=structuredClone(proof);
    tamper(copy);
    assert.equal(check(copy),false,String(tamper));
  }
  assert.equal(suggestionReport.safeParse({...proof,diff:"PRIVATE_DIFF"}).success,false);
  writeFileSync(file,JSON.stringify(data)+"\n");
  assert.equal((await call(pins)).isError,true);
  const update=(await call()).structuredContent;
  assert.notEqual(update.reviewInputs.id,pins.reviewId);
  assert.equal((await call(pins)).isError,true);
  assert.equal(git("status","--porcelain"),"");
});

test("combined suggestions require a separate opt-in and matching repeated controls", async t => {
  const {setReport} = await import("../dist/repair.js");
  const sets = "alchemi_verify_suggestions";
  const dir = mkdtempSync(join(tmpdir(),"alchemi-combined-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project"), comments = join(dir,"review.json");
  cpSync(fixture("combined-reviews"),root,{recursive:true});
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH},encoding:"utf8"}).trim();
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  const data = readFileSync(fixture("reports/pricing-reviews.json"),"utf8").replaceAll("0".repeat(40),git("rev-parse","HEAD"));
  writeFileSync(comments,data);
  const flags = ["--root",root,"--audit-spec",fixture("combined-reviews/alchemi.audit.json"),
    "--audit-github-reviews",comments,...execution.slice(2),"--enable-review-sets"];
  assert.equal(spawnSync(process.execPath,[server,...flags]).status,2);
  const client = new Client({name:"combined",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({command:process.execPath,stderr:"pipe",args:[server,...flags,enable]}));
  const call = async args => {
    const result = await client.callTool({name:args?sets:"alchemi_audit", arguments:args??{}},undefined,{timeout:150000});
    assert.doesNotMatch(JSON.stringify(result),/const bulk|const shipping|Synthetic proposal|diff --git|PRIVATE_/);
    return result;
  };
  const audit=(await call()).structuredContent;
  const {snapshotId,reviewInputs:{id:reviewId,suggestions}}=audit;
  const pins={snapshotId,reviewId,commentIds:["401","402"]};
  for (const change of [{commentIds:["401"]},{commentIds:["401","401"]},{commentIds:["401","999"]},
      {reviewId:"d".repeat(64)},{snapshotId:"a".repeat(64)},{unifiedDiff:"PRIVATE_DIFF"}]) {
    assert.equal((await call({...pins,...change})).isError,true);
  }
  const response=await call(pins);
  assert.ok(!response.isError,JSON.stringify(response.content));
  const proof=response.structuredContent;
  assert.equal(proof.verified,true);
  const outcomes=new Map(audit.requirements.flatMap(r=>r.cases.map((c,i)=>[r.id+" case "+(i+1),c.status])));
  const checks=new Map(audit.checks.map(c=>[c.name,c.status]));
  const check=r=>consistentSuggestion(setReport.parse(r),0,snapshotId,image,reviewId,suggestions.slice(0,2),
    audit.checks.find(c=>c.suite).suite.id,{},outcomes,checks);
  assert.ok(check(proof));
  for (const tamper of [
    r=>r.suggestions.reverse(),r=>r.submissionId="a".repeat(64),r=>r.attempts[0].files.push("extra.mjs"),
    r=>delete r.omissions,r=>r.omissions.reverse(),r=>r.omissions[0].runs[1].mismatches.pop(),
    r=>r.omissions[0].runs.forEach(c=>c.valid=false),r=>r.originalMismatches.push("BULK case 2"),
    r=>r.omissions[1].runs.forEach(c=>c.snapshotId=snapshotId),r=>r.omissions[1].runs.forEach(c=>delete c.suiteId),
    r=>r.omissions[1].runs.forEach(c=>c.checks["node:test"]="failed"),
    r=>r.omissions[1].runs.forEach(c=>c.failures=[]),r=>r.attempts[0].confirmation=null,
  ]) {
    const copy=structuredClone(proof);
    tamper(copy);
    assert.equal(check(copy),false,String(tamper));
  }
  const redundant=await call({...pins,commentIds:["401","402","403"]});
  assert.ok(!redundant.isError,JSON.stringify(redundant.content));
  assert.equal(redundant.structuredContent.verified,false);
  assert.equal(redundant.structuredContent.omissions[2].status,"unnecessary");
  writeFileSync(comments,data+"\n");
  assert.equal((await call(pins)).isError,true);
  assert.equal(git("status","--porcelain"),"");
});
