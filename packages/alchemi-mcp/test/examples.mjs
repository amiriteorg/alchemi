import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentChecks } from "../dist/audit.js";

const server = fileURLToPath(new URL("../dist/server.js",import.meta.url));

test("an operator example file needs an independent contract and an absolute path", () => {
  for (const extra of [["--audit-examples",join(tmpdir(),"list.md")],
    ["--audit-spec",join(tmpdir(),"contract.json"),"--audit-examples","list.md"]]) {
    const r = spawnSync(process.execPath,[server,"--root",tmpdir(),...extra],{encoding:"utf8"});
    assert.equal(r.status,2);
    assert.match(r.stderr,/--audit-examples/);
  }
});

test("an agent can verify and challenge documented behavior without receiving example data", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-examples-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/documented-pricing", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root,env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");

  const spec = join(dir, "operator.json"), docs = join(dir, "examples.md");
  writeFileSync(spec,JSON.stringify({version:1,requirements:[{
    id:"PLAN",title:"PRIVATE_TITLE",cases:[{module:"src/price.mjs",export:"price",args:[3],expect:15}],
  }]}));
  const readme = readFileSync(join(root, "README.md"), "utf8") + "\nPRIVATE_PROSE\n";
  writeFileSync(docs, readme);
  const client = new Client({name:"examples-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[server,"--root",root,"--audit-spec",spec,"--audit-examples",docs,
      "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs"],
  }));
  async function call(name,args={},fail=false) {
    const out = await client.callTool({name,arguments:args});
    assert.doesNotMatch(JSON.stringify(out),/PRIVATE_|Expected 40|received 50|price\(10\)|"expect"|"args"/);
    assert.equal(Boolean(out.isError),fail,JSON.stringify(out.content));
    return out.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  assert.equal(audit.requirements[0].status,"passed");
  assert.equal(audit.requirements[1].cases[1].status,"failed");
  assert.deepEqual(audit.examples.entries[0].exampleLines,[9,10,11]);
  assert.equal(consistentChecks(audit),true);
  for (const edit of [{line:20},{requirementId:"PLAN"},{exampleLines:[9,9,11]},
    {exampleLines:[10]},{unsupportedLine:7}]) {
    const altered=structuredClone(audit);
    Object.assign(altered.examples.entries[0],edit);
    assert.equal(consistentChecks(altered),false);
  }

  const path = join(root,"src/price.mjs");
  const bad = readFileSync(path,"utf8");
  const good = bad.replace("> 10",">= 10");
  const unifiedDiff = "--- a/src/price.mjs\n+++ b/src/price.mjs\n@@ -2 +2 @@\n-" +
    bad.split("\n")[1] + "\n+" + good.split("\n")[1] + "\n";
  const request = {snapshotId:audit.snapshotId, unifiedDiff};
  writeFileSync(docs,readme+"\n");
  await call("alchemi_verify_repair",request,true);
  writeFileSync(docs,readme);
  const fixed=await call("alchemi_verify_repair",request);
  assert.equal(fixed.verified,true);
  assert.deepEqual(fixed.attempts[0].resolved,["DOC-L6 case 2"]);
  assert.equal(readFileSync(path,"utf8"),bad);
  writeFileSync(path,good);
  const after = await call("alchemi_audit");
  assert.equal(after.verdict,"passed");
  assert.equal(after.snapshotId,fixed.attempts[0].confirmation.snapshotId);
  const challenge = await call("alchemi_challenge_tests",{snapshotId:after.snapshotId});
  assert.equal(challenge.summary.confirmedGaps,1);
  assert.ok(challenge.trials.some(t=>t.witnesses.includes("DOC-L6 case 2")));

  writeFileSync(docs,readme+"~~~ts\nPRIVATE_EXPRESSION()\n~~~\n");
  const partial=await call("alchemi_audit");
  assert.equal(partial.verdict,"incomplete");
  assert.equal(partial.summary.unverified,1);
  assert.equal(partial.examples.entries[1].unsupportedLine,16);
});
