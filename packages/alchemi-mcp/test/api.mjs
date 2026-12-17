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
import { consistentRepair } from "../dist/repair.js";
import { challengeSlots, consistentChallenge } from "../dist/challenge.js";

test("the client can verify a stateful HTTP fix and identify the missed reads", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-api-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/audit-api", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir, "acceptance.json");
  const config = JSON.parse(readFileSync(join(root, "alchemi.audit.json"), "utf8"));
  const req = config.requirements[0];
  req.title = "PRIVATE_CLAIM";
  req.api[0].steps[1].json.memo = "PRIVATE_INPUT";
  req.api[0].steps.push({method:"GET",path:"/PRIVATE_ROUTE",expect:{status:404,empty:true}});
  writeFileSync(spec,JSON.stringify(config));
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const client = new Client({name:"api-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-challenges","--enable-repairs"],
  }));
  async function call(name,args={}) {
    const result = await client.callTool({name, arguments:args});
    assert.ok(!result.isError,JSON.stringify(result.content));
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|"quantity"|"seats"/);
    return result.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  const step = audit.requirements[0].api[0].steps[2];
  assert.equal(step.actualStatus,200);
  assert.deepEqual(step.mismatches,["json"]);
  for (const change of [{mismatches:[]},{status:"passed"},{elapsedMs:null},{actualStatus:400}]) {
    const invalid = structuredClone(audit);
    Object.assign(invalid.requirements[0].api[0].steps[2],change);
    assert.equal(consistentChecks(invalid),false);
  }
  const file = join(root,"src/cart.mjs");
  const original = readFileSync(file,"utf8");
  const unifiedDiff = "--- a/src/cart.mjs\n+++ b/src/cart.mjs\n@@ -4 +4 @@\n-  if (quantity < 4) seats = quantity;\n+  if (quantity <= 4) seats = quantity;\n";
  const repair = await call("alchemi_verify_repair",{snapshotId:audit.snapshotId,unifiedDiff});
  const reads = ["CART api 1 step 3","CART api 1 step 6"];
  assert.equal(repair.verified,true);
  assert.deepEqual(repair.attempts[0].resolved,reads);
  assert.equal(readFileSync(file,"utf8"),original);
  assert.equal(consistentRepair(repair,0,audit.snapshotId,image,unifiedDiff),false);
  writeFileSync(file,original.replace("quantity < 4","quantity <= 4"));
  const green = await call("alchemi_audit");
  assert.equal(green.verdict,"passed");
  assert.equal(green.snapshotId,repair.attempts[0].confirmation.snapshotId);
  const challenge = await call("alchemi_challenge_tests",{snapshotId:green.snapshotId});
  assert.ok(challenge.trials.some(t => t.file==="src/cart.mjs" && reads.every(k=>t.witnesses.includes(k))));
  assert.equal(consistentChallenge(challenge,1,green.snapshotId,image,challengeSlots(green)),true);
  assert.equal(consistentChallenge(challenge,1,green.snapshotId,image,new Map()),false);
});
