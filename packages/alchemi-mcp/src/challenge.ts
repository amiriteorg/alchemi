import { isDeepStrictEqual } from "node:util";
import { sarifIntegrity, type Suite, type auditReport } from "./audit.js";
import { z } from "zod";

export const challengeLimit = 3;
const id = z.string().regex(/^[a-f0-9]{64}$/);
const count = z.number().int().nonnegative();
const examples = z.array(z.string().regex(/^[A-Za-z0-9._-]{1,64} (case [1-9][0-9]?( inputs)?|journey [1-9][0-9]?|api [1-9][0-9]? step [1-8])$/)).max(32);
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
const target = z.strictObject({
  file: z.string().min(1).max(4096), line: count.positive(), endLine: count.positive(),
  priority: z.enum(["review","blocker"]), rule: z.string(), evidence: z.string(),
  available: count.nullable(), trials: z.array(count.max(challengeLimit-1)).max(challengeLimit),
});
const review = z.strictObject({ id, sarifIntegrity:sarifIntegrity.optional(), targets: z.array(target).max(200) });
export const challengeReport = z.strictObject({
  review: review.optional(),
  version: z.literal(1), image: z.string(), snapshotId: id, contract: z.literal("external"),
  nodeTests: z.strictObject({minTests:count.positive().max(10000)}).optional(),
  pythonTests: z.enum(["unittest", "pytest"]).optional(),
  baseline: z.array(run).min(1).max(2), trials: z.array(trial).max(challengeLimit),
  summary: z.strictObject({ available: count, detected: count, survived: count, confirmedGaps: count, inconclusive: count }),
  verdict: z.enum(["detected", "gaps", "incomplete"]), reason: z.string(),
});

type Audit = z.infer<typeof auditReport>;
export type ReviewContext = { id: string; integrity?: z.infer<typeof sarifIntegrity>; targets: string[] };
function key(t: Pick<Audit["issues"][number], "file" | "line" | "endLine" | "rule" | "priority" | "evidence">) {
  return JSON.stringify([t.file, t.line, t.endLine, t.rule, t.priority, t.evidence]);
}

// Only independent behavioral checks can establish a baseline. Imported
// SARIF blockers stay in the audit even if tests detect every mutation.
export function reviewContext(a: Audit): ReviewContext | undefined {
  const inputs = a.reviewInputs;
  if (!inputs || !a.requirements.length || a.requirements.some(r=>r.status!=="passed") ||
      !a.checks.some(c=>c.name==="test" || c.name==="node:test") ||
      a.checks.some(c=>c.status!=="passed") ||
      a.issues.some(i=>i.priority==="blocker" && !i.rule.startsWith("sarif."))) return;
  const targets = a.issues.filter(i=>/^(sarif|github)\./.test(i.rule));
  if (!targets.length || targets.some(t=>!t.endLine || t.endLine<t.line)) return;
  return {id:inputs.id, integrity:inputs.sarifIntegrity, targets:targets.map(key).sort()};
}

// Mirror Evidence::collect in alchemi-core. A case that changes its
// arguments occupies the same position as its ordinary output check.
export type ChallengeSlots = ReadonlyMap<string, number>;
export function challengeSlots(audit: Audit): ChallengeSlots {
  const slots = new Map<string, number>();
  let position = 0;
  for (const r of audit.requirements) {
    r.api?.forEach((scenario,i) => scenario.steps.forEach((_,j) =>
      slots.set(r.id+" api "+(i+1)+" step "+(j+1),position++)));
    r.cases.forEach((c,i) => {
      const label = r.id+" case "+(i+1);
      if (c.inputCheck) slots.set(label+" inputs",position);
      slots.set(label,position++);
    });
    r.journeys?.forEach((_,i) => slots.set(r.id+" journey "+(i+1),position++));
  }
  return slots;
}

function consistentExamples(sample: z.infer<typeof run>, slots: ChallengeSlots): boolean {
  let previous = -1;
  let mismatch = 0;
  for (const failure of sample.failures) {
    const position = slots.get(failure);
    if (position === undefined || position <= previous) return false;
    previous = position;
    if (sample.mismatches[mismatch] === failure) mismatch++;
    else if (failure.endsWith(" inputs")) return false;
  }
  return mismatch === sample.mismatches.length;
}

function consistentTargets(r: z.infer<typeof challengeReport>, ready: boolean, expected?: ReviewContext) {
  if (!expected || !r.review) return !expected && !r.review;
  const {id, targets} = r.review;
  if (!isDeepStrictEqual(r.review.sarifIntegrity,expected.integrity) || id!==expected.id || !isDeepStrictEqual(targets.map(key).sort(),expected.targets)) return false;
  const seen = new Set<number>();
  let total = 0;
  for (const t of targets) {
    const indices = r.trials.flatMap((trial,i)=>trial.file===t.file && trial.line>=t.line && trial.line<=t.endLine ? [i] : []);
    if (!isDeepStrictEqual(indices,t.trials) || ready !== (t.available!==null)) return false;
    const available = t.available ?? 0;
    if (available < indices.length || available > r.summary.available ||
        (r.trials.length===r.summary.available && available!==indices.length)) return false;
    total += available;
    for (const i of indices) seen.add(i);
  }
  return seen.size===r.trials.length && r.summary.available<=total;
}

// Check the evidence before an agent can present a sample as fully detected.
export function consistentChallenge(
  report: z.infer<typeof challengeReport>, code: number, snapshot: string, image: string,
  slots: ChallengeSlots, suite?: Suite, expected?: ReviewContext,
): boolean {
  const { baseline, trials, summary } = report;
  if (report.snapshotId !== snapshot || report.image !== image) return false;
  if (suite?.framework === "node:test") {
    if (report.pythonTests || !report.nodeTests || report.nodeTests.minTests !== suite.minTests ||
        suite.collected < report.nodeTests.minTests || suite.collected > 10000) return false;
  } else if (report.nodeTests || report.pythonTests !== suite?.framework) return false;
  for (const run of [...baseline, ...trials.flatMap(t => t.runs)]) {
    if (!consistentExamples(run, slots)) return false;
  }
  const ready = baseline.length === 2 && baseline[0]?.suiteId === baseline[1]?.suiteId &&
    !!suite === !!baseline[0]?.suiteId && baseline.every(r =>
    r.test === "passed" && r.prerequisites && r.complete && !r.failures.length && !r.mismatches.length);
  if (!consistentTargets(report, ready, expected)) return false;
  if (ready && baseline[0]?.suiteId !== suite?.id) return false;
  if (trials.length !== (ready ? Math.min(challengeLimit, summary.available) : 0)) return false;
  const counts = { available: summary.available, detected: 0, survived: 0, confirmedGaps: 0, inconclusive: 0 };
  const ids = new Set<string>();
  const sites = new Set<string>();
  for (const t of trials) {
    const site = JSON.stringify([t.file,t.line,t.column]);
    if (t.snapshotId === snapshot || ids.has(t.id) || sites.has(site)) return false;
    sites.add(site);
    ids.add(t.id);
    const [a, b] = t.runs;
    const valid = a && b && isDeepStrictEqual(a, b) && a.prerequisites && a.complete && a.suiteId === suite?.id && a.test !== "unverified";
    const outcome = valid ? (a.test === "passed" ? "survived" : "detected") : "inconclusive";
    if (outcome !== t.result || !isDeepStrictEqual(t.witnesses, outcome === "survived" ? a!.mismatches : []) ||
        t.witnesses.some(w => !a?.failures.includes(w))) return false;
    counts[outcome]++;
    if (t.witnesses.length) counts.confirmedGaps++;
  }
  const missing = report.review?.targets.some(t=>!t.trials.length);
  const verdict = !trials.length || counts.inconclusive || missing ? "incomplete" : counts.survived ? "gaps" : "detected";
  return isDeepStrictEqual(counts, summary) && report.verdict === verdict &&
    code === { detected: 0, gaps: 1, incomplete: 2 }[verdict];
}
