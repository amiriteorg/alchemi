import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { suiteSchema, type Suite } from "./audit.js";
import { challengeReport, consistentChallenge, type ChallengeSlots, type ReviewContext } from "./challenge.js";

const id = z.string().regex(/^[a-f0-9]{64}$/);
const count = z.number().int().positive().max(1_000_000);
const controls = z.array(z.strictObject({
  name: z.enum(["test","node:test"]), status: z.enum(["passed", "failed"]), evidence: z.string(),
  suite: suiteSchema.optional(),
})).length(2);

export const strengthReport = z.strictObject({
  version: z.literal(1),
  before: challengeReport, after: challengeReport.nullable(),
  retainedSuiteId: id.nullable(), originalCount: count.nullable(), candidateCount: count.nullable(),
  tests: z.array(z.strictObject({
    file: z.string().regex(/^(alchemi_[a-f0-9]{16}\.test\.mjs|test_alchemi_[a-f0-9]{16}\.py)$/),
    witnesses: z.array(z.string()).min(1).max(32), controls,
  })).max(4),
  replays: z.array(z.strictObject({ trialId: id, controls })).max(3),
  verified: z.boolean(), reason: z.string(), diffId: id.nullable(),
});

type Evidence = z.infer<typeof strengthReport>;
const exit = { detected: 0, gaps: 1, incomplete: 2 };

function validControls(checks: z.infer<typeof controls>, fail: boolean, suite?: Suite): boolean {
  return checks.length === 2 && checks.every(c => {
    if (c.status !== (fail ? "failed" : "passed")) return false;
    if (c.name !== (suite?.framework === "node:test" ? "node:test" : "test")) return false;
    const s = c.suite;
    if (!suite || !s) return !suite && !s;
    return s.framework === suite.framework && s.minTests === suite.minTests && s.id === suite.id && s.collected === suite.collected &&
      !s.skipped && s.failed === Number(fail) && s.passed + s.failed === s.collected;
  });
}

// Recompute detection, preservation and the outcomes of both assertion controls.
export function consistentStrength(
  report: Evidence, code: number, snapshot: string, image: string, eligible: ReadonlySet<string>,
  slots: ChallengeSlots, suite?: Suite, review?: ReviewContext,
): boolean {
  const {before, after, tests, replays, verified, diffId} = report;
  if (!consistentChallenge(before, exit[before.verdict], snapshot, image, slots, suite, review) ||
      report.originalCount !== (suite?.collected ?? null) || verified !== !!diffId) return false;
  const incomplete = before.verdict === "incomplete" || after?.verdict === "incomplete";
  if (code !== (incomplete ? 2 : verified ? 0 : 1)) return false;
  if (!after) return report.retainedSuiteId === null && !verified && !tests.length && !replays.length && report.candidateCount === null;
  const candidate = tests[0]?.controls[0]?.suite;
  if (report.retainedSuiteId !== (suite?.id ?? null) || !tests.length || !before.summary.confirmedGaps || before.verdict !== "gaps" ||
      after.snapshotId === snapshot || before.summary.available !== after.summary.available ||
      !isDeepStrictEqual(after.review,before.review) || !isDeepStrictEqual(after.nodeTests,before.nodeTests) || after.pythonTests !== before.pythonTests ||
      report.candidateCount !== (candidate?.collected ?? null) ||
      !consistentChallenge(after, exit[after.verdict], after.snapshotId, image, slots, candidate, review)) return false;
  const gaps = before.trials.filter(t => t.witnesses.length);
  const known = new Set(gaps.flatMap(t => t.witnesses));
  const claimed = tests.flatMap(t => t.witnesses);
  if (new Set(claimed).size !== claimed.length) return false;
  if (new Set(tests.map(t => t.file)).size !== tests.length || replays.length !== gaps.length ||
      tests.some(t => !!before.pythonTests !== t.file.endsWith(".py") || t.witnesses.some(w => !known.has(w) || !eligible.has(w)))) return false;
  const proven = !incomplete && !after.summary.confirmedGaps &&
    (!suite || (candidate && candidate.id !== suite.id && candidate.collected === suite.collected + tests.length)) &&
    tests.every(t => validControls(t.controls, true, candidate)) &&
    gaps.every((g, i) => {
      const replay = replays[i];
      return replay && replay.trialId === g.id && validControls(replay.controls, false, candidate) &&
        tests.some(t => t.witnesses.some(w => g.witnesses.includes(w)));
    }) &&
    before.trials.every((t, i) => {
      const next = after.trials[i];
      return next && next.id === t.id && next.file === t.file && next.line === t.line &&
        next.column === t.column && next.kind === t.kind && next.snapshotId !== t.snapshotId &&
        isDeepStrictEqual(t.runs[0]?.failures, next.runs[0]?.failures) &&
        isDeepStrictEqual(t.runs[0]?.mismatches, next.runs[0]?.mismatches) &&
        ((t.result !== "detected" && !t.witnesses.length) || next.result === "detected");
    });
  return verified === Boolean(proven);
}
