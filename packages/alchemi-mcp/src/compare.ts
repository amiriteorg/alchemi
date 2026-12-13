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
const httpObservation = z.strictObject({
  state:z.enum(["passed","conflict","unstable","unavailable"]),
  status:z.number().int().min(200).max(599).nullable(),
});
const httpTrial = z.strictObject({
  requirementId:z.string(), scenario:count.positive().max(32), step:count.positive().max(8),
  module:z.string(), export:z.string(), method:z.enum(["GET","POST","PUT","PATCH","DELETE"]),
  expectedStatus:z.number().int().min(200).max(599), expectsJson:z.boolean(),
  reference:httpObservation, candidate:httpObservation,
  comparison:z.enum(["same","status","contentType","body","objectKeys","fieldsAdded","fieldsRemoved","longerArray","shorterArray","jsonType","value"]).nullable(),
  result:z.enum(["matched","changed","inconclusive"]),
});
const workload = z.strictObject({
  trial: count.positive().max(32), reference: measurement, candidate: measurement,
  trends: z.array(z.enum(["slower","faster","unclear","withinTolerance"])).length(3).nullable(),
});
export const compareReport = z.strictObject({
  version: z.literal(1), snapshotId: id, referenceSnapshotId: id, image: z.string(),
  runtime: z.enum(["node","python"]), limit: z.literal(compareLimit),
  trials: z.array(trial).max(32 + compareLimit),
  http: z.array(httpTrial).min(1).max(32).optional(),
  summary: z.strictObject({ requests:count.positive().max(32).optional(), seeds: count, generated: count, matched: count, changed: count, inconclusive: count }),
  performance: z.array(workload).max(4).optional(),
  verdict: z.enum(["matched","changed","regressed","overBudget","incomplete"]),
});

export function compareInputs(audit: z.infer<typeof auditReport>, api = false) {
  const calls = audit.requirements.flatMap(r => r.cases.map((c, i) => ({
    requirementId:r.id, case:i+1, module:c.module, export:c.export, preserveArgs:!!c.inputCheck,
  })));
  const workloads = audit.requirements.flatMap(r => r.cases).flatMap((c,i) =>
    c.scaling ? [{trial:i+1, config:c.scaling}] : []);
  const rejections = audit.requirements.flatMap(r => r.cases.map(c=>!!c.errorCheck));
  const requests = api ? audit.requirements.flatMap(r => (r.api ?? []).flatMap((s,i) =>
    s.steps.map((step,j) => ({
      source:{ requirementId:r.id, scenario:i+1, step:j+1, method:step.method, module:s.module,
        export:s.export, expectedStatus:step.expectedStatus, expectsJson:step.expectsJson },
      flexible:step.schemaCheck?.exact === false,
    })))) : [];
  return { snapshot: audit.snapshotId, runtime:audit.runtime, calls, workloads, rejections, api, requests };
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

function consistentHttp(report: z.infer<typeof compareReport>, inputs: ReturnType<typeof compareInputs>) {
  const { requests, api } = inputs;
  const rows = report.http;
  if (!api) return !rows && report.summary.requests === undefined;
  if (!requests.length || rows?.length !== requests.length || report.summary.requests !== requests.length) return false;
  for (const [i,row] of rows.entries()) {
    const { reference, candidate, comparison, result, ...source } = row;
    const expected = requests[i]!;
    if (!isDeepStrictEqual(source,expected.source)) return false;
    const group = rows.filter(t => t.requirementId === row.requirementId && t.scenario === row.scenario);
    for (const key of ["reference","candidate"] as const) {
      const { state, status } = row[key];
      if ((status === null) !== (state === "unavailable" || state === "unstable")) return false;
      if (status === null && group.some(t => t[key].state !== state)) return false;
      if (state === "passed" && status !== row.expectedStatus) return false;
    }
    const unclear = group.some(t => t.reference.state !== "passed" || t.candidate.status === null ||
      (t.candidate.state === "conflict" && t.candidate.status >= 500));
    if (unclear !== (comparison === null)) return false;
    if (comparison !== null) {
      if ((comparison === "status") !== (reference.status !== candidate.status)) return false;
      if (comparison === "same" && candidate.state !== "passed") return false;
      if (!row.expectsJson && !["status","body","same"].includes(comparison)) return false;
      if (comparison !== "same" && candidate.state === "passed" &&
          (!expected.flexible || ["contentType","body"].includes(comparison))) return false;
    }
    if (result !== (unclear ? "inconclusive" : comparison === "same" ? "matched" : "changed") ||
        (result === "changed" && report.snapshotId === report.referenceSnapshotId)) return false;
  }
  return true;
}

export function consistentComparison(
  report: z.infer<typeof compareReport>, code: number, inputs: ReturnType<typeof compareInputs>, image: string, performance = false,
): boolean {
  const { snapshot, runtime, calls } = inputs;
  if ((!calls.length && !inputs.requests.length) || !consistentHttp(report,inputs) || report.snapshotId !== snapshot || report.image !== image || report.runtime !== runtime) return false;
  const summary = {seeds:0, generated:0, matched:0, changed:0, inconclusive:0,
    ...(report.http ? {requests:report.http.length} : {})};
  for (const step of report.http ?? []) summary[step.result]++;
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
