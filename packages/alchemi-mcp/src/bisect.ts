import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { trial, consistentTrial } from "./review.js";

export const commitId = z.string().regex(/^[a-f0-9]{40}([a-f0-9]{24})?$/);
export const testKey = z.string().max(100).regex(
  /^(?:node:test|unittest|pytest|[a-zA-Z0-9._-]{1,64} (?:case [1-9]\d*(?: inputs)?|api [1-9]\d* step [1-9]\d*|journey [1-9]\d*))$/,
);
export const attempt = z.strictObject({
  signal: z.enum(["passed", "output-mismatch", "error-mismatch", "input-mutation", "performance",
    "response-mismatch", "journey-mismatch", "test-failures", "unverified"]),
  suite: trial.optional(),
});
const probe = z.strictObject({
  commit: commitId, snapshotId: z.string().regex(/^[0-9a-f]{64}$/),
  attempts: z.tuple([attempt, attempt]),
});
export const bisectReport = z.strictObject({
  version: z.literal(1), test: testKey, image: z.string().regex(/^sha256:[a-f0-9]{64}$/),
  history: z.array(commitId).min(2).max(33), probes: z.array(probe).min(1).max(33),
  verdict: z.enum(["located", "good-failed", "bad-passed", "unstable", "incomplete", "suite-changed", "failure-changed"]),
  firstBad: commitId.nullable(), lastGood: commitId.nullable(),
});

type Attempt = z.infer<typeof attempt>;
type Report = z.infer<typeof bisectReport>;

export function validAttempt({signal, suite}: Attempt, key: string): boolean {
  if (!key.includes(" ")) {
    if (!suite) return signal === "unverified";
    if (!consistentTrial(suite, key === "node:test") || (key === "node:test" && !suite.collected)) return false;
    return signal === (suite.skipped || !suite.collected ? "unverified" : suite.failed ? "test-failures" : "passed");
  }
  if (suite) return false;
  if (signal === "passed" || signal === "unverified") return true;
  if (key.includes(" api ")) return signal === "response-mismatch";
  if (key.includes(" journey ")) return signal === "journey-mismatch";
  if (key.endsWith(" inputs")) return signal === "input-mutation";
  return ["input-mutation", "performance", "output-mismatch", "error-mismatch"].includes(signal);
}

// Replay the CLI's probe order, including the prefix check for reverted failures.
// The CLI alone reads Git. This checks internal consistency, not Git ancestry.
export function consistentBisect(report: Report, code: number, test: string, good: string, bad: string, image: string): boolean {
  const {history, probes, firstBad, lastGood, verdict} = report;
  if (report.test !== test || report.image !== image || history[0] !== good || history.at(-1) !== bad ||
      history.some(id => id.length !== good.length) || new Set(history).size !== history.length) return false;
  const tip = history.length - 1;
  let index = 0, low = 0, high = tip;
  const seen = new Set<number>();
  const snapshots = new Map<string, Attempt>();
  for (const [i, p] of probes.entries()) {
    if (p.commit !== history[index] || seen.has(index) || !p.attempts.every(t => validAttempt(t, test))) return false;
    seen.add(index);
    const stop = (why: Report["verdict"]) => i === probes.length - 1 && verdict === why &&
      code === 2 && firstBad === null && lastGood === null;
    const [a, b] = p.attempts;
    if (a.signal === "unverified" || b.signal === "unverified") return stop("incomplete");
    const previous = snapshots.get(p.snapshotId);
    if (!isDeepStrictEqual(a, b) || (previous && !isDeepStrictEqual(a, previous))) return stop("unstable");
    snapshots.set(p.snapshotId, a);
    const suite = probes[0]!.attempts[0].suite;
    if (a.suite?.suiteId !== suite?.suiteId || a.suite?.collected !== suite?.collected) return stop("suite-changed");
    const passed = a.signal === "passed";
    if (index === 0) {
      if (!passed) return stop("good-failed");
      index = tip;
      continue;
    }
    if (index === tip && passed) return stop("bad-passed");
    if (!passed && !isDeepStrictEqual(a, probes[1]!.attempts[0])) return stop("failure-changed");
    if (passed) low = Math.max(low, index);
    else high = index;
    if (high > low + 1) index = Math.floor((high + low) / 2);
    else {
      index = history.findIndex((_, j) => j < high && !seen.has(j));
      if (index < 0) return i === probes.length - 1 && code === 0 && verdict === "located" &&
        firstBad === history[high] && lastGood === history[high - 1];
    }
  }
  return false;
}
