import { clearsScaling, consistentMeasurement, measurement, sameWorkloads, type Measurements } from "./scaling.js";
import { isDeepStrictEqual } from "node:util";
import { createHash } from "node:crypto";
import { z } from "zod";

const id = z.string().regex(/^[a-f0-9]{64}$/);
const status = z.enum(["passed", "failed", "unverified"]);
const run = z.strictObject({
  suiteId: id.optional(), skippedTests: z.number().int().nonnegative().optional(), snapshotId: id, verdict: z.enum(["passed", "failed", "incomplete"]),
  scaling: z.record(z.string(), measurement).optional(),
  outcomes: z.record(z.string(), status), checks: z.record(z.string(), status),
  blockers: z.number().int().nonnegative(),
});
const attempt = z.strictObject({
  files: z.array(z.string()).min(1).max(4), diffId: id, candidate: run, confirmation: run.nullable(),
  regressions: z.array(z.string()), resolved: z.array(z.string()),
  newIssues: z.array(z.strictObject({ rule: z.string(), file: z.string(), line: z.number().int().nonnegative() })),
  reason: z.string(),
});
export const repairReport = z.strictObject({
  version: z.literal(1), image: z.string(), mode: z.literal("submitted"), submissionId: id, baseline: run,
  attempts: z.array(attempt).max(1), verdict: z.enum(["verified", "rejected", "incomplete"]),
  verified: z.boolean(), reason: z.string(),
});

export const suggestion = z.strictObject({
  commentId:z.string().regex(/^[1-9][0-9]{0,19}$/),
  source:z.enum(["coderabbit","greptile","other"]),
  file:z.string().min(1).max(4096), line:z.number().int().positive(),
  endLine:z.number().int().positive(), diffId:id,
});
export type Suggestion = z.infer<typeof suggestion>;
export const suggestionReport = repairReport.extend({
  mode:z.literal("suggestion"), reviewId:id, suggestion,
});

const control = z.strictObject({
  snapshotId: id, suiteId: id.optional(), valid: z.boolean(), checks: run.shape.checks,
  failures: z.array(z.string()), mismatches: z.array(z.string()),
});
export const setReport = repairReport.extend({
  mode: z.literal("suggestions"), reviewId: id, suggestions: z.array(suggestion).min(2).max(4),
  originalMismatches: z.array(z.string()).min(1).optional(),
  omissions: z.array(z.strictObject({
    commentId: suggestion.shape.commentId, runs: z.array(control).length(2),
    status: z.enum(["required", "unnecessary", "inconclusive"]),
  })).min(2).max(4).optional(),
});

// Match alchemi_core::fingerprint's length-prefixed UTF-8 bytes.
function submissionId(diff: string): string {
  const size = Buffer.alloc(8);
  size.writeBigUInt64BE(BigInt(Buffer.byteLength(diff)));
  return createHash("sha256").update(size).update(diff).digest("hex");
}

export function consistentRepair(
  report: z.infer<typeof repairReport>, code: number, snapshot: string, image: string, diff: string, suiteId?: string,
  audited: Measurements = {}, requiredOutcomes: ReadonlyMap<string, string> = new Map(),
  auditedChecks?: ReadonlyMap<string,string>,
): boolean {
  return report.submissionId === submissionId(diff) &&
    consistentProof(report,code,snapshot,image,suiteId,audited,requiredOutcomes,auditedChecks);
}

export function consistentSuggestion(
  report: z.infer<typeof suggestionReport | typeof setReport>, code:number, snapshot:string, image:string,
  reviewId:string, selected:Suggestion | Suggestion[], suiteId:string|undefined, audited:Measurements,
  outcomes:ReadonlyMap<string,string>, checks:ReadonlyMap<string,string>,
):boolean {
  if (report.reviewId !== reviewId) return false;
  if (report.mode === "suggestions") {
    if (!Array.isArray(selected) || !isDeepStrictEqual(report.suggestions, selected) ||
        !consistentSet(report, suiteId)) return false;
  } else if (Array.isArray(selected) || !isDeepStrictEqual(report.suggestion,selected) ||
      report.submissionId !== selected.diffId ||
      report.attempts.some(t => t.diffId !== selected.diffId || t.files.length !== 1 || t.files[0] !== selected.file)) return false;
  const baseline = report.baseline;
  if (Object.keys(baseline.outcomes).length !== outcomes.size ||
      [...outcomes].some(([key,status])=>baseline.outcomes[key]!==status) ||
      Object.keys(baseline.checks).length !== checks.size ||
      [...checks].some(([key,status])=>baseline.checks[key]!==status) ||
      baseline.suiteId !== suiteId || baseline.verdict!=="failed") return false;
  return consistentProof(report,code,snapshot,image,suiteId,audited,outcomes,checks);
}

function consistentSet(report: z.infer<typeof setReport>, suiteId: string | undefined): boolean {
  const { suggestions, submissionId, omissions, originalMismatches = [], baseline, attempts } = report;
  const files = [...new Set(suggestions.map(s => s.file))].sort();
  if (new Set(suggestions.map(s => s.commentId)).size !== suggestions.length ||
      suggestions.some((s, i) => s.diffId === submissionId || suggestions.slice(i+1).some(t =>
        t.file === s.file && s.line <= t.endLine && t.line <= s.endLine)) ||
      attempts.some(t => t.diffId !== submissionId || !isDeepStrictEqual(t.files, files))) return false;
  if (!omissions) return !report.verified && !originalMismatches.length;
  if (omissions.length !== suggestions.length || !attempts[0]?.confirmation ||
      new Set(originalMismatches).size !== originalMismatches.length ||
      originalMismatches.some(k => baseline.outcomes[k] !== "failed" &&
        !(k.endsWith(" inputs") && baseline.scaling?.[k.slice(0,-7)]?.mutatedSizes?.length))) return false;
  const seen = new Set([baseline.snapshotId, attempts[0].candidate.snapshotId]);
  let verdict = "verified";
  for (const [i, omission] of omissions.entries()) {
    const [a, b] = omission.runs;
    if (omission.commentId !== suggestions[i]?.commentId || !a || !b ||
        seen.has(a.snapshotId) || a.snapshotId !== b.snapshotId) return false;
    seen.add(a.snapshotId);
    const checksMatch = Object.keys(a.checks).length === Object.keys(baseline.checks).length &&
      Object.entries(baseline.checks).every(([name, old]) => a.checks[name] === "passed" ||
        (["test", "node:test"].includes(name) && old === "failed" && a.checks[name] === "failed" && a.mismatches.length));
    const stable = isDeepStrictEqual(a, b) && a.valid && checksMatch && a.suiteId === suiteId &&
      isDeepStrictEqual(a.failures, a.mismatches) && new Set(a.mismatches).size === a.mismatches.length &&
      a.mismatches.every(k => originalMismatches.includes(k));
    const status = !stable ? "inconclusive" : a.mismatches.length ? "required" : "unnecessary";
    if (status !== omission.status) return false;
    if (status === "inconclusive") verdict = "incomplete";
    if (status === "unnecessary" && verdict === "verified") verdict = "rejected";
  }
  return report.verdict === verdict;
}

function consistentProof(
  report: z.infer<typeof repairReport | typeof suggestionReport | typeof setReport>,
  code:number, snapshot:string, image:string, suiteId:string|undefined, audited:Measurements,
  requiredOutcomes:ReadonlyMap<string,string>, auditedChecks?:ReadonlyMap<string,string>,
): boolean {
  const { baseline, attempts, verdict, verified } = report;
  if (code !== { verified: 0, rejected: 1, incomplete: 2 }[verdict] || verified !== (verdict === "verified") ||
      report.image !== image || baseline.snapshotId !== snapshot) return false;
  for (const item of [baseline, ...attempts.flatMap(a => [a.candidate, a.confirmation])]) {
    if (item && Object.entries(item.scaling ?? {}).some(([key, m]) =>
        item.outcomes[key] !== m.status || !consistentMeasurement(m))) return false;
  }
  if (!verified && !(report.mode === "suggestions" && report.omissions)) return true;
  if ([...requiredOutcomes].some(([key, status]) => baseline.outcomes[key] !== status) ||
      Object.keys(baseline.outcomes).some(k => (k.includes(" api ") || k.includes(" journey ") || k.endsWith(" inputs")) && !requiredOutcomes.has(k))) return false;
  if (!sameWorkloads(audited, baseline.scaling ?? {})) return false;
  if (auditedChecks && (auditedChecks.size !== Object.keys(baseline.checks).length ||
      [...auditedChecks].some(([name,status]) => baseline.checks[name] !== status))) return false;
  if (baseline.suiteId !== suiteId || (suiteId && (
      !(baseline.checks.test || baseline.checks["node:test"]) || baseline.skippedTests !== 0))) return false;
  const trial = attempts[0];
  if (!trial || !trial.confirmation || trial.regressions.length || trial.newIssues.length ||
      baseline.verdict !== "failed" || !Object.values(baseline.outcomes).includes("failed") ||
      [...Object.values(baseline.outcomes), ...Object.values(baseline.checks)].includes("unverified")) return false;
  const passed = (after: typeof baseline) => after.verdict === "passed" && !after.blockers &&
    clearsScaling(baseline.scaling ?? {}, after.scaling ?? {}) &&
    after.snapshotId !== snapshot && after.suiteId === suiteId && (!suiteId || after.skippedTests === 0) && (["outcomes", "checks"] as const).every(group =>
      Object.keys(after[group]).length === Object.keys(baseline[group]).length &&
      Object.keys(baseline[group]).every(key => after[group][key] === "passed"));
  return passed(trial.candidate) && passed(trial.confirmation) &&
    trial.candidate.snapshotId === trial.confirmation.snapshotId &&
    Object.keys(baseline.outcomes).every(key => (baseline.outcomes[key] === "failed") === trial.resolved.includes(key));
}
