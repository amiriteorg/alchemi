import { isDeepStrictEqual } from "node:util";
import type { Suite } from "./audit.js";
import { z } from "zod";

export const challengeLimit = 3;
const id = z.string().regex(/^[a-f0-9]{64}$/);
const count = z.number().int().nonnegative();
const examples = z.array(z.string().regex(/^[A-Za-z0-9._-]{1,64} ((case|journey) [1-9][0-9]?|api [1-9][0-9]? step [1-8])$/)).max(32);
const run = z.strictObject({
  suiteId: id.optional(), test: z.enum(["passed", "failed", "unverified"]), prerequisites: z.boolean(), complete: z.boolean(),
  failures: examples, mismatches: examples,
});
const trial = z.strictObject({
  id, snapshotId: id, file: z.string(), line: z.number().int().positive(), column: z.number().int().positive(),
  kind: z.enum(["arithmetic", "boundary", "equality", "logic"]), guidance: z.string(),
  relatedTests: z.array(z.string()), runs: z.array(run).min(1).max(2),
  result: z.enum(["detected", "survived", "inconclusive"]), witnesses: examples,
});
export const challengeReport = z.strictObject({
  version: z.literal(1), image: z.string(), snapshotId: id, contract: z.literal("external"),
  nodeTests: z.strictObject({minTests:count.positive().max(10000)}).optional(),
  pythonTests: z.enum(["unittest", "pytest"]).optional(),
  baseline: z.array(run).min(1).max(2), trials: z.array(trial).max(challengeLimit),
  summary: z.strictObject({ available: count, detected: count, survived: count, confirmedGaps: count, inconclusive: count }),
  verdict: z.enum(["detected", "gaps", "incomplete"]), reason: z.string(),
});

// Check the evidence before an agent can present a sample as fully detected.
export function consistentChallenge(
  report: z.infer<typeof challengeReport>, code: number, snapshot: string, image: string, suite?: Suite,
  api: ReadonlyMap<string, string> = new Map(),
): boolean {
  const { baseline, trials, summary } = report;
  if (report.snapshotId !== snapshot || report.image !== image) return false;
  if (suite?.framework === "node:test") {
    if (report.pythonTests || !report.nodeTests || report.nodeTests.minTests !== suite.minTests ||
        suite.collected < report.nodeTests.minTests || suite.collected > 10000) return false;
  } else if (report.nodeTests || report.pythonTests !== suite?.framework) return false;
  for (const run of [...baseline, ...trials.flatMap(t => t.runs)]) {
    if ([...run.failures, ...run.mismatches].some(k => k.includes(" api ") && !api.has(k))) return false;
  }
  const ready = baseline.length === 2 && baseline[0]?.suiteId === baseline[1]?.suiteId &&
    !!suite === !!baseline[0]?.suiteId && baseline.every(r =>
    r.test === "passed" && r.prerequisites && r.complete && !r.failures.length && !r.mismatches.length);
  if (ready && baseline[0]?.suiteId !== suite?.id) return false;
  if (trials.length !== (ready ? Math.min(challengeLimit, summary.available) : 0)) return false;
  const counts = { available: summary.available, detected: 0, survived: 0, confirmedGaps: 0, inconclusive: 0 };
  const ids = new Set<string>();
  for (const t of trials) {
    if (t.snapshotId === snapshot || ids.has(t.id)) return false;
    ids.add(t.id);
    const [a, b] = t.runs;
    const valid = a && b && isDeepStrictEqual(a, b) && a.prerequisites && a.complete && a.suiteId === suite?.id && a.test !== "unverified";
    const outcome = valid ? (a.test === "passed" ? "survived" : "detected") : "inconclusive";
    if (outcome !== t.result || !isDeepStrictEqual(t.witnesses, outcome === "survived" ? a!.mismatches : []) ||
        t.witnesses.some(w => !a?.failures.includes(w))) return false;
    counts[outcome]++;
    if (t.witnesses.length) counts.confirmedGaps++;
  }
  const verdict = !trials.length || counts.inconclusive ? "incomplete" : counts.survived ? "gaps" : "detected";
  return isDeepStrictEqual(counts, summary) && report.verdict === verdict &&
    code === { detected: 0, gaps: 1, incomplete: 2 }[verdict];
}
