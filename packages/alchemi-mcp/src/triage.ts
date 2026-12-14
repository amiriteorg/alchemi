import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { attempt, commitId, testKey, validAttempt } from "./bisect.js";

export const runId = z.string().regex(/^[a-f0-9]{64}$/);
const pair = z.tuple([attempt, attempt]);
const evidence = z.strictObject({
  commit: commitId, snapshotId: runId, inputId: runId,
  recorded: z.enum(["passed", "failed", "unverified"]),
  suiteId: runId.optional(), skippedTests: z.number().int().min(0).max(1_000_000).optional(),
  attempts: pair,
});
export const triageReport = z.strictObject({
  version: z.literal(1), runId, test: testKey, image: z.string().regex(/^sha256:[a-f0-9]{64}$/),
  baseline: evidence, current: evidence,
  health: z.tuple([z.boolean(), z.boolean()]).nullable(),
  restoration: z.strictObject({moduleId: runId, inputId: runId, attempts: pair}).nullable(),
  verdict: z.enum(["regression", "flaky", "existing-failure", "infrastructure", "dependency", "inconclusive"]),
});

type Evidence = z.infer<typeof evidence>;
type Report = z.infer<typeof triageReport>;
const unavailable = (e: Evidence) => e.attempts.every(a => a.signal === "unverified" && !a.suite);
const passing = (attempts: Evidence["attempts"]) => attempts.every(a => a.signal === "passed");
const comparable = (e: Evidence) => e.attempts.every(a => a.signal !== "unverified" &&
  a.suite?.suiteId === e.suiteId && (!a.suite || e.skippedTests === 0));

// Check the evidence independently of the supplied verdict. Git and the
// operator's artifact stay in the CLI.
export function consistentTriage(r: Report, code: number, test: string, run: string, image: string): boolean {
  const {baseline: base, current: head, health, restoration, verdict} = r;
  const native = !test.includes(" ");
  const sides = [base, head];
  if (r.test !== test || r.image !== image || r.runId !== run || head.recorded === "passed" ||
      head.commit.length !== base.commit.length ||
      (head.commit === base.commit && head.snapshotId !== base.snapshotId) ||
      (head.snapshotId === base.snapshotId && head.inputId !== base.inputId) ||
      code !== (verdict === "inconclusive" ? 2 : 0)) return false;
  for (const e of sides) {
    if ((e.suiteId === undefined) !== (e.skippedTests === undefined) ||
        (e.suiteId ? !native : native && e.recorded !== "unverified") ||
        !e.attempts.every(a => validAttempt(a, test))) return false;
  }
  const needsHealth = sides.every(e => e.recorded === "unverified" && unavailable(e) && !e.suiteId);
  if (health && !needsHealth) return false;
  if (restoration) {
    if (!test.includes(" case ") || base.recorded !== "passed" || !passing(base.attempts) ||
        !unavailable(head) || head.inputId === base.inputId || restoration.inputId === head.inputId ||
        !restoration.attempts.every(a => validAttempt(a, test))) return false;
    return verdict === (passing(restoration.attempts) ? "dependency" : "inconclusive");
  }
  if (health) return verdict === (health.every(ok => !ok) ? "infrastructure" : "inconclusive");

  const [a, b] = head.attempts, [c, d] = base.attempts;
  if (head.recorded !== "failed" || !comparable(head) || a.suite?.collected !== b.suite?.collected)
    return verdict === "inconclusive";
  if (a.signal === "passed" || b.signal === "passed") return verdict === "flaky";
  if (!isDeepStrictEqual(a, b) || !isDeepStrictEqual(c, d) || !comparable(base) ||
      base.suiteId !== head.suiteId || c.suite?.collected !== a.suite?.collected)
    return verdict === "inconclusive";
  if (base.recorded === "passed" && c.signal === "passed")
    return verdict === (base.inputId === head.inputId ? "flaky" : "regression");
  if (base.recorded === "failed" && isDeepStrictEqual(c, a)) return verdict === "existing-failure";
  return verdict === "inconclusive";
}
