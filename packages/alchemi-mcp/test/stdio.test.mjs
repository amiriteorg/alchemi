import { test } from "node:test";
import { countRequests } from "../dist/session-usage.js";
import { appStoreReport, consistentAppStore } from "../dist/app-store.js";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, writeFileSync, readFileSync, rmSync, symlinkSync } from "node:fs";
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
    "alchemi_audit", "alchemi_check_diff", "alchemi_explain_finding", "alchemi_test_plan", "alchemi_trace_tests", "alchemi_verify_patch",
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

test("compile and replay local rules without granting the session install rights", async t => {
  const { root, git, call } = await project(t, ["--enable-rule-compiler"]);
  const page = "stock.ts";
  const code = [
    "function load(x) { return fetch('PRIVATE_URL'); }",
    "function first(xs) { for(const x of xs) load(x); }",
    "function second(xs) { for(const x of xs) load(x); }",
  ];
  writeFileSync(join(root,page),code.join("\n")+"\n");
  const original=git("status","--porcelain").toString();
  const result=await call("rule_candidates");
  assert.ok(!result.isError,JSON.stringify(result.content));
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  const {snapshotId,findings}=result.structuredContent;
  assert.equal(findings.length,2);
  const findingIds=findings.map(f=>f.id);
  const input={snapshotId,findingIds,target:"treesitter"};
  const preview=await call("promote_rule",input);
  assert.ok(!preview.isError,JSON.stringify(preview.content));
  const rule=preview.structuredContent;
  assert.equal(rule.installed,false);
  assert.equal(rule.testsPassed,2);
  assert.equal(rule.pattern.symbol,"load");
  assert.ok(!JSON.stringify(preview).includes("PRIVATE_"));
  assert.equal((await call("promote_rule",{...input,install:true})).isError,true);
  assert.equal((await call("promote_rule",{...input,findingIds:[findingIds[0],findingIds[0]]})).isError,true);
  assert.equal(git("status","--porcelain").toString(),original);
  const binary=fileURLToPath(new URL("../../../target/release/alchemi"+(process.platform==="win32"?".exe":""),import.meta.url));
  execFileSync(binary,["rules","compile",root,"--snapshot",snapshotId,"--install",...findingIds.flatMap(id=>["--accept",id])]);
  const repeat="function later(xs) { for(const x of xs) load(x); }";
  writeFileSync(join(root,page),repeat+"\n");
  assert.equal((await call("promote_rule",input)).isError,true);
  const scan=await call("check_diff",{paths:[page]});
  const [hit]=scan.structuredContent.findings;
  assert.equal(hit.ruleId,rule.id);
  const edit={findingId:hit.id,unifiedDiff:"--- a/stock.ts\n+++ b/stock.ts\n@@ -1 +1 @@\n-"+repeat+"\n+function later(xs) { load(xs); }\n"};
  const after=await call("verify_patch",edit);
  assert.equal(after.structuredContent.findingResolved,true);
  assert.equal(after.structuredContent.verified,false);
  rmSync(join(root,".alchemi","rules",rule.id+".json"));
  assert.equal((await call("verify_patch",edit)).isError,true);
});

test("app review reads only the startup artifact and never verifies signatures", async t => {
  const dir = mkdtempSync(join(tmpdir(), "app review "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const cases = join(dir, "samples");
  const generator = fileURLToPath(new URL("../../../fixtures/app-store/generate.py", import.meta.url));
  execFileSync("/usr/bin/python3", ["-I", "-S", "-B", generator, cases]);
  const artifact = join(cases, "Missing.ipa");
  const { client, call } = await project(t, ["--app-store-artifact", artifact,
    "--app-store-api", "user-defaults", "--app-store-usage", "contacts"]);
  assert.ok((await client.listTools()).tools.some(tool => tool.name === "alchemi_app_store_check"));
  const result = await call("app_store_check");
  assert.ok(!result.isError, JSON.stringify(result.content));
  assert.equal(result.structuredContent.signatureVerified, false);
  assert.deepEqual(result.structuredContent.findings.map(f => f.ruleId.split(".").at(-1)),
    ["missing-manifest", "unsigned", "usage-camera", "usage-contacts"]);
  assert.doesNotMatch(JSON.stringify(result), /PRIVATE|Missing\.ipa/);
  const observed = appStoreReport.parse(result.structuredContent);
  const consistent = (report, code = 1) => consistentAppStore(report, code, ["contacts"], ["user-defaults"], false);
  assert.equal(consistent(observed), true);
  assert.equal(consistent(observed, 0), false);
  assert.equal(consistent({ ...observed, requiredUsage: [] }), false);
  assert.equal(consistent({ ...observed, requiredApis: [] }), false);
  assert.equal(consistent({ ...observed, manifestRequired: false }), false);
  assert.equal(consistent({ ...observed, declaredApis: ["user-defaults"] }), false);
  for (const removed of observed.findings) {
    assert.equal(consistent({ ...observed, findings: observed.findings.filter(f => f !== removed) }), false);
  }
  for (const extra of [{ signatureVerified: true }, { rawOutput: "PRIVATE" }, { detectedApis: ["unknown"] }]) {
    assert.equal(appStoreReport.safeParse({ ...observed, ...extra }).success, false);
  }
  assert.equal((await call("app_store_check", { path: join(cases, "Control.app") })).isError, true);
  writeFileSync(artifact, "PRIVATE invalid");
  assert.equal((await call("app_store_check")).isError, true);
  const control = await project(t, ["--app-store-artifact", join(cases, "Control.app")]);
  assert.deepEqual((await control.call("app_store_check")).structuredContent.findings, []);
});

test("test plans group sources once and report unlinked paths after edits", async t => {
  const {root, git, call} = await project(t);
  const target = "other.test.js";
  const paths = [file, "unchanged.js", target];
  writeFileSync(join(root, target), "import './order details.ts';\nimport './unchanged.js';\nthrow Error('PRIVATE_BODY');");
  const before = git("status", "--porcelain").toString();
  const result = await call("test_plan", {paths});
  assert.equal(result.isError, undefined, JSON.stringify(result.content));
  const data = result.structuredContent;
  assert.equal(data.behavior, "unverified");
  assert.equal(data.tests.length, 1);
  assert.equal(data.tests[0].requested, true);
  assert.equal(data.tests[0].test, target);
  assert.deepEqual(data.tests[0].paths.map(p => p.focus), paths.slice(0,2));
  assert.deepEqual(data.unlinked, []);
  assert(!JSON.stringify(result).includes("PRIVATE_"));
  assert.equal(git("status", "--porcelain").toString(), before);
  const trace = (await call("trace_tests", {focus:file})).structuredContent;
  assert.equal(data.snapshotId, trace.snapshotId);
  assert.deepEqual(data.tests[0].paths[0].steps, trace.tests[0].steps);
  for (const input of [{paths:[]}, {paths:[file,file]}, {paths:["../escape.ts"]},
    {paths:[file,"absent.ts"]}, {paths,head:"HEAD"}, {paths,root},
    {paths:["--help"]}, {paths:Array.from({length:257},(_,i)=>i+".ts")}]) {
    assert.equal((await call("test_plan", input)).isError, true);
  }
  writeFileSync(join(root, target), "export {};");
  const fresh = (await call("test_plan", {paths:[file]})).structuredContent;
  assert.deepEqual(fresh.unlinked, [file]);
  assert.deepEqual(fresh.tests, []);
  assert.notEqual(fresh.snapshotId, data.snapshotId);
});

test("test plans reject missing inputs, duplicate assignments, discontinuities and execution claims", async () => {
  const {planReport, consistentPlan} = await import("../dist/trace.js");
  const test = "a.test.ts", focus = "a.ts";
  const step = {file:test, line:3, target:focus, kind:"import"};
  const group = {test, requested:false, paths:[{focus, steps:[step]}]};
  const raw = {version:1, snapshotId:"b".repeat(64), behavior:"unverified", tests:[group], unlinked:["b.ts"]};
  const valid = value => {
    const parsed = planReport.safeParse(value);
    return parsed.success && consistentPlan(parsed.data, {paths:[focus,"b.ts"]});
  };
  assert(valid(raw));
  for (const extra of [{headCommit:"a".repeat(40)}, {behavior:"passed"}, {tests:[]},
    {tests:[group,group]}, {unlinked:[focus]}, {unlinked:[]}, {unlinked:["b.ts","b.ts"]},
    {tests:[{...group, requested:true}]}, {tests:[{...group,paths:[]}]},
    {tests:[{...group,paths:[{focus,steps:[{...step,file:"other.ts"}]}]}]},
    {tests:[{...group,paths:[{focus,steps:[step,{...step,file:focus,target:test},step]}]}]},
  ]) assert(!valid({...raw,...extra}));
});

test("test traces are fresh, local and static even for paths containing spaces", async t => {
  const { root, git, call } = await project(t);
  const target = "other.test.js";
  writeFileSync(join(root, target), "import './order details.ts';\nthrow Error('PRIVATE_BODY');");
  const before = git("status", "--porcelain").toString();
  const result = await call("trace_tests", { focus: file, test: target });
  assert.equal(result.isError, undefined, JSON.stringify(result.content));
  assert.equal(result.structuredContent.behavior, "unverified");
  assert.deepEqual(result.structuredContent.tests, [{ test: target, steps: [
    { file: target, line: 1, kind: "import", target: file },
  ] }]);
  assert(!JSON.stringify(result).includes("PRIVATE_"));
  assert.equal(git("status", "--porcelain").toString(), before);
  for (const args of [{focus: "../escape.ts"}, {focus: file, test: "/tmp/x"}, {focus: file, head: "HEAD"},
    {focus: file, root}, {focus: file, test: "unchanged.js"}, {focus: "--help"}]) {
    assert.equal((await call("trace_tests", args)).isError, true);
  }
  writeFileSync(join(root, target), "export {};");
  const fresh = await call("trace_tests", {focus: file});
  assert.equal(fresh.structuredContent.total, 0);
  assert.notEqual(fresh.structuredContent.snapshotId, result.structuredContent.snapshotId);
  writeFileSync(join(root, target), "const = ;");
  assert.equal((await call("trace_tests", {focus:file})).isError, true);
});

test("Python test traces refresh package mappings without loading project code", async t => {
  const { root, call } = await project(t);
  cpSync(fileURLToPath(new URL("../../../fixtures/python-roots", import.meta.url)), root, {recursive:true});
  const focus = "src/shop/rates.py";
  const trace = async path => {
    const reply = await call("trace_tests", {focus:path});
    assert.equal(reply.isError, undefined, JSON.stringify(reply.content));
    assert(!JSON.stringify(reply).includes("PRIVATE_"));
    assert.equal(reply.structuredContent.behavior, "unverified");
    return reply.structuredContent.tests;
  };
  assert.deepEqual((await trace(focus)).map(item => item.test), ["tests/test_rates.py"]);
  assert.deepEqual((await trace("bench/cart/items.py")).map(item => item.steps[0].kind), ["import", "fileLoad"]);
  writeFileSync(join(root, "pyproject.toml"), "");
  assert.deepEqual(await trace(focus), []);
});

test("Swift test traces preserve call lines and reject partial syntax", async t => {
  const { root, call } = await project(t);
  cpSync(fileURLToPath(new URL("../../../fixtures/swift-context", import.meta.url)), root, {recursive:true});
  const focus = "Values.swift";
  const result = await call("trace_tests", {focus});
  assert.equal(result.isError, undefined, JSON.stringify(result.content));
  assert.equal(result.structuredContent.behavior, "unverified");
  assert.deepEqual(result.structuredContent.tests, [{test:"ValuesTests.swift", steps:[
    {file:"ValuesTests.swift", line:5, kind:"swiftCall", target:focus},
  ]}]);
  assert(!JSON.stringify(result).includes("PRIVATE_"));
  const value = join(root, focus);
  writeFileSync(value, readFileSync(value, "utf8").replace("as? NSNumber", "as?"));
  assert.equal((await call("trace_tests", {focus})).isError, true);
});

test("test traces reject inconsistent counts, disconnected steps and false execution claims", async () => {
  const {traceReport, consistentTrace} = await import("../dist/trace.js");
  const focus = "src.js", test = "a.test.js";
  const step = {file:test, target:focus, kind:"import", line:1};
  const item = {test,steps:[step]};
  const raw = {version:1,snapshotId:"b".repeat(64),focus,behavior:"unverified",total:1,truncated:false,tests:[item]};
  const valid = value => {
    const parsed = traceReport.safeParse(value);
    return parsed.success && consistentTrace(parsed.data,{focus});
  };
  assert(valid(raw));
  for (const change of [{behavior:"passed"},{total:0},{truncated:true},{headCommit:"a".repeat(40)},
    {focus:"another"},{tests:[item,item],total:2},{tests:[{test,steps:[]}]},
    {tests:[{test,steps:[{...step,file:"other"}]}]},
    {tests:[{test,steps:[{...step,target:test},step]}]},
    {tests:[{test,steps:[{...step,line:0}]}]}]) assert(!valid({...raw,...change}));
  assert(!consistentTrace(raw,{focus,test:"b.test.js"}));
});

test("Swift test traces use the current XcodeGen target and original line", async t => {
  const { root, call } = await project(t);
  cpSync(fileURLToPath(new URL("../../../fixtures/xcodegen", import.meta.url)), root, {recursive:true});
  const focus = "apple/Math/Point.swift", file = "apple/Specs/PointTests.swift";
  const result = await call("trace_tests", {focus, test:file});
  assert.equal(result.isError, undefined, JSON.stringify(result.content));
  assert.equal(result.structuredContent.behavior, "unverified");
  assert.deepEqual(result.structuredContent.tests, [{test:file, steps:[
    {file, line:5, kind:"swiftCall", target:focus},
  ]}]);
  writeFileSync(join(root, "apple/project.yml"), "");
  const changed = await call("trace_tests", {focus, test:file});
  assert.deepEqual(changed.structuredContent.tests, []);
  assert.notEqual(changed.structuredContent.snapshotId, result.structuredContent.snapshotId);
});

test("Swift static calls stay with the named type and disappear on overload", async t => {
  const { root, call } = await project(t);
  cpSync(fileURLToPath(new URL("../../../fixtures/swift-static", import.meta.url)), root, {recursive:true});
  const focus = "Math/Size.swift", file = "Specs/GeometryTests.swift";
  const trace = async path => {
    const result = await call("trace_tests", {focus:path, test:file});
    assert.equal(result.isError, undefined, JSON.stringify(result.content));
    assert.equal(result.structuredContent.behavior, "unverified");
    return result.structuredContent.tests;
  };
  assert.deepEqual(await trace(focus), [{test:file,steps:[
    {file, line:5, kind:"swiftCall", target:focus},
  ]}]);
  assert.deepEqual(await trace("Math/Radius.swift"), []);
  writeFileSync(join(root, "Math/More.swift"), "extension Size { static func area(_ n: Double) {} }");
  assert.equal((await trace(focus))[0].steps[0].line, 6);
  writeFileSync(join(root, "Math/More.swift"), "struct Size {}");
  assert.deepEqual(await trace(focus), []);
});

test("promoted Swift static calls keep the type in the rule preview", async t => {
  const { root, git, call } = await project(t, ["--enable-rule-compiler"]);
  writeFileSync(join(root, "View.swift"), [
    "enum Worker { static func wait() { Thread.sleep(forTimeInterval: 1) } }",
    "@MainActor func first() { Worker.wait() }",
    "@MainActor func second() { Worker.wait() }",
  ].join("\n"));
  const before = git("status","--porcelain").toString();
  const result = await call("rule_candidates");
  assert.ok(!result.isError, JSON.stringify(result.content));
  const { snapshotId, findings } = result.structuredContent;
  assert.equal(findings.length, 2);
  assert(findings.every(f => f.citations[1].symbol === "Worker.wait" && f.promotableToRule));
  const input = {snapshotId, findingIds:findings.map(f => f.id), target:"treesitter"};
  const preview = await call("promote_rule", input);
  assert.ok(!preview.isError, JSON.stringify(preview.content));
  assert.deepEqual(preview.structuredContent.pattern, {
    language:"swift", shape:"main-actor-static-call", symbol:"Worker.wait",
  });
  assert.equal(preview.structuredContent.installed, false);
  assert.equal(preview.structuredContent.testsPassed, 2);
  assert.equal(git("status","--porcelain").toString(), before);
});

test("embedded Python hints stay separate from links and selected test plans", async t => {
  const {root,call} = await project(t);
  const focus="widget.py", target="test_widget.py";
  writeFileSync(join(root,focus), "raise RuntimeError('PRIVATE_CODE')");
  writeFileSync(join(root,target), `import subprocess
from pathlib import Path
subprocess.run(['python3', '-c', r"""
import sys
sys.path.insert(0,sys.argv[1])
import widget
raise Exception('PRIVATE_CODE')
""", str(Path(__file__).parent)])
`);
  const input={focus,test:target,embeddedPython:true};
  const reply=await call("trace_tests", input);
  assert.equal(reply.isError, undefined, JSON.stringify(reply.content));
  assert(!JSON.stringify(reply).includes("PRIVATE_"));
  const data=reply.structuredContent;
  const site={test:target,callLine:3,launchLine:3,importLine:6};
  assert.deepEqual(data.embeddedPython,{total:1,truncated:false,sites:[site]});
  assert.equal(data.total,0);
  assert.deepEqual(data.tests,[]);
  assert.equal(data.behavior,"unverified");
  const plain=(await call("trace_tests",{focus})).structuredContent;
  assert.equal(plain.embeddedPython,undefined);
  assert.equal(plain.snapshotId,data.snapshotId);
  const plan=(await call("test_plan",{paths:[focus]})).structuredContent;
  assert.deepEqual(plan.tests,[]);
  assert.deepEqual(plan.unlinked,[focus]);
  const {traceReport,consistentTrace}=await import("../dist/trace.js");
  assert(!consistentTrace(plain,input));
  assert(!consistentTrace(data,{focus}));
  for(const change of [{total:2},{truncated:true},{sites:[site,site],total:2},
    {sites:[{...site,importLine:1}]},{sites:[{...site,test:focus}]},
    {sites:[{...site,test:"test_other.py"}]},{sites:[{...site,body:"PRIVATE"}]}]){
    const parsed=traceReport.safeParse({...data,embeddedPython:{...data.embeddedPython,...change}});
    assert(!parsed.success || !consistentTrace(parsed.data,input));
  }
  writeFileSync(join(root,target), "pass");
  const fresh=(await call("trace_tests",input)).structuredContent;
  assert.notEqual(fresh.snapshotId,data.snapshotId);
  assert.deepEqual(fresh.embeddedPython.sites,[]);
  assert.equal((await call("trace_tests",{focus:file,embeddedPython:true})).isError,true);
});

test("session usage counts requests, keeps unknown names private and never changes the finding cache", async t => {
  const {client,call,git,root} = await project(t, ["--session-usage"]);
  const before = git("status","--porcelain").toString();
  const names = (await client.listTools()).tools.map(tool=>tool.name).sort();
  const usage = async () => {
    const response = await call("session_usage");
    assert.ok(!response.isError);
    assert.deepEqual(JSON.parse(response.content[0].text),response.structuredContent);
    return response.structuredContent;
  };
  const initial = await usage();
  assert.ok(names.includes("alchemi_session_usage"));
  assert.deepEqual(initial, {
    scope:"session", unavailable:0,
    tools:names.filter(name=>name!=="alchemi_session_usage").map(name=>({name,requests:0})),
  });
  const result = await call("check_diff");
  const findingId = result.structuredContent.findings[0].id;
  // Include SDK argument errors and requests refused by the application.
  assert.equal((await call("check_diff",{PRIVATE_arg:true})).isError,true);
  assert.equal((await call("explain_finding",{findingId:"0".repeat(64)})).isError,true);
  for (const name of ["PRIVATE_missing","verify_repair","__proto__"]) {
    assert.equal((await call(name,{secret:"PRIVATE_value"})).isError,true);
  }
  assert.equal((await call("session_usage",{secret:"PRIVATE_arg"})).isError,true);
  const expected = structuredClone(initial);
  expected.tools.find(t=>t.name==="alchemi_check_diff").requests=2;
  expected.tools.find(t=>t.name==="alchemi_explain_finding").requests=1;
  expected.unavailable=3;
  assert.deepEqual(await usage(),expected);
  assert.deepEqual(await usage(),expected);
  assert.equal((await call("explain_finding",{findingId})).structuredContent.finding.id,findingId);
  assert.equal(git("status","--porcelain").toString(),before);
  const other = await project(t, ["--session-usage"]);
  assert.notEqual(root,other.root);
  assert.deepEqual((await other.call("session_usage")).structuredContent,initial);
});

test("only named tool requests count and client strings cannot create new report rows", async () => {
  const handlers = new Map();
  const transport = {};
  const registry = countRequests({
    registerTool(name, config, handler) { handlers.set(name,handler); },
  },transport);
  registry.registerTool("alchemi_audit",{},()=>{});
  const read = async () => (await handlers.get("alchemi_session_usage")()).structuredContent;
  const params = {name:"alchemi_audit"};
  for (const message of [
    {method:"tools/call",params}, // notification
    {method:"tools/list",id:1,params},
    {id:2,result:{name:"alchemi_audit"}},
    {method:"tools/call",id:3,params:{name:["alchemi_audit"]}},
  ]) transport.onmessage(message);
  const initial = await read();
  transport.onmessage({method:"tools/call",id:0,params});
  for (let i=1;i<=1000;i++) {
    transport.onmessage({method:"tools/call",id:i,params:{name:"PRIVATE_"+i}});
  }
  assert.deepEqual(initial,{scope:"session",unavailable:0,tools:[{name:"alchemi_audit",requests:0}]});
  assert.deepEqual(await read(),{scope:"session",unavailable:1000,tools:[{name:"alchemi_audit",requests:1}]});
});

test("changing a Jest alias invalidates a preview even with identical file contents", async t => {
  const { root, call } = await project(t);
  const policy = join(root, ".alchemi.toml");
  const config = target => `version = 2\n[project.jest_globals]\nPRIVATE_ALIAS = "${target}"\n`;
  writeFileSync(policy, config("describe"));
  const initial = await call("check_diff", { paths: [file] });
  assert.doesNotMatch(JSON.stringify(initial), /PRIVATE_ALIAS/);
  const findingId = initial.structuredContent.findings[0].id;
  writeFileSync(policy, config("test"));
  assert.equal((await call("verify_patch", { findingId, unifiedDiff: patch })).isError, true);
});
