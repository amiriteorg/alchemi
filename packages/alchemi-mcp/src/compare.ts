import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import type { auditReport } from "./audit.js";

export const compareLimit = 4;
const id = z.string().regex(/^[a-f0-9]{64}$/);
const count = z.number().int().nonnegative();
const observation = z.enum(["returned", "missing", "unstable", "failed"]);
const trial = z.strictObject({
  requirementId: z.string(), case: count.positive(), module: z.string(), export: z.string(),
  variation: z.strictObject({
    argument: count.positive().max(16), depth: count.max(4),
    change: z.enum(["increment","decrement","zero","toggle","shorten","extend","empty","reverse"]),
  }).nullable(),
  reference: z.union([observation,z.literal("conflict")]), candidate: observation,
  comparison: z.enum(["same","higher","lower","shorterArray","longerArray","objectKeys","jsonType","value"]).nullable(),
  result: z.enum(["matched", "changed", "inconclusive"]),
});
export const compareReport = z.strictObject({
  version: z.literal(1), snapshotId: id, referenceSnapshotId: id, image: z.string(),
  runtime: z.enum(["node","python"]), limit: z.literal(compareLimit),
  trials: z.array(trial).min(1).max(32 + compareLimit),
  summary: z.strictObject({ seeds: count, generated: count, matched: count, changed: count, inconclusive: count }),
  verdict: z.enum(["matched","changed","incomplete"]),
});

export function compareInputs(audit: z.infer<typeof auditReport>) {
  const calls = audit.requirements.flatMap(r => r.cases.map((c, i) => ({
    requirementId:r.id, case:i+1, module:c.module, export:c.export,
  })));
  return { snapshot: audit.snapshotId, runtime:audit.runtime, calls };
}

export function consistentComparison(
  report: z.infer<typeof compareReport>, code: number, inputs: ReturnType<typeof compareInputs>, image: string,
): boolean {
  const { snapshot, runtime, calls } = inputs;
  if (!calls.length || report.snapshotId !== snapshot || report.image !== image || report.runtime !== runtime) return false;
  const summary = {seeds:0, generated:0, matched:0, changed:0, inconclusive:0};
  for (const [i,t] of report.trials.entries()) {
    const seed = t.variation === null;
    if (seed !== (i < calls.length)) return false;
    const source = {requirementId:t.requirementId, case:t.case, module:t.module, export:t.export};
    if (seed ? !isDeepStrictEqual(calls[i],source) : !calls.some(c=>isDeepStrictEqual(c,source))) return false;
    if (!seed && t.reference === "conflict") return false;
    if ((t.comparison !== null) !== (t.reference === "returned" && t.candidate === "returned")) return false;
    const result = t.comparison === null ? "inconclusive" : t.comparison === "same" ? "matched" : "changed";
    if (result !== t.result || (result === "changed" && snapshot === report.referenceSnapshotId)) return false;
    if (seed) summary.seeds++;
    else summary.generated++;
    summary[result]++;
  }
  const verdict = summary.inconclusive ? "incomplete" : summary.changed ? "changed" : "matched";
  return summary.seeds === calls.length && summary.generated <= compareLimit &&
    isDeepStrictEqual(summary,report.summary) && report.verdict === verdict &&
    code === {matched:0,changed:1,incomplete:2}[verdict];
}
