import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { challengeSlots, consistentChallenge } from "../dist/challenge.js";

test("challenge a passing audit and confirm a missed requirement without disclosing source", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-challenge-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/challenge-discount", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir,"acceptance.json");
  const contract = JSON.parse(readFileSync(join(root,"alchemi.audit.json"),"utf8"));
  contract.requirements[0].title = "PRIVATE_CLAIM";
  writeFileSync(spec,JSON.stringify(contract));
  const file = join(root,"src/price.mjs");
  const original = readFileSync(file,"utf8") + "// PRIVATE_SOURCE\n";
  writeFileSync(file,original);
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs","--session-usage"],
  });
  const client = new Client({name:"challenge-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  const audit = () => client.callTool({name:"alchemi_audit", arguments:{}});
  const challenge = snapshotId => client.callTool({name:"alchemi_challenge_tests", arguments:{snapshotId}});
  assert.equal((await challenge("a".repeat(64))).isError,true);
  const baseline = (await audit()).structuredContent;
  assert.equal(baseline.verdict,"passed");
  const id = baseline.snapshotId;
  assert.equal((await client.callTool({name:"alchemi_verify_repair",arguments:{snapshotId:id,unifiedDiff:"x"}})).isError,true);
  const result = await challenge(id);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  const report = result.structuredContent;
  assert.equal(report.verdict,"gaps");
  assert.equal(report.summary.detected,2);
  assert.deepEqual(report.trials[0].witnesses,["BULK case 1"]);
  assert.equal(readFileSync(file,"utf8"),original);
  assert.ok(consistentChallenge(report,1,id,image,challengeSlots(baseline)));
  for (const labels of [["BULK case 2"],["UNKNOWN case 1"],["BULK journey 1"],["BULK case 1","BULK case 1"]]) {
    const changed = structuredClone(report);
    const gap = changed.trials.find(t=>t.witnesses.length);
    gap.witnesses = labels;
    for (const run of gap.runs) run.failures = run.mismatches = labels;
    assert.equal(consistentChallenge(changed,1,id,image,challengeSlots(baseline)),false,labels.join(", "));
  }
  for (const tamper of [
    r => r.summary.confirmedGaps++,
    r => r.trials[0].runs.pop(),
    r => r.trials[0].witnesses.pop(),
    r => r.trials[1].snapshotId = id,
    r => r.baseline[0].test = "failed",
  ]) {
    const changed = structuredClone(report);
    tamper(changed);
    assert.equal(consistentChallenge(changed,1,id,image,challengeSlots(baseline)),false);
  }
  writeFileSync(file,original.replace(">=",">"));
  assert.equal((await challenge(id)).isError,true);
  assert.equal((await audit()).structuredContent.verdict,"failed");
  writeFileSync(file,original);
  assert.equal((await challenge(id)).isError,true);
  const usage = await client.callTool({name:"alchemi_session_usage",arguments:{}});
  assert.deepEqual(usage.structuredContent.tools.filter(t=>t.requests),[
    {name:"alchemi_audit",requests:2},
    {name:"alchemi_challenge_tests",requests:4},
    {name:"alchemi_verify_repair",requests:1},
  ]);
  assert.doesNotMatch(JSON.stringify(usage),/PRIVATE_|price\.mjs|BULK/);
});
