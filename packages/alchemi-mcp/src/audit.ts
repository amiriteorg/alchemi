import { consistentMeasurement, measurement } from "./scaling.js";
import { z } from "zod";

// Project only explicitly supported fields. Leave free-form README/claim text,
// arguments, source trees and raw subprocess output on the local machine.
const count = z.number().int().nonnegative();
const path = z.string().min(1).max(4096);
const status = z.enum(["passed", "failed", "unverified"]);
const suite = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/), framework: z.enum(["unittest", "pytest"]),
  collected: count, passed: count, failed: count, skipped: count,
});
export type Suite = z.infer<typeof suite>;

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

export const auditReport = z.object({
  version: z.literal(1),
  snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  verdict: z.enum(["passed", "failed", "incomplete"]),
  runtime: z.enum(["node", "python"]),
  image: z.string().regex(/^sha256:[a-f0-9]{64}$/).nullable(),
  contract: z.enum(["draft", "repository", "external"]),
  summary: z.object({ sourceFiles: count, testFiles: count, browserAssets: count.optional(), passed: count, failed: count,
    unverified: count, blockers: count }),
  requirements: z.array(z.object({
    id: z.string(), status, cases: z.array(observation).max(32), journeys: z.array(journey).max(32).optional(),
  })).max(100),
  checks: z.array(z.object({ name: z.enum(["build", "typecheck", "test"]), status, evidence: z.string(), suite: suite.optional() })).max(3),
  issues: z.array(z.object({
    priority: z.enum(["review", "blocker"]), file: path, line: count, rule: z.string(),
    title: z.string(), evidence: z.string(), action: z.string(),
  })).max(200),
  impact: z.object({ changed: z.array(path), dependents: z.array(path), tests: z.array(path) }),
});

export function consistentChecks(report: z.infer<typeof auditReport>): boolean {
  for (const r of report.requirements) {
    for (const c of r.cases) {
      if (c.scaling && (!report.image || !c.samples || c.status !== c.scaling.status ||
          (c.status !== "passed" && (r.status === "passed" || report.verdict === "passed")) ||
          !consistentMeasurement(c.scaling))) return false;
    }
  }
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
