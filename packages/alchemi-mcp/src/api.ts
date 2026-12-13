import { z } from "zod";

const status = z.enum(["passed", "failed", "unverified"]);
const code = z.number().int().min(200).max(599);
const ordinal = z.number().int().min(1).max(64);
const schemaCheck = z.strictObject({
  status, exact: z.boolean(),
  violation: z.strictObject({
    rule: z.enum(["type","const","enum","minimum","maximum","exclusiveMinimum","exclusiveMaximum",
      "minLength","maxLength","minItems","maxItems","minProperties","maxProperties",
      "additionalProperties","required","invalidJson"]),
    at: z.array(z.union([
      z.strictObject({property:ordinal}), z.strictObject({required:ordinal}),
      z.strictObject({item:ordinal.max(16384)}),
    ])).max(13),
  }).optional(),
});
const step = z.strictObject({
  schemaCheck: schemaCheck.optional(),
  method: z.enum(["GET", "POST", "PUT", "PATCH", "DELETE"]), status, expectedStatus: code,
  expectsJson: z.boolean(), actualStatus: code.nullable(), elapsedMs: z.number().int().min(0).max(6000).nullable(),
  mismatches: z.array(z.enum(["status", "contentType", "json", "empty", "schema"])).max(4),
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
    const check = step.schemaCheck;
    const mismatch = mismatches.includes("schema");
    if (mismatch !== !!check?.violation) return false;
    if (check) {
      if (!expectsJson || check.status !== (unavailable ? "unverified" : mismatch ? "failed" : "passed") ||
          (!check.exact && mismatches.includes("json"))) return false;
      if (check.violation) {
        const {at,rule} = check.violation;
        const required = at.findIndex(p=>"required" in p);
        if ((rule==="required") !== (required>=0) || (required>=0 && required!==at.length-1) ||
            at.length > (required>=0 ? 13 : 12) ||
            (rule==="invalidJson" && (at.length || (check.exact && !mismatches.includes("json"))))) return false;
      }
    }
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
