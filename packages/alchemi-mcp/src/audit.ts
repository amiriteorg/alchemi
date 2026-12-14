import { suggestion } from "./repair.js";
import { dependency, snykInputs } from "./dependency.js";
import { consistentScenario, scenario } from "./api.js";
import { consistentMeasurement, measurement } from "./scaling.js";
import { z } from "zod";
import { consistentInvariants, invariants } from "./invariants.js";

// Project only explicitly supported fields. Leave free-form README/claim text,
// arguments, source trees and raw subprocess output on the local machine.
const count = z.number().int().nonnegative();
const path = z.string().min(1).max(4096);
const status = z.enum(["passed", "failed", "unverified"]);
export const suiteSchema = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/), framework: z.enum(["unittest", "pytest", "node:test"]),
  minTests: count.positive().max(10000).optional(),
  collected: count, passed: count, failed: count, skipped: count,
});
export type Suite = z.infer<typeof suiteSchema>;

const errorClass = z.enum(["TypeError","RangeError","ValueError","IndexError","KeyError"]);
const errorCheck = z.strictObject({
  expected: errorClass,
  observed: z.union([errorClass,z.enum(["returned","other"])]).nullable(),
});
const observation = z.object({
  errorCheck: errorCheck.optional(),
  module: path, export: z.string(), status, evidence: z.string(), samples: count,
  inputCheck: z.strictObject({
    status, changedArgs: z.array(count.positive().max(16)).max(16),
  }).optional(),
  scaling: measurement.optional(),
  medianMs: z.number().nullable(), maxMedianMs: z.number().nullable(),
});

const targetRef = z.string().regex(/^(?:[A-Za-z0-9_:.-]{1,128}|@[1-8])$/);
const selector = z.strictObject({
  by: z.enum(["id","key","label","button","link","textbox","searchbox","spinbutton","combobox","checkbox","radio","switch","tab","menuitem","heading","status","alert","region","dialog","listitem","cell","row","option","progressbar"]),
  problem: z.enum(["missing","ambiguous","unavailable"]).optional(),
});
const selectors = z.strictObject({
  steps: z.array(selector).max(16), assertions: z.array(selector).min(1).max(8),
});
const transition = z.strictObject({
  step: count.min(1).max(16), action: z.enum(["click","fill","press"]),
  controlMs: count.min(100).max(2500).nullable(),
  checks: z.array(z.strictObject({
    assertion: count.min(1).max(8), reference: targetRef, before: status, after: status, withoutAction: status,
  })).min(1).max(8),
});
const duration = count.max(10000);
const counter = count.max(4294967295);
const performance = z.strictObject({
  limits: z.strictObject({
    maxScriptMs: duration.optional(), maxLayoutMs: duration.optional(),
    maxLayoutCount: counter.optional(), maxBlockingResources: counter.optional(),
    maxAssetBytes: counter.optional(), maxInteractionMs: duration.optional(),
  }),
  sample: z.strictObject({
    scriptMs: duration.nullable(), layoutMs: duration.nullable(),
    layoutCount: counter.nullable(), blockingResources: counter.nullable(), assetBytes: counter,
  }).nullable(),
});
export const journey = z.object({
  performance: performance.optional(),
  reloadChecks: z.array(z.strictObject({
    step: count.min(1).max(16), distinctStart: status, beforeReload: status, afterReload: status, afterRestart: status.optional(),
  })).min(1).max(4).optional(),
  transition: transition.optional(),
  selectors: selectors.optional(),
  page: path, viewport: z.enum(["mobile", "desktop"]), status, evidence: z.string(),
  completedSteps: count.max(16), assertions: count.min(1).max(8), mismatches: z.array(targetRef).max(8),
  loadMs: count.nullable(), maxLoadMs: count.nullable(), overflowPx: count.nullable(),
  lcpMs: count.nullable(), maxLcpMs: count.nullable(), worstInteractionMs: duration.nullable(),
  layoutShift: z.number().nonnegative().nullable(), maxLayoutShift: z.number().nonnegative().nullable(),
  pageErrors: count.nullable(), blockedRequests: count.nullable(),
  loadedAssets: z.array(path).max(1000).nullable(), changedAssets: z.array(path).max(1000).optional(),
  accessibility: z.array(z.object({
    rule: z.string(), impact: z.enum(["minor", "moderate", "serious", "critical"]), nodes: count,
  })).max(256).nullable(),
});

const requirementId = z.string().regex(/^[A-Za-z0-9._-]{1,64}$/);
const line = z.number().int().positive();
const browserScenario = z.strictObject({
  line, firstJourney: line.max(32), viewports: z.array(z.enum(["desktop", "mobile"])).min(1).max(2),
  steps: z.array(z.strictObject({
    line, verifyOnReload: z.literal(true).optional(), verifyOnRestart: z.literal(true).optional(),
    action: z.enum(["fill", "click", "press", "waitFor"]),
  })).max(16),
  assertions: z.array(z.strictObject({ line, id: targetRef, change: z.literal(true).optional() })).min(1).max(8),
});
const checklist = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/),
  entries: z.array(z.strictObject({
    requirementId, requestedId: requirementId.nullable(), line, exampleLines: z.array(line).max(32),
    scenarios: z.array(browserScenario).min(1).max(32).optional(),
    kind: z.enum(["added", "linked", "changed", "ambiguous"]),
  })).min(1).max(100),
});

const examples = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/),
  entries: z.array(z.strictObject({
    requirementId, line, exampleLines: z.array(line).max(32), unsupportedLine: line.optional(), promiseLine: line.optional(),
  })).min(1).max(100),
});

const position = z.number().int().min(1).max(32);
const table = z.strictObject({
  firstCase: position, rowCount: position, shape: z.array(position).min(1).max(8),
  cells: z.array(z.strictObject({row:position, positions:z.array(position).min(1).max(8)})).min(1).max(32),
});

export const sarifIntegrity = z.strictObject({
  scope:z.enum(["listed","web"]), runs:count.positive().max(4096),
  files:count.positive().max(4096), webFiles:count.max(4096),
});

export const auditReport = z.object({
  version: z.literal(1),
  snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  verdict: z.enum(["passed", "failed", "incomplete"]),
  runtime: z.enum(["node", "python"]),
  image: z.string().regex(/^sha256:[a-f0-9]{64}$/).nullable(),
  contract: z.enum(["draft", "repository", "external"]),
  snykInputs: snykInputs.optional(),
  reviewInputs: z.strictObject({
    id: z.string().regex(/^[a-f0-9]{64}$/),
    revision: z.string().regex(/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/).nullable(),
    suggestions: z.array(suggestion).max(32).optional(),
    sarifIntegrity: sarifIntegrity.optional(),
    sarifReports: count.max(8), sarifFindings: count.max(200), comments: count.max(200),
    overlaps: z.array(z.array(count.max(199)).min(2).max(200)).max(100),
  }).optional(),
  checklist: checklist.optional(),
  examples: examples.optional(),
  openapi: z.strictObject({
    id: z.string().regex(/^[a-f0-9]{64}$/),
    entries: z.array(z.strictObject({
      requirementId, pathIndex: line.max(100), line: line.max(2097152),
      method: z.enum(["GET","POST","PUT","PATCH","DELETE","HEAD","OPTIONS","TRACE"]),
      examples: count.max(32), schemaChecks: count.positive().max(32).optional(), gap: z.enum([
        "Use a supported response schema with explicit types and local references.",
        "The response example violates its schema. Reconcile the two before replay.",
        "Supply explicit JSON or scalar parameter examples.",
        "Provide a JSON example per response, a single JSON schema response or a bodyless status.",
        "Pair distinct request and response examples by matching names.",
        "Use simple scalar path parameters or form query parameters.",
        "Inline the example or use a direct local component reference.",
        "Reduce the number or size of examples in this operation.",
        "Use a supported HTTP method for replay.",
        "Use a self-contained operation without authentication or callbacks.",
      ]).optional(),
    })).min(1).max(100),
  }).optional(),
  summary: z.object({ sourceFiles: count, testFiles: count, browserAssets: count.optional(), passed: count, failed: count,
    unverified: count, blockers: count }),
  requirements: z.array(z.object({
    api: z.array(scenario).min(1).max(32).optional(),
    invariants: invariants.optional(), table: table.optional(), id: requirementId, status, cases: z.array(observation).max(32), journeys: z.array(journey).max(32).optional(),
  })).max(100),
  checks: z.array(z.object({ name: z.enum(["build", "typecheck", "test", "node:test"]), status, evidence: z.string(), suite: suiteSchema.optional() })).max(4),
  issues: z.array(z.object({
    dependency: dependency.optional(),
    priority: z.enum(["review", "blocker"]), file: path, line: count, endLine: line.optional(), rule: z.string(),
    title: z.string(), evidence: z.string(), action: z.string(),
  })).max(200),
  impact: z.object({ changed: z.array(path), dependents: z.array(path), tests: z.array(path) }),
});

type Audit = z.infer<typeof auditReport>;

type Journey = z.infer<typeof journey>;

function targetKinds(j: Journey | undefined) {
  return j?.selectors && [...j.selectors.steps, ...j.selectors.assertions].map(t=>t.by).join();
}

function consistentTransition(j: Journey): boolean {
  const t = j.transition;
  if (!t) return true;
  const s = j.selectors;
  if (!s || t.step > s.steps.length || (s.steps[t.step-1]?.by==="key") !== (t.action==="press") ||
      s.steps.slice(t.step).some(step=>step.by==="key")) return false;
  const started = j.loadMs !== null && j.completedSteps >= t.step-1;
  const complete = j.loadMs !== null && j.completedSteps === s.steps.length;
  if (!complete && t.controlMs !== null) return false;
  const control = t.checks[0]?.withoutAction !== "unverified";
  if (control && t.controlMs === null) return false;
  const seen = new Set<string>();
  let last = 0;
  for (const c of t.checks) {
    if (c.assertion <= last || c.assertion > j.assertions || seen.has(c.reference)) return false;
    seen.add(c.reference);
    last = c.assertion;
    const target = s.assertions[last-1];
    if (!target || (target.by === "id" ? c.reference.startsWith("@") : c.reference !== "@"+last)) return false;
    const mismatch = j.mismatches.includes(c.reference);
    if ((target.problem && !mismatch) || (c.before !== "unverified") !== started ||
        c.after !== (!complete ? "unverified" : mismatch ? "failed" : "passed") ||
        (c.withoutAction !== "unverified") !== control) return false;
  }
  return true;
}

function consistentReload(j: Journey): boolean {
  const checks = j.reloadChecks;
  if (!checks) return true;
  if (!j.selectors) return false;
  const steps = j.selectors.steps;
  const complete = j.loadMs !== null && j.completedSteps === steps.length;
  const sampled = checks[0]?.afterReload !== "unverified";
  const restarted = checks.some(c=>c.afterRestart !== undefined && c.afterRestart !== "unverified");
  if (restarted && !sampled) return false;
  let last = 0;
  for (const c of checks) {
    if (c.step <= last || c.step > steps.length || steps[c.step-1]?.by === "key" ||
        (c.distinctStart !== "unverified") !== complete || (c.beforeReload !== "unverified") !== complete ||
        (c.afterRestart !== undefined && (c.afterRestart !== "unverified") !== restarted) ||
        (c.afterReload !== "unverified") !== sampled || (sampled && !complete)) return false;
    last = c.step;
  }
  return true;
}

export function consistentJourney(j: Journey, live: boolean, steps?: number, requireSamples=false): boolean {
  if (!consistentTransition(j) || !consistentReload(j)) return false;
  const targets = j.selectors;
  const perf = j.performance;
  if (perf && (!targets || !Object.keys(perf.limits).length ||
      (j.loadMs === null) !== (perf.sample === null) ||
      (perf.limits.maxInteractionMs !== undefined && !targets.steps.length))) return false;
  const total = targets?.steps.length ?? steps;
  const stopped = total !== undefined && j.completedSteps < total;
  if (new Set(j.mismatches).size !== j.mismatches.length || j.mismatches.length > j.assertions ||
      (total !== undefined && j.completedSteps > total)) return false;
  const positions = j.mismatches.filter(id => id.startsWith("@"));
  if (positions.some(id => (targets?.assertions[Number(id.slice(1))-1]?.by ?? "id") === "id")) return false;
  if (targets) {
    if (targets.assertions.length !== j.assertions ||
        (!j.transition && !j.reloadChecks && !perf && ![...targets.steps,...targets.assertions].some(t => t.by !== "id" && t.by !== "key")) ||
        targets.steps.some((t,i) => Boolean(t.problem) !== (j.loadMs !== null && i === j.completedSteps)) ||
        targets.assertions.some((t,i) => t.by === "key" || (t.problem && (stopped || j.loadMs === null ||
          (t.by !== "id" && !positions.includes("@"+(i+1))))))) return false;
    const ids = targets.assertions.filter(t=>t.by==="id");
    const idFailures = j.mismatches.length - positions.length;
    if (idFailures > ids.length || ids.filter(t=>t.problem).length > idFailures) return false;
  }
  if (j.loadMs === null) {
    return j.status === "unverified" && !j.completedSteps && !j.mismatches.length &&
      [j.overflowPx,j.pageErrors,j.blockedRequests,j.loadedAssets,j.accessibility,
       j.worstInteractionMs,j.lcpMs,j.layoutShift].every(value => value === null);
  }
  if (!live || !j.loadedAssets?.includes(j.page) || !j.accessibility ||
      j.overflowPx === null || j.pageErrors === null || j.blockedRequests === null ||
      (stopped && j.mismatches.length)) return false;
  const budgets: [number|null,number|undefined][] = perf?.sample ? [
    [perf.sample.scriptMs,perf.limits.maxScriptMs],
    [perf.sample.layoutMs,perf.limits.maxLayoutMs],
    [perf.sample.layoutCount,perf.limits.maxLayoutCount],
    [perf.sample.blockingResources,perf.limits.maxBlockingResources],
    [perf.sample.assetBytes,perf.limits.maxAssetBytes],
    [j.worstInteractionMs,perf.limits.maxInteractionMs],
  ] : [];
  const failed = stopped || j.mismatches.length || j.pageErrors || j.overflowPx ||
    budgets.some(([value,max])=>max!==undefined && value!==null && value>max) ||
    j.reloadChecks?.some(c=>c.distinctStart==="failed" || c.beforeReload==="failed" || c.afterReload==="failed" || c.afterRestart==="failed") ||
    j.transition?.checks.some(c=>c.before==="failed" || c.withoutAction==="failed") ||
    j.accessibility.some(v => v.impact === "serious" || v.impact === "critical") ||
    (j.maxLoadMs !== null && j.loadMs > j.maxLoadMs) ||
    (j.maxLcpMs !== null && j.lcpMs !== null && j.lcpMs > j.maxLcpMs) ||
    (j.maxLayoutShift !== null && j.layoutShift !== null && j.layoutShift > j.maxLayoutShift);
  const incomplete = j.blockedRequests || budgets.some(([value,max])=>max!==undefined && value===null) ||
    j.reloadChecks?.some(c=>c.afterReload==="unverified" || c.afterRestart==="unverified") ||
    j.transition?.checks.some(c=>c.withoutAction==="unverified") || (j.maxLcpMs !== null && j.lcpMs === null) ||
    (j.maxLayoutShift !== null && j.layoutShift === null);
  if (requireSamples && (incomplete || j.transition?.checks.some(c=>c.before==="unverified" || c.after==="unverified"))) return false;
  return j.status === (failed ? "failed" : incomplete ? "unverified" : "passed");
}

function consistentChecklist(report: Audit): boolean {
  if (!report.checklist) return true;
  const byId = new Map(report.requirements.map(r => [r.id, r]));
  if (report.contract !== "external") return false;
  const requested = new Set<string>();
  let last = 0;
  for (const e of report.checklist.entries) {
    const r = byId.get(e.requirementId);
    if (!r || e.line <= last || e.exampleLines.length > r.cases.length) return false;
    byId.delete(e.requirementId);
    if (e.requestedId) {
      if (requested.has(e.requestedId) || e.kind === "ambiguous" ||
          (e.kind === "changed") !== (e.requestedId !== e.requirementId)) return false;
      requested.add(e.requestedId);
    } else if (e.kind === "changed") return false;
    const journeys = r.journeys ?? [];
    const appended = e.scenarios?.reduce((n,s) => n+s.viewports.length, 0) ?? 0;
    let offset = journeys.length - appended;
    if (offset < 0 || (e.kind !== "linked" &&
        (offset || e.exampleLines.length !== r.cases.length || r.api?.length))) return false;
    last = e.line;
    for (const n of e.exampleLines) {
      if (n <= last) return false;
      last = n;
    }
    for (const s of e.scenarios ?? []) {
      if (report.runtime !== "node" || s.firstJourney !== offset+1 || s.line <= last ||
          (s.viewports.length === 2 && s.viewports.join() !== "desktop,mobile")) return false;
      last = s.line;
      for (const {line} of [...s.steps, ...s.assertions]) {
        if (line <= last) return false;
        last = line;
      }
      const ids = new Set(s.assertions.map(a => a.id));
      if (ids.size !== s.assertions.length) return false;
      if (s.steps.some(step=>(step.verifyOnReload && step.verifyOnRestart) ||
          ((step.verifyOnReload || step.verifyOnRestart) && step.action!=="fill"))) return false;
      const reload=s.steps.flatMap((step,i)=>step.verifyOnReload || step.verifyOnRestart ? [i+1] : []);
      const changes=s.assertions.flatMap((a,i)=>a.change?[{assertion:i+1,reference:a.id}]:[]);
      let trigger=s.steps.length;
      while(trigger && s.steps[trigger-1]?.action==="waitFor") trigger--;
      const page = journeys[offset]?.page;
      const kinds = targetKinds(journeys[offset]);
      for (const view of s.viewports) {
        const j = journeys[offset++];
        if (!j || j.page !== page || j.viewport !== view || j.assertions !== ids.size ||
            targetKinds(j) !== kinds || j.mismatches.some(id => !ids.has(id)) ||
            j.maxLoadMs !== null || j.maxLcpMs !== null || j.maxLayoutShift !== null || j.performance ||
            !consistentJourney(j,Boolean(report.image),s.steps.length)) return false;
        if ((j.reloadChecks?.length ?? 0)!==reload.length ||
            j.reloadChecks?.some((c,i)=>c.step!==reload[i] ||
              (c.afterRestart !== undefined)!==Boolean(s.steps[c.step-1]?.verifyOnRestart))) return false;
        const t=j.transition;
        if ((t?.checks.length ?? 0)!==changes.length || (t && (
            t.step!==trigger || t.action!==s.steps[trigger-1]?.action ||
            t.checks.some((c,i)=>c.assertion!==changes[i]?.assertion || c.reference!==changes[i]?.reference)))) return false;
        if (j.selectors && (j.selectors.steps.length !== s.steps.length ||
            j.selectors.steps.some((t,i)=>(t.by==="key") !== (s.steps[i]?.action==="press")))) return false;
        if (s.assertions.some((a,i) => {
          const by = j.selectors?.assertions[i]?.by ?? "id";
          return by === "id" ? a.id.startsWith("@") : a.id !== "@"+(i+1);
        })) return false;
      }
    }
  }
  return true;
}

function consistentExamples(report: Audit): boolean {
  if (!report.examples) return true;
  const { entries } = report.examples;
  const ids = new Set(report.requirements.map(r => r.id));
  const links = new Set(report.checklist?.entries.map(e => e.requirementId));
  if (report.contract !== "external" || ids.size !== report.requirements.length) return false;
  const tail = report.requirements.slice(-entries.length);
  let last = 0;
  return entries.every((e, i) => {
    const r = tail[i];
    const start = e.promiseLine ?? e.line;
    const id = (e.promiseLine === undefined ? "DOC-L" : "PROMISE-L") + start;
    if (!r || r.table || r.invariants || r.id !== e.requirementId || r.id !== id || links.has(r.id) ||
        start <= last || e.line < start || r.journeys?.length || r.api?.length || e.exampleLines.length !== r.cases.length ||
        r.cases.some(c => c.inputCheck || c.scaling || c.maxMedianMs !== null)) return false;
    last = e.line;
    if (e.promiseLine === e.line) {
      return !r.cases.length && r.status === "unverified" && e.unsupportedLine === undefined;
    }
    if (e.unsupportedLine !== undefined) {
      if (e.unsupportedLine < last || r.cases.length || r.status !== "unverified") return false;
      last = e.unsupportedLine;
      return true;
    }
    if (!r.cases.length) return false;
    for (const n of e.exampleLines) {
      if (n <= last) return false;
      last = n;
    }
    return true;
  });
}

// Reconstruct Cartesian order without receiving any inputs or expected answers.
function consistentTable(r: Audit["requirements"][number], trailingCases: number): boolean {
  const t = r.table;
  if (!t) return true;
  const offset = t.firstCase - 1;
  if (offset + t.cells.length + trailingCases !== r.cases.length ||
      t.shape.reduce((n,size) => n * size, 1) !== t.cells.length) return false;
  const first = r.cases[offset]!;
  const rows = new Set<number>();
  for (const [i,cell] of t.cells.entries()) {
    const c = r.cases[offset+i]!;
    if (cell.row > t.rowCount || cell.positions.length !== t.shape.length ||
        c.module !== first.module || c.export !== first.export || c.errorCheck || c.inputCheck || c.scaling || c.maxMedianMs !== null) return false;
    rows.add(cell.row);
    let next = i;
    for (let j = t.shape.length - 1; j >= 0; j--) {
      const size = t.shape[j]!;
      if (cell.positions[j] !== next % size + 1) return false;
      next = Math.floor(next / size);
    }
  }
  return rows.size === t.rowCount;
}

export function tableOutcomes(report: Audit): Map<string,string> {
  const outcomes = new Map<string,string>();
  for (const r of report.requirements) {
    const t = r.table;
    if (t) t.cells.forEach((_,i) => {
      const n = t.firstCase + i;
      outcomes.set(r.id + " case " + n, r.cases[n-1]!.status);
    });
  }
  return outcomes;
}

function consistentError(report: Audit, c: Audit["requirements"][number]["cases"][number]): boolean {
  const {expected,observed} = c.errorCheck!;
  const supported = (name:string) => name === "TypeError" ||
    (report.runtime === "node" ? name === "RangeError" : ["ValueError","KeyError","IndexError"].includes(name));
  if (!supported(expected) || c.maxMedianMs !== null || c.scaling) return false;
  if (observed === null) {
    return c.samples === 0 && c.medianMs === null &&
      (c.status === "unverified" || (!!report.image && c.status === "failed"));
  }
  return !!report.image && c.samples === 1 && c.medianMs !== null && c.medianMs >= 0 && c.medianMs <= 10000 &&
    (supported(observed) || observed === "other" || observed === "returned") &&
    c.status === (observed === expected && c.inputCheck?.status !== "failed" ? "passed" : "failed");
}

// Imported requirements are appended in path and method order. Every example
// runs in a fresh scenario. An operation with a gap cannot carry observations.
export function consistentOpenApi(report: Audit, handler?: string): boolean {
  if (!report.openapi) return handler === undefined;
  const entries = report.openapi.entries;
  if (entries.length > report.requirements.length) return false;
  const claims = report.requirements.slice(-entries.length);
  let path = 0, method = "";
  for (const [i,e] of entries.entries()) {
    const r = claims[i]!;
    if (e.pathIndex < path || e.pathIndex > path+1 || (e.pathIndex===path && method>=e.method) ||
        e.requirementId !== "OAS-"+e.pathIndex+"-"+e.method || r.id !== e.requirementId ||
        r.cases.length || r.table || r.invariants || r.journeys?.length ||
        (r.api?.filter(s=>s.steps[0]?.schemaCheck).length ?? 0) !== (e.schemaChecks ?? 0) ||
        (r.api?.length ?? 0) !== e.examples || !!e.gap !== !e.examples ||
        (e.gap && r.status !== "unverified")) return false;
    for (const s of r.api ?? []) {
      handler ??= s.module+":"+s.export;
      if (s.module+":"+s.export !== handler || s.steps.length !== 1 || s.steps[0]!.method !== e.method) return false;
    }
    path = e.pathIndex;
    method = e.method;
  }
  return true;
}

export function consistentChecks(report: z.infer<typeof auditReport>): boolean {
  if (new Set(report.requirements.map(r => r.id)).size !== report.requirements.length ||
      !consistentChecklist(report) || !consistentExamples(report) || !consistentOpenApi(report)) return false;
  const counts = { passed: 0, failed: 0, unverified: 0 };
  let slots = 0;
  for (const r of report.requirements) {
    const checklistSlots = report.checklist?.entries.find(e => e.requirementId === r.id)?.exampleLines.length ?? 0;
    const end = r.cases.length - checklistSlots;
    const explicit = (r.table?.firstCase ?? r.invariants?.[0]?.firstCase ?? end+1) - 1;
    const generated = r.invariants?.reduce((total,g)=>total+g.orders.length,0) ?? 0;
    if (!consistentTable(r, checklistSlots+generated) ||
        (r.invariants && !consistentInvariants(r.invariants,r.cases,end,explicit)) ||
        ((r.table || r.invariants) && !report.image && r.cases.some(c => c.status !== "unverified" || c.samples !== 0 || c.medianMs !== null))) return false;
    if (r.journeys?.some(j => j.selectors || j.transition || j.reloadChecks || j.performance ? !consistentJourney(j,Boolean(report.image))
        : j.mismatches.some(id => id.startsWith("@")))) return false;
    slots += r.cases.length + (r.journeys?.reduce((n,j)=>n+(j.transition?2:1),0) ?? 0);
    for (const api of r.api ?? []) {
      slots += api.steps.length;
      if (!consistentScenario(api, !!report.image)) return false;
    }
    if (slots > 32) return false;
    const outcomes = [...r.cases, ...(r.journeys ?? []), ...(r.api ?? [])].map(c => c.status);
    const status = outcomes.includes("failed") ? "failed" :
      (!outcomes.length || outcomes.includes("unverified")) ? "unverified" : "passed";
    if (status !== r.status) return false;
    counts[status]++;
    for (const [i,c] of r.cases.entries()) {
      if (c.errorCheck && (i >= explicit || !consistentError(report,c))) return false;
      if (c.inputCheck) {
        const {status, changedArgs} = c.inputCheck;
        if (changedArgs.some((v,i)=> i && v<=changedArgs[i-1]!) ||
            (c.samples === 0 ? status !== "unverified" || changedArgs.length || c.medianMs !== null || c.status === "passed"
              : !report.image || c.samples !== (c.maxMedianMs === null ? 1 : 5) || c.medianMs === null || c.medianMs < 0 ||
                status !== (changedArgs.length ? "failed" : "passed")) ||
            (status === "failed" && (c.status !== "failed" || c.scaling))) return false;
      } else if (c.scaling?.mutatedSizes) return false;
      if (c.status === "passed" && (!report.image || c.samples !== (c.maxMedianMs === null ? 1 : 5) ||
          c.medianMs === null || c.medianMs < 0 || (c.maxMedianMs !== null && c.medianMs > c.maxMedianMs))) return false;
      if (c.scaling && (!report.image || !c.samples || c.status !== c.scaling.status ||
          (c.status !== "passed" && (r.status === "passed" || report.verdict === "passed")) ||
          !consistentMeasurement(c.scaling))) return false;
    }
  }
  if (counts.passed !== report.summary.passed || counts.failed !== report.summary.failed ||
      counts.unverified !== report.summary.unverified) return false;
  const verdict = counts.failed || report.summary.blockers || report.checks.some(c => c.status === "failed")
    ? "failed" : (!report.requirements.length || counts.unverified || report.checks.some(c => c.status === "unverified"))
    ? "incomplete" : "passed";
  if (report.verdict !== verdict) return false;
  const node = report.runtime === "node";
  if (new Set(report.checks.map(c=>c.name)).size !== report.checks.length) return false;
  return report.checks.every(check => {
    const s = check.suite;
    if (node && check.name !== "node:test") return !s;
    if (!node && check.name !== "test") return false;
    if (!s) return check.status === "unverified";
    if (!report.image || (s.framework === "node:test") !== node ||
        node !== (s.minTests !== undefined) || s.collected > (node ? 10000 : 1000000)) return false;
    const expected = s.failed ? "failed" : s.skipped || s.collected < (s.minTests ?? 1) ? "unverified" : "passed";
    return s.collected === s.passed + s.failed + s.skipped && check.status === expected;
  });
}

export function apiOutcomes(report: Audit): Map<string, string> {
  const outcomes = new Map<string, string>();
  for (const r of report.requirements) {
    r.api?.forEach((scenario, i) => scenario.steps.forEach((step, j) => {
      outcomes.set(r.id + " api " + (i + 1) + " step " + (j + 1), step.status);
    }));
  }
  return outcomes;
}

// Rebuild the groups from the projected issues. A shared location is a triage hint only.
export function consistentReviews(report: Audit, reports: number, github: boolean, integrity?: string, suggestions = false): boolean {
  const inputs = report.reviewInputs;
  if (report.summary.blockers !== report.issues.filter(i=>i.priority==="blocker").length) return false;
  if ((inputs?.suggestions !== undefined) !== suggestions) return false;
  const seen=new Set<string>();
  for (const edit of inputs?.suggestions ?? []) {
    if (!github || seen.has(edit.commentId) || edit.endLine < edit.line ||
        BigInt(edit.commentId)>18446744073709551615n) return false;
    seen.add(edit.commentId);
    const name={coderabbit:"CodeRabbit",greptile:"Greptile",other:"GitHub"}[edit.source];
    const location=edit.endLine===edit.line?"line "+edit.line:"lines "+edit.line+"–"+edit.endLine;
    const evidence=name+" comment #"+edit.commentId+" on "+location+".";
    if (report.issues.filter(i=>i.rule==="github."+edit.source && i.file===edit.file &&
        i.line===edit.line && i.endLine===edit.endLine && i.evidence===evidence).length!==1) return false;
  }
  const proof=inputs?.sarifIntegrity;
  if (proof?.scope !== integrity) return false;
  if (proof && (!reports || proof.runs < reports || proof.webFiles > proof.files ||
      proof.webFiles > report.summary.sourceFiles + report.summary.testFiles ||
      (proof.scope === "web" && !proof.webFiles))) return false;
  if (!inputs) return !reports && !github && !report.issues.some(i=>/^(sarif|github)\./.test(i.rule));
  if ((!reports && !github) || inputs.sarifReports !== reports || !!inputs.revision !== github) return false;
  let comments=0, locations=0;
  const sarifFiles = new Set<string>();
  const lines=new Map<string, {sources:Set<string>, indices:number[], imported:boolean}>();
  for (const [i,issue] of report.issues.entries()) {
    const [tool, label]=issue.rule.split(".");
    const imported=tool==="sarif" || tool==="github";
    if (!imported && !["alchemi","semgrep","gitleaks","osv","typescript"].includes(tool!)) continue;
    if (imported && (!label || !issue.line || (issue.endLine !== undefined && issue.endLine < issue.line))) return false;
    if (tool==="github") {
      if (!github || issue.priority!=="review" || !/^github\.(coderabbit|greptile|other)$/.test(issue.rule)) return false;
      comments++;
    }
    if (tool==="sarif") {
      if (!reports || !/^sarif\.[a-zA-Z0-9_%\-]+\.[a-zA-Z0-9._/:@%\-]+$/.test(issue.rule)) return false;
      sarifFiles.add(issue.file);
      locations++;
    }
    const key=JSON.stringify([issue.file,issue.line]);
    const group=lines.get(key) ?? {sources:new Set<string>(),indices:[] as number[],imported:false};
    group.sources.add((imported?label:tool)!.toLowerCase());
    group.indices.push(i);
    group.imported ||= imported;
    lines.set(key,group);
  }
  const groups=[...lines.values()].filter(g=>g.imported && g.sources.size>1).map(g=>g.indices);
  if (proof) {
    const web=[...sarifFiles].filter(file=>/\.(?:[cm]?[jt]s|[jt]sx)$/.test(file)).length;
    if (web>proof.webFiles || sarifFiles.size-web>proof.files-proof.webFiles) return false;
  }
  return comments===inputs.comments && locations===inputs.sarifFindings &&
    JSON.stringify(groups)===JSON.stringify(inputs.overlaps);
}
