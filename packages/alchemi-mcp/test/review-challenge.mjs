import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentStrength } from "../dist/strengthen.js";
import { challengeSlots, consistentChallenge, reviewContext } from "../dist/challenge.js";

const script = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const fixture = file => fileURLToPath(new URL("../../../fixtures/" + file, import.meta.url));
const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const config = ["--audit-spec",fixture("review-pricing/alchemi.audit.json"),
  "--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET];
const flag = "--enable-review-challenges";

test("review challenges need distinct operator authorization", () => {
  const sources = ["--audit-sarif",fixture("reports/price.sarif")];
  for (const flags of [
    [flag], [flag,...sources,"--enable-repairs"], [flag,...sources,"--enable-challenges"],
    [...sources,"--enable-challenges"], [...sources,"--enable-strengthening"],
  ]) {
    const result = spawnSync(process.execPath,[script,"--root",tmpdir(),...config,...flags],{encoding:"utf8"});
    assert.equal(result.status,2);
    assert.match(result.stderr,/separate session|--enable-review-challenges/);
  }
});

for (const mode of ["legacy","web"]) {
  test("overlapping comments and a SARIF blocker share trials without clearing the audit ("+mode+")",
    t=>checkReviews(t,mode==="web"));
}

async function checkReviews(t,strict) {
  const dir=mkdtempSync(join(tmpdir(),"alchemi-review-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"project");
  cpSync(fixture("review-pricing"),root,{recursive:true});
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}}).toString().trim();
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
  const head=git("rev-parse","HEAD");
  const comments=JSON.parse(readFileSync(fixture("reports/reviews.json"),"utf8"));
  for (const comment of comments) Object.assign(comment,{commit_id:head,path:"src/price.mjs",line:4});
  const github=join(dir,"comments.json"), sarif=join(dir,"report.sarif");
  const data=readFileSync(fixture(strict?"reports/price-hashed.sarif":"reports/price.sarif"),"utf8").replace("warning","error")
    .replace("Check the discount threshold.","PRIVATE_SCANNER_NOTE");
  writeFileSync(github,JSON.stringify(comments));
  writeFileSync(sarif,data);
  const client=new Client({name:"review-challenge",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",args:[script,"--root",root,...config,flag,"--enable-strengthening",
      "--audit-sarif",sarif,...(strict?["--audit-sarif-integrity","web"]:[]),"--audit-github-reviews",github],
  }));
  const call=async(name,args={},failure=false)=>{
    const output=await client.callTool({name,arguments:args},undefined,{timeout:180000});
    assert.doesNotMatch(JSON.stringify(output),/PRIVATE_|diff --git|return items/);
    assert.equal(!!output.isError,failure,JSON.stringify(output.content).slice(0,250));
    return output.structuredContent;
  };
  const audit=await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.summary.blockers,1);
  const snapshotId=audit.snapshotId,reviewId=audit.reviewInputs.id;
  const tool="alchemi_challenge_tests";
  for (const args of [{snapshotId},{reviewId,snapshotId:"b".repeat(64)},{snapshotId,reviewId:"c".repeat(64)},
    {snapshotId,reviewId,sarif}]) await call(tool,args,true);
  const report=await call(tool,{snapshotId,reviewId});
  assert.equal(report.review.id,reviewId);
  assert.deepEqual(audit.reviewInputs.sarifIntegrity,strict?{scope:"web",files:2,webFiles:2,runs:1}:undefined);
  assert.deepEqual(report.review.sarifIntegrity,audit.reviewInputs.sarifIntegrity);
  assert.equal(report.summary.available,2);
  assert.equal(report.summary.detected,1);
  assert.equal(report.summary.confirmedGaps,1);
  assert.equal(report.review.targets.length,3);
  assert.ok(report.review.targets.every(t=>t.trials.includes(0)));
  assert.equal(report.trials[0].line,4);
  const context=reviewContext(audit);
  const suite=audit.checks[0].suite;
  const valid=r=>consistentChallenge(r,1,snapshotId,image,challengeSlots(audit),suite,context);
  assert.ok(valid(report));
  assert.equal(consistentChallenge(report,1,snapshotId,image,challengeSlots(audit),suite),false);
  for (const tamper of [
    r=>r.review.sarifIntegrity={scope:"listed",files:2,webFiles:2,runs:1},
    ...(strict?[r=>delete r.review.sarifIntegrity]:[]),
    r=>r.review.id="d".repeat(64),r=>r.review.targets.shift(),r=>r.review.targets[0].endLine++,
    r=>r.review.targets[0].trials.pop(),r=>r.review.targets[0].available++,
    r=>r.review.targets[0].evidence="invented",r=>r.trials[0].line=2,
    r=>r.trials[0].runs[0].mismatches.push("UNKNOWN case 1"),r=>delete r.review,
  ]) {
    const changed=structuredClone(report);
    tamper(changed);
    assert.equal(valid(changed),false);
  }
  const tests=await call("alchemi_strengthen_tests",{snapshotId,reviewId});
  assert.equal(tests.verified,true);
  assert.deepEqual(tests.after.review,report.review);
  assert.equal(tests.after.summary.detected,2);
  const proof=r=>consistentStrength(r,0,snapshotId,image,new Set(["BULK case 1"]),challengeSlots(audit),suite,context);
  assert.ok(proof(tests));
  const moved=structuredClone(tests);
  moved.after.trials[0].column++;
  assert.equal(proof(moved),false);
  assert.equal((await call("alchemi_audit")).verdict,"failed");
  assert.equal(git("status","--porcelain"),"");
  writeFileSync(sarif,data+"\n");
  await call(tool,{snapshotId,reviewId},true);
  const next=await call("alchemi_audit");
  assert.equal(next.snapshotId,snapshotId);
  assert.notEqual(next.reviewInputs.id,reviewId);
  await call(tool,{snapshotId,reviewId},true);
  if(strict){
    const testsPath=join(root,"test/price.test.mjs");
    const original=readFileSync(testsPath,"utf8");
    writeFileSync(testsPath,original+"\n");
    await call(tool,{snapshotId,reviewId:next.reviewInputs.id},true);
    await call("alchemi_audit",{},true);
    writeFileSync(testsPath,original);
    assert.equal((await call("alchemi_audit")).reviewInputs.id,next.reviewInputs.id);
  }
  writeFileSync(join(root,"src/price.mjs"),"// changed\n".repeat(5));
  await call("alchemi_audit",{},true);
  await call(tool,{snapshotId,reviewId:next.reviewInputs.id},true);
}
