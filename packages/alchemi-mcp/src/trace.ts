import { z } from "zod";

export const path = z.string().min(1).max(4096).refine(value =>
  Buffer.byteLength(value) <= 4096 && !/[\\:\p{Cc}]/u.test(value) &&
  value.split("/").every(part => part !== "" && part !== "." && part !== ".."));

export const traceInput = z.strictObject({ focus: path, test: path.optional(), embeddedPython: z.boolean().optional() });
const step = z.strictObject({
  file: path, line: z.number().int().positive(), target: path,
  kind: z.enum(["import","workspaceImport","fileLoad","rustDependency","swiftCall"]),
});
const line = z.number().int().positive();
const embedded = z.strictObject({
  total:z.number().int().nonnegative().max(500_000), truncated:z.boolean(),
  sites:z.array(z.strictObject({test:path,callLine:line,launchLine:line,importLine:line})).max(50),
});
export const traceReport = z.strictObject({
  version: z.literal(1), snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  embeddedPython: embedded.optional(),
  focus: path, behavior: z.literal("unverified"),
  total: z.number().int().nonnegative().max(20_000), truncated: z.boolean(),
  tests: z.array(z.strictObject({ test: path, steps: z.array(step).min(1).max(256) })).max(50),
});

function connects(test: string, steps: z.infer<typeof step>[], focus: string) {
  let current = test;
  const visited = new Set([test]);
  for (const edge of steps) {
    if (edge.file !== current || visited.has(edge.target)) return false;
    current = edge.target;
    visited.add(current);
  }
  return current === focus;
}

export function consistentTrace(report: z.infer<typeof traceReport>, input: z.infer<typeof traceInput>) {
  if (report.focus !== input.focus || report.tests.length !== Math.min(report.total, 50) ||
      report.truncated !== (report.total > 50) || (input.test && report.total > 1)) return false;
  const hints = report.embeddedPython;
  if (Boolean(hints) !== Boolean(input.embeddedPython)) return false;
  if (hints) {
    if (!input.focus.endsWith(".py") || (input.test && !input.test.endsWith(".py")) ||
        hints.sites.length !== Math.min(hints.total, 50) || hints.truncated !== (hints.total > 50)) return false;
    let previous: typeof hints.sites[number] | undefined;
    for (const site of hints.sites) {
      if (site.test === input.focus || !site.test.endsWith(".py") || (input.test && site.test !== input.test) ||
          site.importLine <= site.callLine) return false;
      if (previous && (Buffer.compare(Buffer.from(previous.test),Buffer.from(site.test)) ||
          previous.callLine - site.callLine || previous.launchLine - site.launchLine ||
          previous.importLine - site.importLine) >= 0) return false;
      previous = site;
    }
  }
  const seen = new Set<string>();
  let distance = 0;
  for (const {test, steps} of report.tests) {
    if (seen.has(test) || (input.test && input.test !== test) || steps.length < distance) return false;
    seen.add(test);
    distance = steps.length;
    if (!connects(test, steps, report.focus)) return false;
  }
  return true;
}

export const planInput = z.strictObject({
  paths: z.array(path).min(1).max(256).refine(paths =>
    new Set(paths).size === paths.length &&
    paths.reduce((n, file) => n + Buffer.byteLength(file), 0) <= 65536),
});
export const planReport = z.strictObject({
  version: z.literal(1), snapshotId: z.string().regex(/^[a-f0-9]{64}$/),
  behavior: z.literal("unverified"), unlinked: z.array(path).max(256),
  tests: z.array(z.strictObject({
    test: path, requested: z.boolean(),
    paths: z.array(z.strictObject({
      focus: path, steps: z.array(step).min(1).max(256),
    })).max(256),
  })).max(256),
});

export function consistentPlan(report: z.infer<typeof planReport>, input: z.infer<typeof planInput>) {
  const requested = new Set(input.paths);
  const remaining = new Set(requested);
  const seen = new Set<string>();
  let count = requested.size;
  for (const {test, paths, requested: included} of report.tests) {
    if (seen.has(test) || included !== requested.has(test) || paths.length > count) return false;
    if (included ? !remaining.delete(test) : !paths.length) return false;
    seen.add(test);
    count = paths.length;
    for (const {focus, steps} of paths) {
      if (!remaining.delete(focus) || !connects(test, steps, focus)) return false;
    }
  }
  return report.unlinked.every(file => remaining.delete(file)) && remaining.size === 0;
}
