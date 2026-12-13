import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { compareInputs, compareReport, consistentComparison } from "../dist/compare.js";

const server = fileURLToPath(new URL("../dist/server.js",import.meta.url));
test("comparison requires operator configuration", () => {
  for (const reference of ["relative",tmpdir()]) {
    const result = spawnSync(process.execPath,[server,"--root",tmpdir(),"--compare-against",reference],{encoding:"utf8"});
    assert.equal(result.status,2);
    assert.match(result.stderr,/--audit-spec/);
  }
});

test("only the configured reference and latest passing audit can supply comparison inputs", async t => {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-comparison-"));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"candidate");
  cpSync(fileURLToPath(new URL("../../../fixtures/rewrite-price",import.meta.url)),root,{recursive:true});
  const reference = fileURLToPath(new URL("../../../fixtures/challenge-discount",import.meta.url));
  const git = (...args) => execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir,"contract.json");
  const contract = JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  contract.requirements[0].title="PRIVATE_CLAIM";
  contract.requirements[0].cases[0].args.push("PRIVATE_ARG");
  writeFileSync(spec,JSON.stringify(contract));
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const client = new Client({name:"compare-test",version:"1.0.0"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[server,"--root",root,"--audit-spec",spec,"--sandbox-image",image,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--compare-against",reference],
  }));
  const name="alchemi_compare_behavior";
  const invoke = snapshotId=>client.callTool({name,arguments:{snapshotId}},undefined,{timeout:150000});
  const tools=(await client.listTools()).tools;
  const tool=tools.find(t=>t.name===name);
  assert.deepEqual(Object.keys(tool.inputSchema.properties),["snapshotId"]);
  assert.ok(!tools.some(t=>t.name==="alchemi_strengthen_tests"));
  assert.equal((await invoke("a".repeat(64))).isError,true);
  const audit=async()=>(await client.callTool({name:"alchemi_audit",arguments:{}})).structuredContent;
  const first=await audit();
  assert.equal(first.verdict,"passed");
  const result=await invoke(first.snapshotId);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|"args"|"expect"|return items/);
  const r=result.structuredContent;
  assert.equal(r.verdict,"changed");
  assert.equal(r.summary.seeds,2);
  assert.equal(r.summary.generated,4);
  assert.equal(r.trials[2].variation.change,"increment");
  assert.equal(r.trials[2].result,"changed");
  const check=report=>consistentComparison(report,1,compareInputs(first),image);
  assert.ok(check(r));
  for (const tamper of [
    x=>x.snapshotId="a".repeat(64),
    x=>x.referenceSnapshotId=x.snapshotId,
    x=>x.trials[0].module="else.mjs",
    x=>x.trials[2].requirementId="GHOST",
    x=>x.trials[2].reference="failed",
    x=>x.trials[2].comparison="same",
    x=>x.trials[2].variation=null,
    x=>x.trials.pop(),
    x=>x.summary.matched++,
    x=>x.verdict="matched",
  ]) {
    const other=structuredClone(r);
    tamper(other);
    assert.equal(check(other),false);
  }
  assert.equal(compareReport.safeParse({...r,answer:"PRIVATE_OUTPUT"}).success,false);
  const file=join(root,"src/price.mjs");
  const text=readFileSync(file,"utf8");
  writeFileSync(file,text.replace("> 10","> 11"));
  assert.equal((await invoke(first.snapshotId)).isError,true);
  assert.equal((await audit()).verdict,"failed");
  writeFileSync(file,text);
  assert.equal((await invoke(first.snapshotId)).isError,true);
});

test("performance comparisons require operator opt-in and retain every audited workload", async t => {
  const invalid = spawnSync(process.execPath,[server,"--root",tmpdir(),"--compare-performance"],{encoding:"utf8"});
  assert.equal(invalid.status,2);
  assert.match(invalid.stderr,/--compare-against/);
  const dir = mkdtempSync(join(tmpdir(),"alchemi-timing-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"candidate");
  cpSync(fileURLToPath(new URL("../../../fixtures/audit-catalog",import.meta.url)),root,{recursive:true});
  const reference = fileURLToPath(new URL("../../../fixtures/catalog-reference",import.meta.url));
  const spec = join(dir,"external.json");
  const config = JSON.parse(readFileSync(join(reference,"alchemi.audit.json"),"utf8"));
  config.requirements[0].title = "PRIVATE_CLAIM";
  config.requirements[0].cases[0].args.push("PRIVATE_ARG");
  writeFileSync(spec,JSON.stringify(config));
  const git = (...args) => execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const client = new Client({name:"timing-test",version:"1.0.0"});
  t.after(()=>client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath,stderr:"pipe",
    args:[server,"--root",root,"--audit-spec",spec,"--sandbox-image",image,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--compare-against",reference,"--compare-performance"],
  }));
  const name="alchemi_compare_behavior";
  const invoke=snapshotId=>client.callTool({name,arguments:{snapshotId}},undefined,{timeout:150000});
  const audit=async()=>(await client.callTool({name:"alchemi_audit",arguments:{}})).structuredContent;
  const first=await audit();
  assert.equal(first.verdict,"passed");
  const result=await invoke(first.snapshotId);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|"expected"|"args"|return ids/);
  const r=result.structuredContent;
  assert.equal(r.verdict,"regressed");
  assert.equal(r.performance[0].trends[2],"slower");
  assert.equal(r.summary.changed,0);
  const inputs=compareInputs(first);
  const check=report=>consistentComparison(report,1,inputs,image,true);
  assert.ok(check(r));
  assert.equal(consistentComparison(r,1,inputs,image),false);
  assert.equal(consistentComparison(r,0,inputs,image,true),false);
  for(const tamper of [
    x=>delete x.performance,
    x=>x.performance.pop(),
    x=>x.performance.push(x.performance[0]),
    x=>x.performance[0].trial++,
    x=>x.performance[0].reference.maxP95Ms++,
    x=>x.performance[0].reference.input="size",
    x=>x.performance[0].candidate.runs.pop(),
    x=>x.performance[0].candidate.runs[1].levels[2].medianMs=0,
    x=>x.performance[0].candidate.runs[0].levels[1].samplesMs.fill(0),
    x=>x.performance[0].trends[2]="faster",
    x=>x.performance[0].trends=null,
    x=>x.referenceSnapshotId=x.snapshotId,
    x=>x.verdict="matched",
  ]) {
    const other=structuredClone(r);
    tamper(other);
    assert.equal(check(other),false);
  }
  const leaked=structuredClone(r);
  leaked.performance[0].expected=[1,2,3];
  assert.equal(compareReport.safeParse(leaked).success,false);
  delete config.requirements[0].cases[0].scaling;
  writeFileSync(spec,JSON.stringify(config));
  assert.equal((await invoke(first.snapshotId)).isError,true);
  const plain=await audit();
  assert.equal(plain.verdict,"passed");
  assert.equal((await invoke(plain.snapshotId)).isError,true);
});
