import { consistentScenario, scenario } from "./api.js";
import { consistentMeasurement, measurement } from "./scaling.js";
import { z } from "zod";

// Project only explicitly supported fields. Leave free-form README/claim text,
// arguments, source trees and raw subprocess output on the local machine.
const count = z.number().int().nonnegative();
const path = z.string().min(1).max(4096);
const status = z.enum(["passed", "failed", "unverified"]);
export const suiteSchema = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/), framework: z.enum(["unittest", "pytest"]),
  collected: count, passed: count, failed: count, skipped: count,
});
export type Suite = z.infer<typeof suiteSchema>;

const observation = z.object({
  module: path, export: z.string(), status, evidence: z.string(), samples: count,
  scaling: measurement.optional(),
  medianMs: z.number().nullable(), maxMedianMs: z.number().nullable(),
});

const journey = z.object({
  page: path, viewport: z.enum(["mobile", "desktop"]), status, evidence: z.string(),
  completedSteps: count, assertions: count, mismatches: z.array(z.string()).max(8),
  loadMs: count.nullable(), maxLoadMs: count.nullable(), overflowPx: count.nullable(),
  lcpMs: count.nullable(), maxLcpMs: count.nullable(), worstInteractionMs: count.nullable(),
  layoutShift: z.number().nonnegative().nullable(), maxLayoutShift: z.number().nonnegative().nullable(),
  pageErrors: count.nullable(), blockedRequests: count.nullable(),
  loadedAssets: z.array(path).max(1000).nullable(), changedAssets: z.array(path).max(1000).optional(),
  accessibility: z.array(z.object({
    rule: z.string(), impact: z.enum(["minor", "moderate", "serious", "critical"]), nodes: count,
  })).max(256).nullable(),
});

const requirementId = z.string().regex(/^[A-Za-z0-9._-]{1,64}$/);
const line = z.number().int().positive();
const checklist = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/),
  entries: z.array(z.strictObject({
    requirementId, requestedId: requirementId.nullable(), line, exampleLines: z.array(line).max(32),
    kind: z.enum(["added", "linked", "changed", "ambiguous"]),
  })).min(1).max(100),
});

const examples = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/),
  entries: z.array(z.strictObject({
    requirementId, line, exampleLines: z.array(line).max(32), unsupportedLine: line.optional(),
  })).min(1).max(100),
});

export const auditReport = z.object({
  version: z.literal(1),
  snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  verdict: z.enum(["passed", "failed", "incomplete"]),
  runtime: z.enum(["node", "python"]),
  image: z.string().regex(/^sha256:[a-f0-9]{64}$/).nullable(),
  contract: z.enum(["draft", "repository", "external"]),
  reviewInputs: z.strictObject({
    id: z.string().regex(/^[a-f0-9]{64}$/),
    revision: z.string().regex(/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/).nullable(),
    sarifReports: count.max(8), sarifFindings: count.max(200), comments: count.max(200),
    overlaps: z.array(z.array(count.max(199)).min(2).max(200)).max(100),
  }).optional(),
  checklist: checklist.optional(),
  examples: examples.optional(),
  summary: z.object({ sourceFiles: count, testFiles: count, browserAssets: count.optional(), passed: count, failed: count,
    unverified: count, blockers: count }),
  requirements: z.array(z.object({
    api: z.array(scenario).min(1).max(32).optional(),
    id: z.string(), status, cases: z.array(observation).max(32), journeys: z.array(journey).max(32).optional(),
  })).max(100),
  checks: z.array(z.object({ name: z.enum(["build", "typecheck", "test"]), status, evidence: z.string(), suite: suiteSchema.optional() })).max(3),
  issues: z.array(z.object({
    priority: z.enum(["review", "blocker"]), file: path, line: count, rule: z.string(),
    title: z.string(), evidence: z.string(), action: z.string(),
  })).max(200),
  impact: z.object({ changed: z.array(path), dependents: z.array(path), tests: z.array(path) }),
});

type Audit = z.infer<typeof auditReport>;

function consistentChecklist(report: Audit): boolean {
  if (!report.checklist) return true;
  const byId = new Map(report.requirements.map(r => [r.id, r]));
  if (report.contract !== "external" || byId.size !== report.requirements.length) return false;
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
    if (e.kind !== "linked" && (e.exampleLines.length !== r.cases.length || r.journeys?.length || r.api?.length)) return false;
    last = e.line;
    for (const n of e.exampleLines) {
      if (n <= last) return false;
      last = n;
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
    if (!r || r.id !== e.requirementId || r.id !== "DOC-L" + e.line || links.has(r.id) ||
        e.line <= last || r.journeys?.length || r.api?.length || e.exampleLines.length !== r.cases.length ||
        r.cases.some(c => c.scaling || c.maxMedianMs !== null)) return false;
    last = e.line;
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

export function consistentChecks(report: z.infer<typeof auditReport>): boolean {
  if (!consistentChecklist(report) || !consistentExamples(report)) return false;
  const counts = { passed: 0, failed: 0, unverified: 0 };
  let slots = 0;
  for (const r of report.requirements) {
    slots += r.cases.length + (r.journeys?.length ?? 0);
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
    for (const c of r.cases) {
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
  if (report.runtime === "node") return report.checks.every(c => !c.suite);
  if (!report.checks.length) return true;
  const [check] = report.checks;
  if (report.checks.length !== 1 || check?.name !== "test") return false;
  const s = check.suite;
  if (!s) return check.status === "unverified" && report.verdict !== "passed";
  const expected = s.failed ? "failed" : s.skipped || !s.collected ? "unverified" : "passed";
  return s.collected === s.passed + s.failed + s.skipped && check.status === expected &&
    (report.verdict !== "passed" || expected === "passed");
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
export function consistentReviews(report: Audit, reports: number, github: boolean): boolean {
  const inputs = report.reviewInputs;
  if (report.summary.blockers !== report.issues.filter(i=>i.priority==="blocker").length) return false;
  if (!inputs) return !reports && !github && !report.issues.some(i=>/^(sarif|github)\./.test(i.rule));
  if ((!reports && !github) || inputs.sarifReports !== reports || !!inputs.revision !== github) return false;
  let comments=0, locations=0;
  const lines=new Map<string, {sources:Set<string>, indices:number[], imported:boolean}>();
  for (const [i,issue] of report.issues.entries()) {
    const [tool, label]=issue.rule.split(".");
    const imported=tool==="sarif" || tool==="github";
    if (!imported && !["alchemi","semgrep","gitleaks","osv","typescript"].includes(tool!)) continue;
    if (imported && (!label || !issue.line)) return false;
    if (tool==="github") {
      if (!github || issue.priority!=="review" || !/^github\.(coderabbit|greptile|other)$/.test(issue.rule)) return false;
      comments++;
    }
    if (tool==="sarif") {
      if (!reports || !/^sarif\.[a-zA-Z0-9_%\-]+\.[a-zA-Z0-9._/:@%\-]+$/.test(issue.rule)) return false;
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
  return comments===inputs.comments && locations===inputs.sarifFindings &&
    JSON.stringify(groups)===JSON.stringify(inputs.overlaps);
}
