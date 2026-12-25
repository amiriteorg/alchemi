// Trusted action installation. Never run a script from the proposed tree.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdtempSync, readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import { prepareSarif, uploadSarif } from "./code-scanning.mjs";
import { actionPublisher } from "../../tools/github-review.mjs";

const source = fileURLToPath(new URL("../../", import.meta.url));
const sha = /^[0-9a-f]{40}$/;
const codes = new Map([
  ["no-new-findings", 0],
  ["review", 1],
  ["blocked", 1],
  ["incomplete", 2],
]);
class Stop extends Error {}
function check(ok, message) {
  if (!ok) throw new Stop(message);
}
function number(value, max) {
  check(/^[1-9]\d*$/.test(value) && Number(value) <= max, "Invalid or exhausted CI budget.");
  return Number(value);
}
function byteLimit(value) {
  if (value === undefined || value === "") return null;
  check(/^(0|[1-9]\d{0,7})$/.test(value) && Number(value) <= 67108864, "Invalid source growth budget.");
  return Number(value);
}

// Only fixed labels and validated locations enter the optional PR comment.
function testLeads(dir, decision, bytes) {
  const raw = readFileSync(join(dir, "growth-tests.json"));
  check(raw.length <= 2 * 1024 * 1024, "Oversized growth test hints.");
  const hints = JSON.parse(raw);
  check(hints.version === 1 && hints.behavior === "unverified" &&
    hints.growthSha256 === createHash("sha256").update(bytes).digest("hex") &&
    hints.headCommit === decision.headCommit, "Stale growth test hints.");
  if (hints.modules === null) return null;
  const paths = decision.changes.filter(c => c.unreachedBytes > 0 && c.file.endsWith(".py"));
  check(decision.status !== "incomplete" && Array.isArray(hints.modules) &&
    hints.modules.length === paths.length && paths.length <= 10000, "Incomplete growth test hints.");
  function sites(list, total, keys) {
    check(Number.isSafeInteger(total) && total >= 0 && total <= 500000 &&
      Array.isArray(list) && list.length === Math.min(total, 50), "Invalid test reference count.");
    for (const site of list) {
      check(typeof site.test === "string" && site.test.endsWith(".py") &&
        site.test.length <= 4096 && !/[\\:\p{C}]/u.test(site.test) &&
        site.test.split("/").every(p => p && p !== "." && p !== "..") &&
        keys.every(k => Number.isSafeInteger(site[k]) && site[k] > 0 && site[k] <= 2097152),
        "Invalid test reference.");
    }
    return list[0];
  }
  const matches = [];
  for (const [i, row] of hints.modules.entries()) {
    check(row.file === paths[i].file && row.embedded?.truncated === (row.embedded?.total > 50),
      "Mismatched test reference.");
    const inspection = sites(row.inspections, row.inspectionCount, ["pathLine", "parseLine"]);
    const embedded = sites(row.embedded.sites, row.embedded.total, ["callLine", "launchLine", "importLine"]);
    if (inspection || embedded) matches.push({file: row.file, inspection, embedded});
  }
  return matches;
}

// Keep the raw finding verdict independent. Bind the additional gate to
// the same commits and operator limits before publishing any result.
function growthDecision(dir, report, limits, exit, hints) {
  const bytes = readFileSync(join(dir, "growth.json"));
  const d = JSON.parse(bytes);
  const raw = codes.get(report.verdict);
  const size = n => Number.isSafeInteger(n) && n >= 0 && n <= 67108864;
  const valid = size(d.sourceBytes) && size(d.unreachedBytes);
  const rows = [
    ["Source", limits.maxSourceGrowthBytes, d.sourceBytes],
    ["Web and Python outside test import paths", limits.maxUnreachedGrowthBytes, d.unreachedBytes],
  ].filter(([, max]) => max !== null);
  const exceeded = rows.some(([, max, bytes]) => bytes > max);
  const status = valid ? (exceeded ? "exceeded" : "within") : "incomplete";
  const paths = new Set();
  let source = 0, unreached = 0;
  check(Array.isArray(d.changes) && d.changes.length <= 20000, "Invalid growth paths.");
  for (const change of d.changes) {
    check(typeof change.file === "string" && change.file.length > 0 && !paths.has(change.file) &&
      size(change.sourceBytes) && size(change.unreachedBytes) &&
      (change.sourceBytes > 0 || change.unreachedBytes > 0) &&
      [true, false, null].includes(change.reachedByTest) && typeof change.lostTestPath === "boolean" &&
      (change.reachedByTest === false || (!change.lostTestPath && change.unreachedBytes === 0)),
      "Invalid growth contribution.");
    paths.add(change.file);
    source += change.sourceBytes;
    unreached += change.unreachedBytes;
  }
  check(
    d.version === 1 && d.baseCommit === report.baseCommit && d.headCommit === report.headCommit &&
      d.targetCommit === report.targetCommit && d.rawExit === raw && d.gateExit === exit &&
      d.limits?.maxSourceGrowthBytes === limits.maxSourceGrowthBytes &&
      d.limits?.maxUnreachedGrowthBytes === limits.maxUnreachedGrowthBytes &&
      (valid ? d.reason === null && report.unparsed.length === 0 &&
        d.sourceBytes === source && d.unreachedBytes === unreached :
        paths.size === 0 && d.sourceBytes === null && d.unreachedBytes === null && typeof d.reason === "string") &&
      d.status === status && exit === (valid ? Math.max(raw, Number(exceeded)) : 2),
    "Unexpected or stale growth decision.",
  );
  const detail = valid
    ? rows.map(([label, max, bytes]) => label + " · " + bytes + " bytes added · limit " + max).join("\n\n")
    : "Check syntax and eligible modules in growth.json.";
  const reachExceeded = limits.maxUnreachedGrowthBytes !== null && unreached > limits.maxUnreachedGrowthBytes;
  const contributors = exceeded ? d.changes.filter(c => reachExceeded ? c.unreachedBytes : c.sourceBytes) : [];
  const leads = hints ? testLeads(dir, d, bytes) : undefined;
  return { status, detail, contributors, reachExceeded, leads };
}
function outside(root, file) {
  const resolved = realpathSync(file);
  const path = relative(root, resolved);
  check(
    isAbsolute(file) && (path === ".." || path.startsWith("../")),
    "Expected a trusted path outside the project.",
  );
  return resolved;
}

// Workflow command parameters are parsed separately from message data.
function escape(value) {
  return value
    .replaceAll("%", "%25")
    .replaceAll("\r", "%0D")
    .replaceAll("\n", "%0A")
    .replaceAll(":", "%3A")
    .replaceAll(",", "%2C");
}
export function annotations(report, limit) {
  return report.findings
    .filter((f) => !f.rule.startsWith("change.removed-"))
    .slice(0, limit)
    .map((f) => {
      const level = f.priority === "blocker" ? "error" : "warning";
      return (
        "::" +
        level +
        " file=" +
        escape(f.file) +
        ",line=" +
        f.line +
        ",title=" +
        escape(f.rule) +
        "::" +
        escape(f.title + ". " + f.action)
      );
    });
}

function event(env) {
  check(
    ["pull_request", "schedule", "workflow_dispatch"].includes(env.GITHUB_EVENT_NAME),
    "Unsupported trigger. No review was published.",
  );
  check(
    !["github-actions[bot]", "alchemi[bot]"].includes(env.GITHUB_ACTOR),
    "Ignoring a bot-triggered run.",
  );
  number(env.GITHUB_RUN_ATTEMPT, 3);
  if (env.GITHUB_EVENT_NAME !== "pull_request") {
    check(sha.test(env.GITHUB_SHA), "Missing nightly commit.");
    return { head: env.GITHUB_SHA };
  }
  const payload = JSON.parse(readFileSync(env.GITHUB_EVENT_PATH, "utf8"));
  const pr = payload.pull_request;
  check(
    ["opened", "reopened", "synchronize"].includes(payload.action) &&
      pr?.state === "open" &&
      pr.base?.repo?.full_name === env.GITHUB_REPOSITORY &&
      sha.test(pr.base?.sha) &&
      sha.test(pr.head?.sha) &&
      Number.isSafeInteger(pr.number) &&
      pr.number > 0,
    "Invalid PR event or missing commit IDs.",
  );
  return {
    head: pr.head.sha,
    base: pr.base.sha,
    number: String(pr.number),
    local: pr.head.repo?.full_name === env.GITHUB_REPOSITORY,
  };
}

export async function run(env, request = fetch, log = console.log) {
  check(env.ALCHEMI_PAUSED === "false", "Alchemi paused or invalid pause setting.");
  check(["true", "false"].includes(env.ALCHEMI_PUBLISH), "Invalid publication setting.");
  const job = event(env);
  const scanning = env.ALCHEMI_CODE_SCANNING ?? "false";
  check(["true", "false"].includes(scanning), "Invalid code scanning setting.");
  if (scanning === "true") {
    check(
      !job.base &&
        env.ALCHEMI_PUBLISH === "false" &&
        env.GITHUB_SERVER_URL === "https://github.com" &&
        env.GITHUB_REF?.startsWith("refs/heads/") &&
        env.ALCHEMI_TOKEN?.trim() &&
        !env.ALCHEMI_SPEC &&
        !env.ALCHEMI_IMAGE &&
        !env.ALCHEMI_ENDPOINT,
      "Code scanning requires a separate static default-branch inventory and GitHub.com token.",
    );
  }
  const large = env.ALCHEMI_LARGE_SNAPSHOT ?? "false";
  check(["true", "false"].includes(large), "Invalid large snapshot setting.");
  check(large !== "true" || (job.base && !env.ALCHEMI_SPEC), "Large snapshots require a static PR review.");
  const exclude = (env.ALCHEMI_EXCLUDE ?? "").split("\n").map((path) => path.trim()).filter(Boolean);
  check(exclude.length <= 50 && !exclude.some((path) => /\p{C}/u.test(path)), "Invalid excluded paths.");
  check(!exclude.length || (job.base && !env.ALCHEMI_SPEC), "Excluded paths require a static PR review.");
  const limits = {
    maxSourceGrowthBytes: byteLimit(env.ALCHEMI_MAX_SOURCE_GROWTH_BYTES),
    maxUnreachedGrowthBytes: byteLimit(env.ALCHEMI_MAX_UNREACHED_GROWTH_BYTES),
  };
  const budgeted = job.base && Object.values(limits).some(n => n !== null);
  check(!budgeted || !exclude.length, "Source growth limits count every source and allow no excluded paths.");
  const hintSetting = env.ALCHEMI_GROWTH_TEST_HINTS ?? "false";
  check(["true", "false"].includes(hintSetting), "Invalid growth test hints setting.");
  const hints = job.base && hintSetting === "true";
  check(!hints || limits.maxUnreachedGrowthBytes !== null, "Growth test hints require an unreached budget.");
  const maxReviews = number(env.ALCHEMI_MAX_REVIEWS, 100);
  const limit = number(env.ALCHEMI_MAX_ANNOTATIONS, 10);
  const deadline = Date.now() + number(env.ALCHEMI_MAX_MINUTES, 30) * 60000;
  const root = realpathSync(env.GITHUB_WORKSPACE);
  const scratch = outside(root, env.RUNNER_TEMP);
  check(!/[\r\n]/.test(scratch), "Invalid runner temp path.");
  const publish = job.local && env.ALCHEMI_PUBLISH === "true";
  if (publish)
    check(env.GITHUB_SERVER_URL === "https://github.com", "Publication requires GitHub.com.");
  const boundedRequest = (url, opts) => {
    const left = deadline - Date.now();
    check(left > 0, "Review time exhausted before publication.");
    return request(url, { ...opts, signal: AbortSignal.any([opts.signal, AbortSignal.timeout(left)]) });
  };
  const send = publish
    ? await actionPublisher(
        [
          "--root",
          root,
          "--repo",
          env.GITHUB_REPOSITORY,
          "--pr",
          job.number,
          "--base",
          job.base,
          "--head",
          job.head,
        ],
        env.ALCHEMI_TOKEN,
        maxReviews,
        boundedRequest,
      )
    : null;

  const dir = join(mkdtempSync(join(scratch, "alchemi-")), "artifacts");
  const args = ["ci", root, "--output", dir, "--head", job.head];
  if (large === "true") args.push("--large-snapshot");
  for (const path of exclude) args.push("--exclude=" + path);
  if (job.base) args.push("--base", job.base, "--merge-base");
  else args.push("--nightly");
  if (budgeted) {
    if (limits.maxSourceGrowthBytes !== null)
      args.push("--max-source-growth-bytes", String(limits.maxSourceGrowthBytes));
    if (limits.maxUnreachedGrowthBytes !== null)
      args.push("--max-unreached-growth-bytes", String(limits.maxUnreachedGrowthBytes));
    if (hints) args.push("--growth-test-hints");
  }
  const { ALCHEMI_SPEC: spec, ALCHEMI_IMAGE: image, ALCHEMI_ENDPOINT: endpoint } = env;
  if (spec || image || endpoint) {
    check(spec && /^sha256:[a-f0-9]{64}$/.test(image) && endpoint, "Incomplete sandbox configuration.");
    args.push(
      "--spec",
      outside(root, spec),
      "--sandbox-image",
      image,
      "--sandbox-endpoint",
      outside(root, endpoint),
    );
  }
  function execute(command, args, cwd, childEnv) {
    const timeout = deadline - Date.now();
    check(timeout > 0, "Build and review time exhausted.");
    return spawnSync(command, args, {
      cwd,
      timeout,
      killSignal: "SIGKILL",
      env: childEnv,
      stdio: "ignore",
    });
  }
  let binary = env.ALCHEMI_BIN;
  if (!binary) {
    const trusted = outside(root, source);
    const build = execute("cargo", ["build", "--locked", "--release", "-p", "alchemi-cli"], trusted, {
      PATH: env.PATH,
      HOME: env.HOME,
      CARGO_HOME: env.CARGO_HOME,
      RUSTUP_HOME: env.RUSTUP_HOME,
    });
    check(build.status === 0, "Trusted CLI build failed or timed out.");
    binary = join(trusted, "target/release/alchemi");
  }
  const result = execute(outside(root, binary), args, scratch, { PATH: env.PATH });
  check([0, 1, 2].includes(result.status), "CI review failed or timed out.");
  check(
    !exclude.length || existsSync(join(dir, "review.json")),
    "No review. Check that each excluded path has a supported file, the size limits and the history.",
  );
  const report = JSON.parse(readFileSync(join(dir, "review.json"), "utf8"));
  check(
    report.version === 1 &&
      report.headCommit === job.head &&
      report.targetCommit === job.base &&
      isDeepStrictEqual((report.excluded ?? []).map((e) => e.path), exclude) &&
      sha.test(report.baseCommit) &&
      (job.base
        ? report.scope === undefined
        : report.scope === "nightly" && report.baseCommit === job.head) &&
      codes.has(report.verdict) && (budgeted || codes.get(report.verdict) === result.status) &&
      (spec
        ? report.comparison?.image === image
        : !report.comparison && report.behavior === "unverified"),
    "Unexpected or stale review output.",
  );
  const growth = budgeted ? growthDecision(dir, report, limits, result.status, hints) : null;
  appendFileSync(env.GITHUB_OUTPUT, "directory=" + dir + "\nverdict=" + report.verdict + "\n" +
    (growth ? "growth=" + growth.status + "\n" : ""));
  appendFileSync(env.GITHUB_STEP_SUMMARY, readFileSync(join(dir, "digest.md")));
  for (const line of annotations(report, limit)) log(line);
  if (send) await send(report, growth);
  if (scanning === "true") {
    let status = "withheld";
    try {
      const sarif = prepareSarif(report, readFileSync(join(dir, "review.sarif")));
      status = "unconfirmed";
      await uploadSarif(env, sarif, request, deadline);
      status = "complete";
    } catch {
      throw new Stop(
        status === "withheld"
          ? "Code scanning withheld. Check inventory completeness, size and SARIF consistency."
          : "Code scanning unconfirmed. Check repository, default branch, permissions and processing.",
      );
    } finally {
      appendFileSync(env.GITHUB_OUTPUT, "code-scanning=" + status + "\n");
      appendFileSync(env.GITHUB_STEP_SUMMARY, "\nGitHub code scanning · " + status + "\n");
    }
  }
  return result.status;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = await run(process.env);
  } catch (error) {
    // Never echo GitHub responses, credentials or command output.
    console.error(
      "::error::" +
        (error instanceof Stop
          ? error.message
          : "Alchemi incomplete. Check history, runner paths, publication budget and token permissions."),
    );
    process.exitCode = 2;
  }
}
