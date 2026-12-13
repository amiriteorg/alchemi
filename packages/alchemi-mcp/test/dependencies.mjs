import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { auditReport } from "../dist/audit.js";
import { consistentDependencies } from "../dist/dependency.js";

const script = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const fixture = file => new URL("../../../fixtures/" + file, import.meta.url);

test("only the operator selects Snyk coverage and pins", () => {
  const input = ["--audit-snyk", join(tmpdir(),"export.json")];
  for (const flags of [
    ["--audit-snyk-scope","all"],["--audit-snyk","local.json"],
    [...input,"--audit-snyk-id","invalid"],[...input,"--audit-snyk-scope","web"],
    [...input,"--enable-repairs","--audit-spec",join(tmpdir(),"spec.json"),
      "--sandbox-image","sha256:"+"a".repeat(64),"--docker-socket",join(tmpdir(),"socket")],
  ]) {
    const out = spawnSync(process.execPath,[script,"--root",tmpdir(),...flags],{encoding:"utf8"});
    assert.equal(out.status,2);
    assert.match(out.stderr,/--audit-snyk|separate session/);
  }
});

test("reconcile lockfile evidence over stdio, including zero findings and stale inputs", async t => {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-npm-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project"), input = join(dir,"snyk.json");
  cpSync(fixture("dependency-demo"),root,{recursive:true});
  cpSync(fixture("reports/snyk-npm.json"),input);
  const git = (...args) => execFileSync("git",args,{cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("add",".");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
  async function connect(...extra) {
    const client = new Client({name:"npm-audit",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({
      command:process.execPath,stderr:"pipe",
      args:[script,"--root",root,"--audit-snyk",input,"--audit-snyk-scope","all",...extra],
    }));
    return (args={})=>client.callTool({name:"alchemi_audit",arguments:args});
  }
  const audit = await connect();
  assert.equal((await audit({snyk:input})).isError,true);
  const output = await audit();
  assert.ok(!output.isError,JSON.stringify(output.content));
  assert.doesNotMatch(JSON.stringify(output),/PRIVATE_/);
  const r = output.structuredContent;
  assert.equal(r.verdict,"failed");
  assert.equal(r.summary.unverified,1);
  assert.equal(r.snykInputs.projects[0].paths,3);
  assert.deepEqual(r.issues[0].dependency.via,["@demo/cart@2.1.0","@demo/printer@3.0.0"]);
  assert.ok(consistentDependencies(r,"all"));
  assert.ok(!consistentDependencies(r,"listed"));
  assert.ok(!consistentDependencies(r,undefined));
  for (const change of [
    a=>delete a.snykInputs, a=>a.snykInputs.lockfiles++,
    a=>a.snykInputs.unlisted=["package-lock.json"],
    a=>a.snykInputs.projects[0].paths++, a=>a.snykInputs.projects[0].lockfile="../package-lock.json",
    a=>delete a.issues[1].dependency, a=>a.issues[0].priority="review",
    a=>a.issues[0].dependency.via.reverse(), a=>a.issues[0].dependency.via[0]="invalid",
    a=>a.issues[1]=a.issues[0],
  ]) {
    const copy = structuredClone(r);
    change(copy);
    assert.equal(consistentDependencies(copy,"all"),false);
  }
  const partial = structuredClone(r);
  partial.snykInputs.scope="listed";
  partial.snykInputs.lockfiles=2;
  partial.snykInputs.unlisted=["other/package-lock.json"];
  assert.ok(consistentDependencies(partial,"listed"));
  partial.snykInputs.unlisted=["package-lock.json"];
  assert.ok(!consistentDependencies(partial,"listed"));
  const malformed = structuredClone(r);
  malformed.issues[0].dependency.fixedIn=["https://example.invalid"];
  assert.equal(auditReport.safeParse(malformed).success,false);
  const pinned = await connect("--audit-snyk-id",r.snykInputs.id);
  assert.equal((await pinned()).structuredContent.snykInputs.id,r.snykInputs.id);
  const clean = JSON.parse(readFileSync(input,"utf8"));
  writeFileSync(input,JSON.stringify({...clean,ok:true,uniqueCount:0,vulnerabilities:[]}));
  assert.equal((await pinned()).isError,true);
  const preview = (await audit()).structuredContent;
  assert.equal(preview.snykInputs.projects[0].advisories,0);
  assert.equal(preview.verdict,"incomplete");
  assert.equal(preview.snapshotId,r.snapshotId);
});
