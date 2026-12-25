// Explicit opt-in integration suite. No network downloads or implicit Docker contexts.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync, readFileSync, rmSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";

const image = process.env.ALCHEMI_SANDBOX_IMAGE;
const socket = process.env.ALCHEMI_DOCKER_SOCKET;
assert.match(image ?? "", /^sha256:[a-f0-9]{64}$/, "Set ALCHEMI_SANDBOX_IMAGE to a local Node image ID");
assert.ok(socket?.startsWith("/"), "Set ALCHEMI_DOCKER_SOCKET to a local Docker socket path");
const script = fileURLToPath(new URL("../dist/server.js", import.meta.url));
const original = "export function total() {\n  debugger;\n  return 3;\n}\n";
const diff = (value = "3") => `--- a/src/math.mjs
+++ b/src/math.mjs
@@ -1,4 +1,3 @@
 export function total() {
-  debugger;
-  return 3;
+  return ${value};
 }
`;

async function project(t, dockerSocket = socket, auditSpec, backend) {
  const root = mkdtempSync(join(tmpdir(), "alchemi sandbox "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: root, env: { PATH: process.env.PATH } });
  git("init", "-q");
  const write = (file, contents) => writeFileSync(join(root, file), contents);
  const scripts = {
    build: "node build.mjs",
    typecheck: "node --check src/math.mjs",
    test: "node --test math.test.mjs",
  };
  const manifest = (updates = {}) => write("package.json", JSON.stringify({ scripts: { ...scripts, ...updates }}));
  manifest();
  write("build.mjs", `
    import { writeFileSync } from "node:fs";
    import { total } from "./src/math.mjs";
    writeFileSync("build-output.txt", String(total()));
  `);
  write("math.test.mjs", `
    import assert from "node:assert/strict";
    import { existsSync, readFileSync, writeFileSync } from "node:fs";
    import { networkInterfaces } from "node:os";
    import { total } from "./src/math.mjs";
    assert.equal(total(), 3);
    assert.ok(!readFileSync("src/math.mjs", "utf8").includes("debugger"));
    assert.notEqual(process.getuid(), 0);
    assert.ok(Object.values(networkInterfaces()).flat().every(i => i.internal));
    assert.ok(!existsSync(".env") && !existsSync(".git") && !existsSync("private.txt"));
    assert.ok(!existsSync("/var/run/docker.sock") && !existsSync("build-output.txt"));
    assert.equal(process.env.PRIVATE_TEST, undefined);
    assert.throws(() => writeFileSync("/etc/probe", "no"));
    writeFileSync("test-only.txt", "no host write");
  `);
  mkdirSync(join(root, "src"));
  write("src/math.mjs", original.replace("  debugger;\n", ""));
  git("add", "--", "src/math.mjs", "math.test.mjs", "build.mjs", "package.json");
  git("-c", "user.name=Tests", "-c", "user.email=test@example.invalid", "-c", "commit.gpgSign=false", "commit", "-qm", "base");
  write("src/math.mjs", original);
  write(".env", "PRIVATE_TEST=secret");
  write("private.txt", "not a project source");
  const transport = new StdioClientTransport({
    command: process.execPath, args: [script, "--root", root, "--sandbox-image", image,
      ...(backend ? ["--sandbox-backend",backend,"--sandbox-endpoint",dockerSocket] : ["--docker-socket",dockerSocket]),
      ...(auditSpec ? ["--audit-spec", auditSpec] : [])],
    env: { PRIVATE_TEST: "private" }, stderr: "pipe"
  });
  const client = new Client({ name: "sandbox-test", version: "1.0.0" });
  t.after(() => client.close());
  await client.connect(transport);
  const call = (name, args) => client.callTool({ name: "alchemi_" + name, arguments: args },
    undefined, backend === "macos-vm" ? {timeout: 540_000} : undefined);
  const verify = async (unifiedDiff, extra = {}) => {
    const scan = await call("check_diff", {});
    const findingId = scan.structuredContent.findings.find(f => f.location.file === "src/math.mjs").id;
    return call("verify_patch", { findingId, unifiedDiff, ...extra });
  };
  return { root, write, git, verify, manifest, call };
}

test("successful isolated build, type check, tests and re-scan are required", async t => {
  const { root, verify, git, manifest } = await project(t);
  const status = git("status", "--porcelain").toString();
  const response = await verify(diff());
  assert.ok(!response.isError, JSON.stringify(response.content));
  const result = response.structuredContent;
  assert.equal(result.scope, "docker-npm");
  for (const key of ["verified", "buildPassed", "typecheckPassed", "testsPassed", "findingResolved"]) assert.equal(result[key], true);
  assert.equal(result.newFindingsIntroduced, 0);
  assert.equal(result.imageId, image);
  assert.match(result.sandboxId, /^alchemi-/);
  assert.ok(result.durationMs > 0);
  assert.ok(!JSON.stringify(result).includes("return 3"));
  assert.equal(git("status", "--porcelain").toString(), status);
  assert.equal(readFileSync(join(root, "src/math.mjs"), "utf8"), original);
  for (const file of ["build-output.txt", "test-only.txt"]) assert.equal(existsSync(join(root, file)), false);

  const failed = (await verify(diff("4"))).structuredContent;
  assert.equal(failed.buildPassed, true);
  assert.equal(failed.testsPassed, false);
  assert.equal(failed.verified, false);
  assert.equal(failed.patch, undefined);
  manifest({ typecheck: "node -e 'process.exit(1)'" });
  const types = (await verify(diff())).structuredContent;
  assert.equal(types.typecheckPassed, false);
  assert.equal(types.testsPassed, null);
  assert.equal(types.verified, false);
  manifest({ build: "node -e 'console.log(123456789);process.exit(1)'" });
  const build = await verify(diff());
  assert.equal(build.structuredContent.buildPassed, false);
  assert.equal(build.structuredContent.testsPassed, null);
  assert.equal(build.structuredContent.verified, false);
  assert.ok(!JSON.stringify(build).includes("123456789"));
  for (const extra of [{ command: "noop" }, { backend: "microvm" }, { sandboxBackend: "docker" }, { endpoint: socket }]) {
    assert.equal((await verify(diff(), extra)).isError, true);
  }
});

test("no Docker endpoint never falls back to running project scripts on the host", async t => {
  const { root, verify } = await project(t, "/nonexistent/alchemi-test.sock");
  const result = await verify(diff());
  assert.equal(result.isError, true);
  assert.equal(result.structuredContent, undefined);
  assert.equal(existsSync(join(root, "build-output.txt")), false);
});

test("script deadlines fail closed, and missing stages cannot count as success", async t => {
  const { verify, manifest } = await project(t);
  manifest({ test: undefined });
  const missing = await verify(diff());
  assert.equal(missing.isError, true);
  assert.match(missing.content[0].text, /snapshot/);
  manifest({ typecheck: undefined });
  const optional = await verify(diff());
  assert.equal(optional.structuredContent.verified, true);
  assert.equal(optional.structuredContent.typecheckPassed, null);
  manifest({ build: "node -e 'setTimeout(() => {}, 60000)'" });
  const timed = await verify(diff());
  assert.equal(timed.isError, true);
  assert.match(timed.content[0].text, /deadline/);
  assert.equal(timed.structuredContent, undefined);
});

test("static regression prevents all execution, even with an unavailable endpoint", async t => {
  const { verify } = await project(t, "/nonexistent/alchemi-test.sock");
  const result = await verify(diff("test.only('x')"));
  assert.equal(result.structuredContent.scope, "single-file-static");
  assert.equal(result.structuredContent.newFindingsIntroduced, 1);
  assert.equal(result.structuredContent.verified, false);
  assert.equal(result.structuredContent.buildPassed, null);
});

test("an audit needs separate operator opt-in even with patch verification enabled", async t => {
  const { call, write } = await project(t);
  write("alchemi.audit.json", JSON.stringify({ version: 1, requirements: [] }));
  const result = (await call("audit", {})).structuredContent;
  assert.equal(result.image, null);
  assert.equal(result.verdict, "incomplete");
  assert.ok(result.checks.every(check => check.status === "unverified"));
});

test("a startup contract enables isolated examples and returns only structured evidence", async t => {
  const dir = mkdtempSync(join(tmpdir(), "alchemi contract "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const spec = join(dir, "spec.json");
  writeFileSync(spec, JSON.stringify({ version: 1, requirements: [
    { id: "PRICE", title: "PRIVATE_CLAIM", cases: [
      { module: "src/math.mjs", export: "total", args: ["PRIVATE_INPUT"], expect: 3 }
    ] }
  ] }));
  const { call, write, root } = await project(t, socket, spec);
  write("src/math.mjs", original.replace("  debugger;\n", ""));
  write("alchemi.audit.json", "INVALID_REPO_SPEC");
  const result = await call("audit", {});
  assert.ok(!result.isError, JSON.stringify(result.content));
  assert.equal(result.structuredContent.verdict, "passed");
  assert.equal(result.structuredContent.image, image);
  assert.equal(result.structuredContent.requirements[0].cases[0].samples, 1);
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  assert.ok(!existsSync(join(root, "build-output.txt")));
});

test("selected backend proves passing and failing changes with the same fields", async t => {
  const backend = process.env.ALCHEMI_TEST_BACKEND ?? "docker";
  const { verify, git } = await project(t, socket, undefined, backend);
  const original = git("status", "--porcelain").toString();
  const pass = (await verify(diff())).structuredContent;
  const fail = (await verify(diff("4"))).structuredContent;
  assert.ok(pass && fail, "the selected backend must complete both isolated runs");
  for (const result of [pass, fail]) {
    assert.equal(result.scope, backend + "-npm");
    assert.equal(result.imageId, image);
    assert.match(result.sandboxId, /^alchemi-/);
    for (const field of ["snapshotId", "diffId"]) assert.match(result[field], /^[0-9a-f]{64}$/);
    for (const field of ["buildPassed", "typecheckPassed", "findingResolved"]) assert.equal(result[field], true);
    assert.equal(result.newFindingsIntroduced, 0);
    assert.ok(result.durationMs > 0);
    assert.equal(result.verified, result === pass);
    assert.equal(result.testsPassed, result === pass);
  }
  assert.notEqual(pass.snapshotId, fail.snapshotId);
  assert.notEqual(pass.sandboxId, fail.sandboxId);
  assert.equal(git("status", "--porcelain").toString(), original);
});

test("backend options stay at startup and a missing engine cannot fall back", async t => {
  for (const backend of ["rootless", "microvm"]) {
    const { verify } = await project(t, "/nonexistent/alchemi-test.sock", undefined, backend);
    const response = await verify(diff());
    assert.equal(response.isError, true);
    assert.equal(response.structuredContent, undefined);
  }
  // Without a statement about the machine around it this one does not even scan.
  if (process.platform === "linux") {
    const { call } = await project(t, "/nonexistent/enclosure.json", undefined, "enclosing-vm");
    const response = await call("check_diff", {});
    assert.equal(response.isError, true);
    assert.equal(response.structuredContent, undefined);
  }
});
