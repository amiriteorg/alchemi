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
