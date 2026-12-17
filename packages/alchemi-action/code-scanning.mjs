// Fixed GitHub.com endpoints only. No PR delta can replace the full inventory.
import { createHash } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import { gzipSync } from "node:zlib";

function requireThat(value) {
  if (!value) throw new Error("Cannot verify the code scanning inventory or delivery.");
}

// Mirror the length-delimited ci/v1 fingerprint in the trusted CLI. Never send
// the private evidence string, which can distinguish two otherwise equal sites.
function fingerprint(parts) {
  const digest = createHash("sha256");
  for (const part of parts) {
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(Buffer.byteLength(part)));
    digest.update(length).update(part);
  }
  return digest.digest("hex");
}

export function prepareSarif(report, bytes) {
  requireThat(
    bytes.length <= 16 * 1024 * 1024 &&
      report.scope === "nightly" &&
      report.baseCommit === report.headCommit &&
      report.behavior === "unverified" &&
      report.existing === 0 &&
      report.resolved === 0 &&
      report.baselineId === report.snapshotId &&
      /^[a-f0-9]{64}$/.test(report.snapshotId) &&
      Array.isArray(report.impact?.changed) &&
      report.impact.changed.length > 0 &&
      Array.isArray(report.unparsed) &&
      report.unparsed.length === 0 &&
      Array.isArray(report.findings) &&
      report.findings.length <= 5000,
  );
  const expected = report.findings.some((f) => f.priority === "blocker")
    ? "blocked"
    : report.findings.length
      ? "review"
      : "no-new-findings";
  requireThat(report.verdict === expected);
  const data = JSON.parse(bytes);
  const driver = data.runs[0].tool.driver;
  requireThat(
    driver.name === "Alchemi" && typeof driver.version === "string" && /^\d+\.\d+\.\d+$/.test(driver.version),
  );
  const files = new Set(report.impact.changed);
  const occurrences = new Map();
  const results = report.findings.map((f) => {
    requireThat(
      typeof f.rule === "string" &&
        /^[a-zA-Z0-9._-]{1,128}$/.test(f.rule) &&
        !f.rule.startsWith("change.removed-") &&
        f.rule !== "syntax.parse" &&
        ["blocker", "review"].includes(f.priority) &&
        Number.isSafeInteger(f.line) &&
        f.line > 0 &&
        typeof f.file === "string" &&
        files.has(f.file) &&
        !/[\\:\p{C}]/u.test(f.file) &&
        f.file.split("/").every((p) => p && p !== "." && p !== "..") &&
        [f.evidence, f.title, f.action].every((s) => typeof s === "string"),
    );
    const key = JSON.stringify([f.rule, f.file, f.evidence]);
    const n = (occurrences.get(key) ?? 0) + 1;
    occurrences.set(key, n);
    const id = fingerprint(["ci/v1", f.rule, f.file, f.evidence, String(n)]);
    const uri = f.file
      .split("/")
      .map((part) =>
        encodeURIComponent(part).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase()),
      )
      .join("/");
    return {
      ruleId: f.rule,
      level: f.priority === "blocker" ? "error" : "warning",
      partialFingerprints: { "alchemi/ci/v1": id },
      message: { text: f.title + ". " + f.action },
      locations: [{ physicalLocation: { artifactLocation: { uri }, region: { startLine: f.line } } }],
    };
  });
  const run = {
    tool: { driver: { name: "Alchemi", version: driver.version } },
    results,
    invocations: [{ executionSuccessful: true }],
    properties: {
      scope: "Nightly",
      headCommit: report.headCommit,
      baseCommit: report.baseCommit,
      verdict: report.verdict,
      behavior: report.behavior,
    },
  };
  requireThat(data.version === "2.1.0" && isDeepStrictEqual(data.runs, [run]));
  // GitHub tracks alerts by primaryLocationLineHash. Use the same stable,
  // occurrence-sensitive site identity without reading any working-tree lines.
  for (const result of results) {
    result.partialFingerprints.primaryLocationLineHash = result.partialFingerprints["alchemi/ci/v1"];
  }
  run.tool.driver.rules = [...new Set(results.map((result) => result.ruleId))].map((id) => ({ id }));
  run.automationDetails = { id: "alchemi/static/" };
  const compressed = gzipSync(JSON.stringify({ version: "2.1.0", runs: [run] }));
  requireThat(compressed.length <= 10_000_000);
  return compressed.toString("base64");
}

export async function uploadSarif(env, sarif, request, deadline) {
  const repo = env.GITHUB_REPOSITORY;
  const ref = env.GITHUB_REF;
  requireThat(
    /^[a-zA-Z0-9-]+\/[a-zA-Z0-9_.-]+$/.test(repo) &&
      !/\/\.+$/.test(repo) &&
      /^[1-9]\d*$/.test(env.GITHUB_REPOSITORY_ID) &&
      ref.startsWith("refs/heads/"),
  );
  const branch = ref.slice("refs/heads/".length).split("/");
  requireThat(branch.every((part) => part && part !== "." && part !== ".."));
  const url = "https://api.github.com/repos/" + repo;
  async function api(path, body) {
    const remaining = deadline - Date.now();
    requireThat(remaining > 0);
    const response = await request(url + path, {
      method: body ? "POST" : "GET",
      redirect: "error",
      signal: AbortSignal.timeout(Math.min(remaining, 20000)),
      headers: {
        Authorization: "Bearer " + env.ALCHEMI_TOKEN,
        Accept: "application/vnd.github+json",
        "Content-Type": "application/json",
        "User-Agent": "alchemi-review",
      },
      body: body && JSON.stringify(body),
    });
    requireThat(response.status === (body ? 202 : 200));
    const chunks = [];
    let size = 0;
    for await (const chunk of response.body) {
      size += chunk.length;
      requireThat(size <= 1024 * 1024);
      chunks.push(chunk);
    }
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  }
  const current = await api("");
  requireThat(
    current.full_name.toLowerCase() === repo.toLowerCase() &&
      String(current.id) === env.GITHUB_REPOSITORY_ID &&
      "refs/heads/" + current.default_branch === ref,
  );
  const tip = await api("/git/ref/heads/" + branch.map(encodeURIComponent).join("/"));
  requireThat(tip.ref === ref && tip.object.type === "commit" && tip.object.sha === env.GITHUB_SHA);
  const path = "/code-scanning/sarifs";
  const { id } = await api(path, {
    commit_sha: env.GITHUB_SHA,
    ref,
    sarif,
    tool_name: "Alchemi",
    validate: true,
  });
  requireThat(typeof id === "string" && /^[a-zA-Z0-9-]{1,128}$/.test(id));
  // HTTP 202 acknowledges receipt only. Never follow a server-supplied URL.
  for (let attempt = 0; attempt < 30; attempt++) {
    if (attempt) {
      requireThat(deadline - Date.now() > 2000);
      await sleep(2000);
    }
    const status = await api(path + "/" + id);
    if (status.processing_status === "complete") return;
    requireThat(status.processing_status === "pending");
  }
  throw new Error("Code scanning processing timed out.");
}
