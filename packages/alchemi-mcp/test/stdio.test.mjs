import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";

const script = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const file = "order details.ts";
const source = "export function total() {\n  debugger;\n  return 3;\n}\n";
const patch = `--- a/${file}
+++ b/${file}
@@ -1,4 +1,3 @@
 export function total() {
-  debugger;
   return 3;
 }
`;

async function project(t, options = []) {
  const root = mkdtempSync(join(tmpdir(), "alchemi mcp "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: root, env: { PATH: process.env.PATH } });
  git("init", "-q");
  writeFileSync(join(root, file), source.replace("  debugger;\n", ""));
  writeFileSync(join(root, "unchanged.js"), "debugger;\n");
  git("add", "--", file, "unchanged.js");
  git("-c", "user.name=Tests", "-c", "user.email=test@example.invalid", "-c", "commit.gpgSign=false", "commit", "-qm", "base");
  writeFileSync(join(root, file), source);
  writeFileSync(join(root, "other.test.js"), "test.only('case', () => {});\n");
  const transport = new StdioClientTransport({
    command: process.execPath, args: [script, "--root", root, ...options], stderr: "pipe"
  });
  const client = new Client({ name: "alchemi-test", version: "1.0.0" });
  t.after(() => client.close());
  await client.connect(transport);
  const call = (name, args = {}) => client.callTool({ name: "alchemi_" + name, arguments: args });
  return { root, git, client, call };
}

test("SDK handshake, diff selection, explanation and read-only patch preview", async t => {
  const { root, git, client, call } = await project(t);
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(tool => tool.name).sort(), [
    "alchemi_audit", "alchemi_check_diff", "alchemi_explain_finding", "alchemi_verify_patch",
  ]);
  assert.ok(tools.every(tool => tool.annotations.readOnlyHint));
  const result = await call("check_diff");
  assert.deepEqual(result.structuredContent.findings.map(f => f.location.file), [file, "other.test.js"]);
  const { findings, filesScanned } = (await call("check_diff", { paths: [file], depth: "fast" })).structuredContent;
  assert.equal(filesScanned, 1);
  assert.equal(findings.length, 1);
  const findingId = findings[0].id;
  const explanation = await call("explain_finding", { findingId });
  assert.equal(explanation.structuredContent.finding.id, findingId);
  assert.match(explanation.structuredContent.guidance, /debugger/);
  const before = git("status", "--porcelain").toString();
  const preview = await call("verify_patch", { findingId, unifiedDiff: patch });
  assert.equal(preview.isError, undefined, JSON.stringify(preview.content));
  assert.equal(preview.structuredContent.findingResolved, true);
  assert.equal(preview.structuredContent.newFindingsIntroduced, 0);
  assert.equal(preview.structuredContent.verified, false);
  assert.equal(preview.structuredContent.buildPassed, null);
  assert.equal(preview.structuredContent.testsPassed, null);
  assert.equal(preview.structuredContent.patch, undefined);
  assert.equal(readFileSync(join(root, file), "utf8"), source);
  assert.equal(git("status", "--porcelain").toString(), before);

  const introduced = patch.replace("+1,3", "+1,4").replace("-  debugger;", "-  debugger;\n+  it.only('x', () => {});");
  const changed = await call("verify_patch", { findingId, unifiedDiff: introduced });
  assert.equal(changed.structuredContent.newFindingsIntroduced, 1);
  assert.equal(changed.structuredContent.verified, false);

  writeFileSync(join(root, file), "// moved\n" + source);
  assert.equal((await call("verify_patch", { findingId, unifiedDiff: patch })).isError, true);
  writeFileSync(join(root, file), source.replace("  debugger;\n", ""));
  const clean = await call("check_diff", {paths: [file]});
  assert.deepEqual(clean.structuredContent.findings, []);
  assert.equal((await call("explain_finding", { findingId })).isError, true);
});

test("rejects stale IDs, arbitrary paths, malformed and cross-file patches", async t => {
  const { call, root } = await project(t);
  if (process.platform !== "win32") symlinkSync(join(root, file), join(root, "link.ts"));
  const scan = await call("check_diff");
  assert.equal(scan.structuredContent.filesScanned, 2);
  const findingId = scan.structuredContent.findings[0].id;
  assert.equal((await call("explain_finding", { findingId: "0".repeat(64) })).isError, true);
  for (const unifiedDiff of [
    patch.replace("a/order", "a/../order"),
    patch.replace("b/order", "b/other"),
    patch + patch,
    patch.replace("return 3", "return 99"),
    patch.replace("+1,3", "+1,4").replace("-  debugger;", "-  debugger;\n+  const = ;"),
  ]) {
    const rejected = await call("verify_patch", { findingId, unifiedDiff });
    assert.equal(rejected.isError, true);
    assert.equal(rejected.structuredContent?.verified, undefined);
  }
  for (const args of [{ paths: ["../x"] }, { paths: ["/tmp/x"] }, { depth: "deep" }, { root: "/" }, { command: "noop" }]) {
    assert.equal((await call("check_diff", args)).isError, true);
  }
  writeFileSync(join(root, file), "const = ; // PRIVATE_SOURCE\n");
  const failed = await call("check_diff");
  assert.equal(failed.isError, true);
  assert.ok(!JSON.stringify(failed).includes("PRIVATE_SOURCE"));
  assert.equal((await call("explain_finding", { findingId })).isError, true);
  assert.equal((await call("check_diff", { paths: ["other.test.js"] })).structuredContent.filesScanned, 1);
});

test("removing one duplicate does not resolve a different occurrence", async t => {
  const { root, call } = await project(t);
  writeFileSync(join(root, file), "debugger;\ndebugger;\n");
  const scan = await call("check_diff", { paths: [file] });
  const [, second] = scan.structuredContent.findings;
  const unifiedDiff = `--- a/${file}\n+++ b/${file}\n@@ -1,2 +1 @@\n-debugger;\n debugger;\n`;
  const result = await call("verify_patch", { findingId: second.id, unifiedDiff });
  assert.equal(result.structuredContent.findingResolved, false);
});

test("rejects oversized requests, excess findings and policy changes", async t => {
  const { root, call } = await project(t);
  const initial = await call("check_diff", { paths: [file] });
  const findingId = initial.structuredContent.findings[0].id;
  const huge = await call("verify_patch", { findingId, unifiedDiff: "λ".repeat(33000) });
  assert.equal(huge.isError, true);
  writeFileSync(join(root, ".alchemi.toml"), 'disabled_rules = ["alchemi.quality.focused-test"]\n');
  const stale = await call("verify_patch", { findingId, unifiedDiff: patch });
  assert.equal(stale.isError, true);
  writeFileSync(join(root, file), "debugger;\n".repeat(201));
  const tooMany = await call("check_diff");
  assert.equal(tooMany.isError, true);
  assert.match(tooMany.content[0].text, /200/);
  assert.equal(tooMany.structuredContent, undefined);
});

test("audit checks the full checkout and preserves the diff cache without exposing raw claims", async t => {
  const { call, root } = await project(t);
  const findingId = (await call("check_diff")).structuredContent.findings[0].id;
  writeFileSync(join(root, "README.md"), "## Features\n- PRIVATE_CLAIM\n");
  const response = await call("audit");
  assert.ok(!response.isError, JSON.stringify(response.content));
  const result = response.structuredContent;
  assert.equal(result.verdict, "failed");
  assert.equal(result.summary.unverified, 1);
  assert.equal(result.image, null);
  assert.equal(result.requirements[0].status, "unverified");
  assert.ok(result.issues.some(i => i.file === "unchanged.js"));
  assert.ok(result.impact.changed.includes(file));
  assert.ok(!JSON.stringify(response).includes("PRIVATE_CLAIM"));
  assert.equal((await call("explain_finding", { findingId })).structuredContent.finding.id, findingId);
  assert.equal((await call("audit", { spec: "/tmp/other.json" })).isError, true);
  rmSync(join(root, "other.test.js"));
  assert.equal((await call("audit")).structuredContent.verdict, "incomplete");
  writeFileSync(join(root, "alchemi.audit.json"), "PRIVATE_INVALID");
  const bad = await call("audit");
  assert.ok(bad.isError);
  assert.ok(!JSON.stringify(bad).includes("PRIVATE_INVALID"));
});

test("audit preserves browser evidence gaps without returning input values", async t => {
  const { call, root } = await project(t);
  writeFileSync(join(root, "index.html"), "<p id='total'>PRIVATE_TEXT</p>");
  writeFileSync(join(root, "alchemi.audit.json"), JSON.stringify({
    version: 1, requirements: [{ id: "SALE", title: "Test", journeys: [{
      page: "index.html", viewport: "mobile", steps: [{action: "fill", id: "amount", value: "PRIVATE_VALUE"}],
      expect: [{id: "total", text: "PRIVATE_TEXT"}],
    }] }],
  }));
  const result = await call("audit");
  const journey = result.structuredContent.requirements[0].journeys[0];
  assert.equal(journey.viewport, "mobile");
  assert.equal(journey.status, "unverified");
  assert.equal(journey.accessibility, null);
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
});

test("a configured checklist stays static without Docker and cannot be replaced by the client", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi brief "));
  t.after(() => rmSync(dir, {recursive: true, force: true}));
  const spec = join(dir, "contract.json"), checklist = join(dir, "brief.md");
  writeFileSync(spec, JSON.stringify({version: 1, requirements: []}));
  writeFileSync(checklist, [
    "- [x] `TOTAL` PRIVATE_TITLE",
    "| Module | Export | Args | Expect |",
    "| --- | --- | --- | --- |",
    '| order details.ts | total | ["PRIVATE_INPUT"] | "PRIVATE_EXPECT" |',
  ].join("\n"));
  const { call, root } = await project(t, ["--audit-spec", spec, "--audit-checklist", checklist]);
  rmSync(join(root, "other.test.js"));
  const answer = await call("audit");
  assert.ok(!answer.isError, JSON.stringify(answer.content));
  assert.doesNotMatch(JSON.stringify(answer), /PRIVATE_/);
  const a = answer.structuredContent;
  assert.equal(a.verdict, "incomplete");
  assert.equal(a.image, null);
  assert.equal(a.checklist.entries[0].requirementId, "TOTAL");
  assert.deepEqual(a.checklist.entries[0].exampleLines, [4]);
  assert.equal(a.requirements[0].cases[0].samples, 0);
  assert.equal((await call("audit", { checklist: "/other.md" })).isError, true);
  writeFileSync(checklist, "# Empty");
  assert.equal((await call("audit")).isError, true);
});

test("route policy changes invalidate previews and suppress literal values", async t => {
  const { root, call } = await project(t);
  const policy = join(root, ".alchemi.toml");
  writeFileSync(policy, 'version = 2\n[project]\nrequired_route_guard = "authorize"\n');
  const initial = await call("check_diff", { paths: [file] });
  const findingId = initial.structuredContent.findings[0].id;
  writeFileSync(policy, 'version = 2\n[project]\nrequired_route_guard = "permit"\n');
  assert.equal((await call("verify_patch", { findingId, unifiedDiff: patch })).isError, true);
  writeFileSync(join(root, file), 'router.get("/demo", authorize, show);\nconst apiKey = "PRIVATE_SYNTHETIC";\n');
  const result = await call("check_diff", { paths: [file] });
  assert.doesNotMatch(JSON.stringify(result), /PRIVATE_|\/demo/);
  assert.deepEqual(result.structuredContent.findings.map(f => f.ruleId),
    ["alchemi.security.route-guard", "alchemi.security.credential-literal"]);
});
