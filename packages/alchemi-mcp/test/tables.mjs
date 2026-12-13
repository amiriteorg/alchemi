import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";

import { auditReport, consistentChecks, tableOutcomes } from "../dist/audit.js";
import { consistentRepair } from "../dist/repair.js";

function checkout(t) {
  const dir = mkdtempSync(join(tmpdir(), "alchemi-table-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const root = join(dir, "project");
  mkdirSync(root);
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  const commit = () => git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  return {root,dir,git,commit};
}

async function connect(t,root,spec,...extra) {
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,...extra],
  });
  const client = new Client({name:"table-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  return client;
}

test("table evidence covers each position and binds repairs to the audited rules", async t => {
  const {root,dir,commit} = checkout(t);
  commit();
  const spec = join(dir, "independent.json");
  const table = {
    module:"math.mjs", export:"price", inputs:[{range:[9,11]},{values:["PRIVATE_INPUT"]}],
    rows:[
      {when:[{lt:10},"any"],then:{linear:{arg:1,multiply:5}}},
      {when:[{gte:10},"any"],then:{linear:{arg:1,multiply:4}}},
    ],
  };
  const save = () => writeFileSync(spec, JSON.stringify({
    version:1,requirements:[{id:"PRICE", title:"PRIVATE_CLAIM", table}],
  }));
  save();
  const file = join(root,"math.mjs");
  const source = "export function price(n) { return n * (n > 10 ? 4 : 5); }";
  writeFileSync(file,source+"\n");
  const client = await connect(t,root,spec,"--enable-repairs");
  const audit = () => client.callTool({name:"alchemi_audit",arguments:{}});
  const response = await audit();
  assert.ok(!response.isError,JSON.stringify(response.content));
  assert.doesNotMatch(JSON.stringify(response),/PRIVATE_|Expected 40/i);
  const a = response.structuredContent;
  assert.equal(a.verdict,"failed");
  const coverage = a.requirements[0].table;
  assert.deepEqual(coverage.shape,[3,1]);
  assert.deepEqual(coverage.cells[1],{row:2,positions:[2,1]});
  const required = tableOutcomes(a);
  assert.equal(required.size,3);
  assert.equal(required.get("PRICE case 2"),"failed");
  assert.ok(consistentChecks(a));
  for (const change of [
    r => r.table.cells.pop(),
    r => r.table.cells.reverse(),
    r => r.table.firstCase++,
    r => r.table.cells[0].row = 2,
    r => r.cases[1].module = "other.mjs",
    r => r.cases[0].maxMedianMs = 1,
  ]) {
    const changed = structuredClone(a);
    change(changed.requirements[0]);
    assert.equal(consistentChecks(changed),false);
  }
  const duplicated = structuredClone(a);
  duplicated.requirements.push(structuredClone(a.requirements[0]));
  duplicated.summary.failed++;
  assert.equal(consistentChecks(duplicated),false);
  const preview = structuredClone(a);
  preview.image = null;
  for (const c of preview.requirements[0].cases) {
    Object.assign(c,{status:"failed",samples:0,medianMs:null});
  }
  assert.equal(consistentChecks(preview),false);
  const leaked = structuredClone(a);
  leaked.requirements[0].table.inputs = table.inputs;
  assert.equal(auditReport.safeParse(leaked).success,false);

  const snapshotId = a.snapshotId;
  const unifiedDiff = ["--- a/math.mjs","+++ b/math.mjs","@@ -1 +1 @@",
    "-"+source,"+"+source.replace(">",">="),""].join("\n");
  const verify = () => client.callTool({name:"alchemi_verify_repair",arguments:{snapshotId,unifiedDiff}});
  const result = await verify();
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE_|Expected 40/i);
  const repair = result.structuredContent;
  const trial = repair.attempts[0];
  assert.equal(repair.verified,true);
  assert.deepEqual(trial.resolved,["PRICE case 2"]);
  const valid = () => consistentRepair(repair,0,snapshotId,a.image,unifiedDiff,undefined,{},required);
  assert.ok(valid());
  for (const run of [repair.baseline,trial.candidate,trial.confirmation]) {
    delete run.outcomes["PRICE case 1"];
  }
  assert.equal(valid(),false);
  assert.equal(readFileSync(file,"utf8"),source+"\n");

  // Equivalent for the declared inputs, but the reviewed rules have changed.
  table.rows[0].when[0] = {lte:9};
  save();
  assert.equal((await verify()).isError,true);
});

test("review findings stay separate from the results of running the pricing table", async t => {
  const {root,dir,git,commit} = checkout(t);
  const fixture = path => fileURLToPath(new URL("../../../fixtures/"+path,import.meta.url));
  const module = "src/price.mjs";
  const source = readFileSync(fixture("rewrite-price/"+module),"utf8");
  mkdirSync(join(root,"src"));
  const file = join(root,module);
  const spec = fixture("decision-tables/bulk.json");
  const sarif = join(dir,"in.sarif");
  const reviews = join(dir,"reviews.json");
  const report = readFileSync(fixture("reports/review.sarif"),"utf8");
  writeFileSync(sarif,report.replace("math/sum.ts",module).replace('"startLine": 3','"startLine": 2'));
  const client = await connect(t,root,spec,"--audit-sarif",sarif,"--audit-github-reviews",reviews);
  for (const corrected of [false,true]) {
    writeFileSync(file,corrected ? source.replace("items > 10","items >= 10") : source);
    git("add",module);
    commit();
    const head = git("rev-parse","HEAD").toString().trim();
    const comments = JSON.parse(readFileSync(fixture("reports/reviews.json"),"utf8"));
    for (const c of comments) Object.assign(c,{path:module,line:2,start_line:2,start_side:"RIGHT",commit_id:head});
    writeFileSync(reviews,JSON.stringify(comments));
    const reply = await client.callTool({name:"alchemi_audit",arguments:{}});
    assert.ok(!reply.isError,JSON.stringify(reply.content));
    assert.doesNotMatch(JSON.stringify(reply),/PRIVATE_/);
    const a = reply.structuredContent;
    assert.equal(a.reviewInputs.revision,head);
    assert.deepEqual(a.reviewInputs.overlaps[0].map(i=>a.issues[i].rule),[
      "sarif.Snyk%20Code.javascript/SyntheticRule","github.coderabbit","github.greptile",
    ]);
    assert.equal(tableOutcomes(a).get("BULK case 2"),corrected ? "passed" : "failed");
    assert.equal(a.requirements[0].status,corrected ? "passed" : "failed");
    assert.equal(a.verdict,"failed"); // The synthetic high priority SARIF finding still blocks.
  }
});
