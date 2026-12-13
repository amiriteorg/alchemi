import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { measurement, consistentMeasurement } from "./scaling.js";
import type { auditReport } from "./audit.js";

export const compareLimit = 4;
const id = z.string().regex(/^[a-f0-9]{64}$/);
const count = z.number().int().nonnegative();
const observation = z.enum(["returned", "raised", "missing", "unstable", "failed", "mutated"]);
const trial = z.strictObject({
  requirementId: z.string(), case: count.positive(), module: z.string(), export: z.string(),
  variation: z.strictObject({
    argument: count.positive().max(16), depth: count.max(4),
    change: z.enum(["increment","decrement","zero","toggle","shorten","extend","empty","reverse"]),
  }).nullable(),
  preserveArgs: z.literal(true).optional(),
  reference: z.union([observation,z.literal("conflict")]), candidate: observation,
  comparison: z.enum(["same","higher","lower","shorterArray","longerArray","objectKeys","jsonType","value","changedArgs","accepted","errorClass"]).nullable(),
  result: z.enum(["matched", "changed", "inconclusive"]),
});
const workload = z.strictObject({
  trial: count.positive().max(32), reference: measurement, candidate: measurement,
  trends: z.array(z.enum(["slower","faster","unclear","withinTolerance"])).length(3).nullable(),
});
export const compareReport = z.strictObject({
  version: z.literal(1), snapshotId: id, referenceSnapshotId: id, image: z.string(),
  runtime: z.enum(["node","python"]), limit: z.literal(compareLimit),
  trials: z.array(trial).min(1).max(32 + compareLimit),
  summary: z.strictObject({ seeds: count, generated: count, matched: count, changed: count, inconclusive: count }),
  performance: z.array(workload).max(4).optional(),
  verdict: z.enum(["matched","changed","regressed","overBudget","incomplete"]),
});

export function compareInputs(audit: z.infer<typeof auditReport>) {
  const calls = audit.requirements.flatMap(r => r.cases.map((c, i) => ({
    requirementId:r.id, case:i+1, module:c.module, export:c.export, preserveArgs:!!c.inputCheck,
  })));
  const workloads = audit.requirements.flatMap(r => r.cases).flatMap((c,i) =>
    c.scaling ? [{trial:i+1, config:c.scaling}] : []);
  const rejections = audit.requirements.flatMap(r => r.cases.map(c=>!!c.errorCheck));
  return { snapshot: audit.snapshotId, runtime:audit.runtime, calls, workloads, rejections };
}

type Measurement = z.infer<typeof measurement>;
function envelope(m: Measurement,i: number) {
  const limits = m.runs.map(run => run.levels[i]!.medianIntervalMs);
  return [Math.min(...limits.map(a=>a[0]!)), Math.max(...limits.map(a=>a[1]!))] as const;
}

function trend(w: z.infer<typeof workload>, i: number, identical: boolean) {
  const [rl,rh] = envelope(w.reference,i);
  const [cl,ch] = envelope(w.candidate,i);
  const limit = (ms: number) => Math.max(ms*1.25, ms+0.5);
  if (cl > limit(rh)) return identical ? "unclear" : "slower";
  if (rl > limit(ch)) return identical ? "unclear" : "faster";
  return ch <= limit(rl) ? "withinTolerance" : "unclear";
}

function performanceVerdict(report: z.infer<typeof compareReport>, inputs: ReturnType<typeof compareInputs>) {
  const rows = report.performance;
  if (!rows || !rows.length || rows.length !== inputs.workloads.length) return;
  const complete = rows.every(w => w.reference.runs.length === 2 && w.candidate.runs.length === 2);
  const identical = report.referenceSnapshotId === report.snapshotId;
  for (const [i,w] of rows.entries()) {
    const { trial, config } = inputs.workloads[i]!;
    if (w.trial !== trial || [w.reference,w.candidate].some(m =>
        (m.mutatedSizes && !inputs.calls[trial-1]?.preserveArgs) || !consistentMeasurement(m) || m.input !== config.input || !isDeepStrictEqual(m.sizes,config.sizes) ||
        m.maxGrowth !== config.maxGrowth || m.maxP95Ms !== config.maxP95Ms)) return;
    if (complete ? !w.trends || w.trends.some((value,j) => value !== trend(w,j,identical)) : w.trends !== null) return;
  }
  if (!complete) return "incomplete";
  if (rows.some(w => w.trends!.includes("slower"))) return "regressed";
  if (rows.some(w => w.candidate.status === "failed")) return "overBudget";
  if (rows.some(w => w.trends!.includes("unclear") || w.candidate.status === "unverified")) return "incomplete";
  return "matched";
}

export function consistentComparison(
  report: z.infer<typeof compareReport>, code: number, inputs: ReturnType<typeof compareInputs>, image: string, performance = false,
): boolean {
  const { snapshot, runtime, calls } = inputs;
  if (!calls.length || report.snapshotId !== snapshot || report.image !== image || report.runtime !== runtime) return false;
  const summary = {seeds:0, generated:0, matched:0, changed:0, inconclusive:0};
  for (const [i,t] of report.trials.entries()) {
    const seed = t.variation === null;
    if (seed !== (i < calls.length)) return false;
    const source = {requirementId:t.requirementId, case:t.case, module:t.module, export:t.export, preserveArgs:!!t.preserveArgs};
    const index = seed ? i : calls.findIndex(c=>isDeepStrictEqual(c,source));
    if (index < 0 || !isDeepStrictEqual(calls[index],source)) return false;
    const rejection = inputs.rejections[index];
    if (rejection && (!seed || t.reference === "returned")) return false;
    if (!rejection && (t.reference === "raised" || t.candidate === "raised")) return false;
    if (!seed && t.reference === "conflict") return false;
    if (!t.preserveArgs && (t.reference === "mutated" || t.candidate === "mutated")) return false;
    const mutated = (t.reference === "returned" || t.reference === "raised") && t.candidate === "mutated";
    const accepted = t.reference === "raised" && t.candidate === "returned";
    const raised = t.reference === "raised" && t.candidate === "raised";
    if ((t.comparison === "changedArgs") !== mutated || (t.comparison === "accepted") !== accepted ||
        (raised && t.comparison !== "same" && t.comparison !== "errorClass") ||
        (!raised && t.comparison === "errorClass") ||
        (t.comparison !== null) !== (accepted || raised || mutated || (t.reference === "returned" && t.candidate === "returned"))) return false;
    const result = t.comparison === null ? "inconclusive" : t.comparison === "same" ? "matched" : "changed";
    if (result !== t.result || (result === "changed" && snapshot === report.referenceSnapshotId)) return false;
    if (seed) summary.seeds++;
    else summary.generated++;
    summary[result]++;
  }
  const behavior = summary.inconclusive ? "incomplete" : summary.changed ? "changed" : "matched";
  if (performance !== !!report.performance || (performance && !inputs.workloads.length) ||
      (behavior !== "matched" && report.performance?.length)) return false;
  const verdict = performance && behavior === "matched" ? performanceVerdict(report,inputs) : behavior;
  if (!verdict) return false;
  return summary.seeds === calls.length && summary.generated <= compareLimit &&
    isDeepStrictEqual(summary,report.summary) && report.verdict === verdict &&
    code === {matched:0,changed:1,regressed:1,overBudget:1,incomplete:2}[verdict];
}
