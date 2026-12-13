import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { consistentChecks } from "../dist/audit.js";
import { consistentChallenge } from "../dist/challenge.js";
import { consistentStrength } from "../dist/strengthen.js";
import { consistentRepair } from "../dist/repair.js";

test("an agent can challenge and verify Python changes only against the audited test suite", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-python-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/python-library", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir, "acceptance.json");
  cpSync(join(root, "alchemi.audit.json"), spec);
  const tests = join(root, "tests/test_checkout.py");
  writeFileSync(tests,readFileSync(tests,"utf8").replace("test_short_loan","test_PRIVATE_NAME")+
    "\nprint('PRIVATE_LOG')\n");
  const image = process.env.ALCHEMI_PYTHON_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs","--enable-strengthening"],
  });
  const client = new Client({name:"python-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  async function call(name,args={}) {
    const result = await client.callTool({name, arguments:args});
    assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  const audit = await call("alchemi_audit");
  const suite = audit.checks[0].suite;
  assert.equal(suite.passed,2);
  assert.equal(suite.framework,"unittest");
  const challenge = await call("alchemi_challenge_tests",{snapshotId:audit.snapshotId});
  assert.equal(challenge.summary.confirmedGaps,1);
  assert.equal(challenge.trials[0].runs[1].suiteId,suite.id);
  const generated = await call("alchemi_strengthen_tests",{snapshotId:audit.snapshotId});
  assert.equal(generated.verified,true);
  assert.equal(generated.retainedSuiteId,suite.id);
  assert.equal(generated.candidateCount,suite.collected + 1);
  const check = r => consistentStrength(r,0,audit.snapshotId,image,new Set(["LOAN case 1"]),new Map(),suite);
  assert.equal(check(generated),true);
  assert.equal(check({...generated,retainedSuiteId:generated.after.baseline[0].suiteId}),false);
  assert.equal(check({...generated,candidateCount:suite.collected}),false);
  const path = join(root,"library/rates.py");
  const broken = readFileSync(path,"utf8").replace("<=","<");
  writeFileSync(path,broken);
  const failure = await call("alchemi_audit");
  assert.equal(failure.verdict,"failed");
  const unifiedDiff = "--- a/library/rates.py\n+++ b/library/rates.py\n@@ -2 +2 @@\n-    return 0 if days < 7 else 2\n+    return 0 if days <= 7 else 2\n";
  const repair = await call("alchemi_verify_repair",{snapshotId:failure.snapshotId,unifiedDiff});
  assert.equal(repair.verified,true);
  assert.equal(repair.attempts[0].confirmation.suiteId,suite.id);
  assert.equal(readFileSync(path,"utf8"),broken);
  const wrong = {...suite, id:"0".repeat(64)};
  assert.equal(consistentChallenge(challenge,1,audit.snapshotId,image,wrong),false);
  assert.equal(consistentRepair(repair,0,failure.snapshotId,image,unifiedDiff,wrong.id),false);
  suite.passed = 0;
  assert.equal(consistentChecks(audit),false);
});
