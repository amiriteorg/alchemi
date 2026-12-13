import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";

test("repair is tied to the latest failing checkout and returns evidence only", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-repair-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  mkdirSync(root);
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(dir, "independent.json");
  writeFileSync(spec, JSON.stringify({version:1,requirements:[{
    id:"PRICE", title:"PRIVATE_CLAIM", cases:[
      {module:"math.mjs",export:"price",args:[0],expect:0},
      {module:"math.mjs",export:"price",args:[2],expect:8},
    ],
  }]}));
  const file = join(root,"math.mjs");
  const source = "export function price(n) { return n * 3; }";
  writeFileSync(file,source+"\n");
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,"--enable-repairs"],
  });
  const client = new Client({name:"repair-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  const audit = () => client.callTool({name:"alchemi_audit",arguments:{}});
  const verify = async (snapshotId, extra = "") => {
    const unifiedDiff = `--- a/math.mjs
+++ b/math.mjs
@@ -1 +1 @@
-${source}
+export function price(n) { ${extra}return n * 4; } // PRIVATE_DIFF_€
`;
    const result = await client.callTool({name:"alchemi_verify_repair",arguments:{snapshotId,unifiedDiff}});
    assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
    return result;
  };
  assert.equal((await verify("a".repeat(64))).isError,true);
  const report = await audit();
  assert.equal(report.structuredContent.verdict,"failed");
  const snapshot = report.structuredContent.snapshotId;
  assert.equal((await verify("b".repeat(64))).isError,true);
  const advisory = await verify(snapshot,"debugger; ");
  assert.ok(!advisory.isError,JSON.stringify(advisory.content));
  assert.equal(advisory.structuredContent.verified,false);
  assert.ok(advisory.structuredContent.attempts[0].newIssues.some(i => i.rule.includes("debugger")));
  const result = await verify(snapshot);
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.equal(result.structuredContent.verified,true);
  const trial = result.structuredContent.attempts[0];
  assert.equal(trial.candidate.snapshotId,trial.confirmation.snapshotId);
  assert.deepEqual(trial.resolved,["PRICE case 2"]);
  assert.equal(readFileSync(file,"utf8"),source+"\n");
  writeFileSync(file,source+"\n// stale\n");
  assert.equal((await verify(snapshot)).isError,true);
  writeFileSync(file,source.replace("* 3","* 4")+"\n");
  assert.equal((await audit()).structuredContent.verdict,"passed");
  writeFileSync(file,source+"\n");
  assert.equal((await verify(snapshot)).isError,true);
});
