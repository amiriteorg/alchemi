import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentReviews } from "../dist/audit.js";

const script = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const fixture = file => readFileSync(new URL("../../../fixtures/" + file, import.meta.url), "utf8");

test("review inputs must be fixed by the operator and isolated from patch generation", () => {
  for (const flags of [
    ["--audit-review-id", "0".repeat(64)], ["--audit-sarif", "local.sarif"], ["--audit-github-reviews", "comments.json"],
    ["--audit-github-reviews", join(tmpdir(), "comments.json"), "--enable-repairs",
      "--audit-spec", join(tmpdir(), "spec.json"), "--sandbox-image", "sha256:" + "a".repeat(64),
      "--docker-socket", join(tmpdir(), "docker.sock")],
  ]) {
    const result = spawnSync(process.execPath, [script, "--root", tmpdir(), ...flags], {encoding:"utf8"});
    assert.equal(result.status, 2);
    assert.match(result.stderr, /absolute review input paths|separate session|--audit-review-id/);
  }
});

test("an audit projects independent sources, checks shared lines and rejects stale review evidence", async t => {
  const root = mkdtempSync(join(tmpdir(), "alchemi-reviews-"));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}}).toString().trim();
  git("init", "-q");
  const file = join(root, "math", "sum.ts");
  mkdirSync(join(root, "math"));
  writeFileSync(file, fixture("math/sum.ts"));
  git("add", "math/sum.ts");
  git("-c", "user.name=Tests", "-c", "user.email=test@example.invalid", "-c", "commit.gpgSign=false", "commit", "-qm", "test");
  const head = git("rev-parse", "HEAD");
  const reviews = join(root, "comments.json"), report = join(root, "code.sarif");
  const comments = JSON.parse(fixture("reports/reviews.json"));
  for (const c of comments) c.commit_id = head;
  comments.push({...comments[0], id: 808, user: {login:"PRIVATE_LOGIN"}, line:1});
  writeFileSync(reviews, JSON.stringify(comments));
  writeFileSync(report, fixture("reports/review.sarif"));
  const client = new Client({name:"audit-reviews", version:"1"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[script, "--root", root, "--audit-sarif", report, "--audit-github-reviews", reviews],
  }));
  const audit = (args = {}) => client.callTool({name:"alchemi_audit", arguments:args});
  assert.equal((await audit({sarif:report})).isError,true);
  const output = await audit();
  assert.ok(!output.isError,JSON.stringify(output.content));
  assert.doesNotMatch(JSON.stringify(output),/PRIVATE_|diff_hunk|snippet|reviewBody/);
  const r = output.structuredContent;
  assert.equal(r.verdict, "failed");
  assert.equal(r.reviewInputs.comments,3);
  assert.equal(r.reviewInputs.revision,head);
  assert.equal(r.reviewInputs.overlaps.length,1);
  assert.equal(r.reviewInputs.overlaps[0].length,4);
  assert.equal(r.issues.filter(i=>i.rule==="github.other").length,1);
  assert.equal(consistentReviews(r,1,true),true);
  assert.equal(consistentReviews(r,1,false),false);
  for (const change of [
    x=>x.reviewInputs.overlaps.pop(), x=>x.reviewInputs.overlaps[0].reverse(),
    x=>x.reviewInputs.sarifFindings++, x=>x.reviewInputs.comments--,
    x=>x.issues.find(i=>i.rule==="github.greptile").line++,
    x=>x.summary.blockers--, x=>delete x.reviewInputs,
  ]) {
    const changed = structuredClone(r);
    change(changed);
    assert.equal(consistentReviews(changed,1,true),false);
  }
  const pinned = new Client({name:"pinned-reviews", version:"1"});
  t.after(() => pinned.close());
  await pinned.connect(new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[script, "--root", root, "--audit-sarif", report, "--audit-github-reviews", reviews,
      "--audit-review-id", r.reviewInputs.id],
  }));
  const again = () => pinned.callTool({name:"alchemi_audit", arguments:{}});
  assert.equal((await again()).structuredContent.reviewInputs.id, r.reviewInputs.id);
  writeFileSync(report, fixture("reports/review.sarif")+"\n");
  assert.equal((await again()).isError, true);
  assert.notEqual((await audit()).structuredContent.reviewInputs.id, r.reviewInputs.id);
  writeFileSync(file, fixture("math/sum.ts")+"\n");
  const stale = await audit();
  assert.equal(stale.isError, true);
  assert.doesNotMatch(JSON.stringify(stale),/PRIVATE_|comment #/);
});

test("operator-selected integrity checks include clean files on the first audit", async t => {
  const dir=mkdtempSync(join(tmpdir(),"alchemi-hashes-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"root"), report=join(dir,"scan.sarif");
  mkdirSync(root);
  const log=JSON.parse(fixture("reports/price-hashed.sarif"));
  log.runs[0].results=[];
  writeFileSync(report,JSON.stringify(log));
  for (const file of ["src/price.mjs","test/price.test.mjs"]) {
    mkdirSync(join(root,file.split("/")[0]));
    writeFileSync(join(root,file),fixture("review-pricing/"+file));
  }
  const git=(...args)=>execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","fixture");
  for (const flags of [["--audit-sarif-integrity","web"],["--audit-sarif",report,"--audit-sarif-integrity","off"]]) {
    const result=spawnSync(process.execPath,[script,"--root",root,...flags],{encoding:"utf8"});
    assert.equal(result.status,2);
    assert.match(result.stderr,/--audit-sarif-integrity/);
  }
  const client=new Client({name:"clean-report",version:"1"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[script,"--root",root,"--audit-sarif",report,"--audit-sarif-integrity","web"],
  }));
  const audit=(args={})=>client.callTool({name:"alchemi_audit",arguments:args});
  assert.equal((await audit({sarifIntegrity:"listed"})).isError,true);
  const output=await audit();
  assert.ok(!output.isError,JSON.stringify(output.content));
  for (const row of log.runs[0].artifacts) assert.ok(!JSON.stringify(output).includes(row.hashes["sha-256"]));
  const result=output.structuredContent;
  assert.equal(result.verdict,"incomplete");
  assert.deepEqual(result.reviewInputs.sarifIntegrity,{scope:"web",files:2,webFiles:2,runs:1});
  assert.equal(consistentReviews(result,1,false,"web"),true);
  assert.equal(consistentReviews(result,1,false,"listed"),false);
  assert.equal(consistentReviews(result,1,false),false);
  for (const patch of [{files:1},{webFiles:0},{webFiles:3,files:3},{runs:0}]) {
    const changed=structuredClone(result);
    Object.assign(changed.reviewInputs.sarifIntegrity,patch);
    assert.equal(consistentReviews(changed,1,false,"web"),false);
  }
  const file=join(root,"test/price.test.mjs"), original=fixture("review-pricing/test/price.test.mjs");
  writeFileSync(file,original+"\n");
  assert.equal((await audit()).isError,true);
  writeFileSync(file,original);
  assert.equal((await audit()).structuredContent.reviewInputs.id,result.reviewInputs.id);
  writeFileSync(join(root,"added.ts"),"");
  assert.equal((await audit()).isError,true);
});
