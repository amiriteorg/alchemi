import { z } from "zod";

// Project only explicitly supported fields. Leave free-form README/claim text,
// arguments, source trees and raw subprocess output on the local machine.
const count = z.number().int().nonnegative();
const path = z.string().min(1).max(4096);
const status = z.enum(["passed", "failed", "unverified"]);
const observation = z.object({
  module: path, export: z.string(), status, evidence: z.string(), samples: count,
  medianMs: z.number().nullable(), maxMedianMs: z.number().nullable(),
});

export const auditReport = z.object({
  version: z.literal(1),
  snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  verdict: z.enum(["passed", "failed", "incomplete"]),
  runtime: z.enum(["node", "python"]),
  image: z.string().regex(/^sha256:[a-f0-9]{64}$/).nullable(),
  contract: z.enum(["draft", "repository", "external"]),
  summary: z.object({ sourceFiles: count, testFiles: count, passed: count, failed: count,
    unverified: count, blockers: count }),
  requirements: z.array(z.object({
    id: z.string(), status, cases: z.array(observation).max(32),
  })).max(100),
  checks: z.array(z.object({ name: z.enum(["build", "typecheck", "test"]), status, evidence: z.string() })).max(3),
  issues: z.array(z.object({
    priority: z.enum(["review", "blocker"]), file: path, line: count, rule: z.string(),
    title: z.string(), evidence: z.string(), action: z.string(),
  })).max(200),
  impact: z.object({ changed: z.array(path), dependents: z.array(path), tests: z.array(path) }),
});
