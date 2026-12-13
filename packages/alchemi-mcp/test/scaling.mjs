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

test("an agent can verify a scaling repair and reject inconsistent measurement evidence", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-scaling-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  cpSync(fileURLToPath(new URL("../../../fixtures/audit-catalog", import.meta.url)), root, {recursive:true});
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir, "acceptance.json");
  cpSync(join(root, "alchemi.audit.json"), spec);
  const config = JSON.parse(readFileSync(spec, "utf8"));
  config.requirements[0].title = "PRIVATE_CLAIM";
  writeFileSync(spec, JSON.stringify(config));
  const image = process.env.ALCHEMI_SANDBOX_IMAGE;
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--enable-repairs"],
  });
  const client = new Client({name:"scaling-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  async function call(name,args={}) {
    const result = await client.callTool({name, arguments:args});
    assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
    assert.ok(!result.isError,JSON.stringify(result.content));
    return result.structuredContent;
  }
  const audit = await call("alchemi_audit");
  assert.equal(audit.verdict,"failed");
  const m = audit.requirements[0].cases[0].scaling;
  assert.ok(["growth","tail"].includes(m.reason));
  assert.equal(m.runs.length,2);
  assert.equal(m.runs[0].levels[2].samplesMs.length,21);
  const path = join(root,"src/catalog.mjs");
  const original = readFileSync(path,"utf8");
  const unifiedDiff = "--- a/src/catalog.mjs\n+++ b/src/catalog.mjs\n@@ -2 +2 @@\n-  return ids.filter((id, index) => ids.indexOf(id) === index).length;\n+  return new Set(ids).size;\n";
  const repair = await call("alchemi_verify_repair",{snapshotId:audit.snapshotId,unifiedDiff});
  const key = "CATALOG case 1";
  assert.equal(repair.verified,true);
  assert.equal(repair.attempts[0].confirmation.scaling[key].status,"passed");
  assert.equal(readFileSync(path,"utf8"),original);
  const valid = () => consistentRepair(repair,0,audit.snapshotId,image,unifiedDiff,undefined,{[key]:m});
  assert.equal(valid(),true);
  const confirmed = repair.attempts[0].confirmation.scaling[key];
  confirmed.maxP95Ms += 1;
  assert.equal(valid(),false);
  confirmed.maxP95Ms -= 1;
  confirmed.runs[1].growth += 1;
  assert.equal(valid(),false);
  delete repair.attempts[0].confirmation.scaling;
  assert.equal(valid(),false);
  m.runs[0].levels[0].p95Ms += 1;
  assert.equal(consistentChecks(audit),false);
});
