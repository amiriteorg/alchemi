import { z } from "zod";

const status = z.enum(["passed", "failed", "unverified"]);
const code = z.number().int().min(200).max(599);
const step = z.strictObject({
  method: z.enum(["GET", "POST", "PUT", "PATCH", "DELETE"]), status, expectedStatus: code,
  expectsJson: z.boolean(), actualStatus: code.nullable(), elapsedMs: z.number().int().min(0).max(6000).nullable(),
  mismatches: z.array(z.enum(["status", "contentType", "json", "empty"])).max(3),
});
export const scenario = z.strictObject({
  module: z.string().min(1).max(4096), export: z.string().min(1).max(128), status,
  evidence: z.string(), steps: z.array(step).min(1).max(8),
});

export function consistentScenario(s: z.infer<typeof scenario>, executed: boolean): boolean {
  const unavailable = s.status === "unverified";
  if (!unavailable && !executed) return false;
  for (const step of s.steps) {
    const { expectedStatus, expectsJson, actualStatus, elapsedMs, mismatches } = step;
    if (expectsJson && [204, 205, 304].includes(expectedStatus)) return false;
    if (unavailable) {
      if (step.status !== "unverified" || actualStatus !== null || elapsedMs !== null || mismatches.length) return false;
      continue;
    }
    if (actualStatus === null || elapsedMs === null ||
        mismatches.includes("status") !== (actualStatus !== expectedStatus) ||
        new Set(mismatches).size !== mismatches.length ||
        (expectsJson ? mismatches.includes("empty") : mismatches.some(m => m === "contentType" || m === "json")) ||
        step.status !== (mismatches.length ? "failed" : "passed")) return false;
  }
  return (s.status === "failed") === s.steps.some(step => step.status === "failed");
}
