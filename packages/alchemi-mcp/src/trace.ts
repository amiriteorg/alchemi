import { z } from "zod";

const path = z.string().min(1).max(4096).refine(value =>
  Buffer.byteLength(value) <= 4096 && !/[\\:\p{Cc}]/u.test(value) &&
  value.split("/").every(part => part !== "" && part !== "." && part !== ".."));

export const traceInput = z.strictObject({ focus: path, test: path.optional() });
const step = z.strictObject({
  file: path, line: z.number().int().positive(), target: path,
  kind: z.enum(["import","workspaceImport","fileLoad","rustDependency","swiftCall"]),
});
export const traceReport = z.strictObject({
  version: z.literal(1), snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  focus: path, behavior: z.literal("unverified"),
  total: z.number().int().nonnegative().max(20_000), truncated: z.boolean(),
  tests: z.array(z.strictObject({ test: path, steps: z.array(step).min(1).max(256) })).max(50),
});

export function consistentTrace(report: z.infer<typeof traceReport>, input: z.infer<typeof traceInput>) {
  if (report.focus !== input.focus || report.tests.length !== Math.min(report.total, 50) ||
      report.truncated !== (report.total > 50) || (input.test && report.total > 1)) return false;
  const seen = new Set<string>();
  let distance = 0;
  for (const {test, steps} of report.tests) {
    if (seen.has(test) || (input.test && input.test !== test) || steps.length < distance) return false;
    seen.add(test);
    distance = steps.length;
    let current = test;
    const visited = new Set([test]);
    for (const edge of steps) {
      if (edge.file !== current || visited.has(edge.target)) return false;
      current = edge.target;
      visited.add(current);
    }
    if (current !== report.focus) return false;
  }
  return true;
}
