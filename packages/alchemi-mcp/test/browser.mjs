// Exercise the complete stdio → CLI → isolated browser → report path.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { auditReport, consistentChecks } from "../dist/audit.js";

test("isolated browser audit returns metrics and omits form inputs and page contents", async t => {
  const root = mkdtempSync(join(tmpdir(), "alchemi browser "));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const git = (...args) => execFileSync("git", args, {cwd:root, env:{PATH:process.env.PATH}});
  git("init","-q");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false",
    "commit","-qm","base","--allow-empty");
  const spec = join(root, "independent.json");
  writeFileSync(spec, JSON.stringify({version:1,requirements:[{
    id:"GREET", title:"PRIVATE_CLAIM", journeys:[{
      page:"index.html",viewport:"mobile",
      performance:{maxAssetBytes:4096,maxLayoutCount:1000,maxScriptMs:5000,maxBlockingResources:0},
      steps:[{action:"fill",id:"name",value:"PRIVATE_INPUT"}],
      expect:[{id:"greeting",text:"PRIVATE_INPUT"}],
    }],
  }]}));
  const html = `<!doctype html><html lang="en"><head><title>Greetings</title>
    <meta name="viewport" content="width=device-width, initial-scale=1"></head>
    <body><main><h1>Greetings</h1><label for="name">Name</label><input id="name">
    <output id="greeting">PRIVATE_PAGE</output></main></body></html>`;
  writeFileSync(join(root,"index.html"),html);
  const transport = new StdioClientTransport({
    command:process.execPath, stderr:"pipe",
    args:[fileURLToPath(new URL("../dist/server.js",import.meta.url)),"--root",root,
      "--audit-spec",spec,"--sandbox-image",process.env.ALCHEMI_BROWSER_IMAGE,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET],
  });
  const client = new Client({name:"browser-test",version:"1.0.0"});
  t.after(() => client.close());
  await client.connect(transport);
  for(const verdict of ["failed","passed"]) {
    if(verdict==="passed"){
      writeFileSync(join(root,"index.html"),html.replace("</main>",`<script>
        document.getElementById("name").oninput = e => document.getElementById("greeting").value = e.target.value;
      </script></main>`));
    }
    const result = await client.callTool({name:"alchemi_audit",arguments:{}});
    assert.ok(!result.isError,JSON.stringify(result.content));
    assert.equal(result.structuredContent.verdict,verdict);
    assert.equal(result.structuredContent.summary.browserAssets,1);
    const journey = result.structuredContent.requirements[0].journeys[0];
    assert.equal(journey.status,verdict);
    assert.equal(journey.overflowPx,0);
    assert.ok(journey.loadMs>0);
    assert.equal(journey.completedSteps,1);
    assert.deepEqual(journey.changedAssets,["index.html"]);
    assert.deepEqual(journey.mismatches,verdict==="passed"?[]:["greeting"]);
    assert.equal(journey.performance.sample.assetBytes,readFileSync(join(root,"index.html")).length);
    assert.equal(journey.performance.sample.blockingResources,0);
    assert.ok(consistentChecks(result.structuredContent));
    if (verdict==="passed") {
      for (const change of [
        j=>j.performance.sample.assetBytes=4097,
        j=>j.performance.sample=null,
        j=>j.performance.sample.scriptMs=null,
        j=>delete j.selectors,
        j=>j.performance.limits={},
      ]) {
        const forged=structuredClone(result.structuredContent);
        change(forged.requirements[0].journeys[0]);
        assert.ok(!consistentChecks(forged));
      }
      const extra=structuredClone(result.structuredContent);
      extra.requirements[0].journeys[0].performance.sample.url="PRIVATE_PAGE";
      assert.ok(!auditReport.safeParse(extra).success);
    }
    assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  }
});
