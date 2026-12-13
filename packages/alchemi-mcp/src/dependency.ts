import { z } from "zod";
import type { auditReport } from "./audit.js";

const count = z.number().int().nonnegative();
const paths = count.max(10_000);
const name = z.string().max(214).regex(/^(?:@[a-z0-9_][a-z0-9_.-]*\/)?[a-z0-9_][a-z0-9_.-]*$/i);
const version = z.string().max(128).regex(/^\d+\.\d+\.\d+(?:-[a-z0-9-]+(?:\.[a-z0-9-]+)*)?(?:\+[a-z0-9-]+(?:\.[a-z0-9-]+)*)?$/i);

export const dependency = z.strictObject({
  package: name, version, severity: z.enum(["low","medium","high","critical"]),
  paths: paths.min(1), via: z.array(z.string().max(343)).min(1).max(10_000),
  fixedIn: z.array(version).max(16),
});

export const snykInputs = z.strictObject({
  id: z.string().regex(/^[a-f0-9]{64}$/), scope: z.enum(["listed","all"]), lockfiles: count.min(1),
  unlisted: z.array(z.string().min(1).max(4096)).min(1).max(16).optional(),
  projects: z.array(z.strictObject({
    lockfile: z.string().min(1).max(4096), reportedDependencies: count.max(1_000_000),
    advisories: count.max(200), paths,
  })).min(1).max(16),
});

function ordered(values: string[]) {
  return values.every((v,i) => !i || values[i-1]! < v);
}

// Independently reconcile per-lockfile coverage with the projected issues.
export function consistentDependencies(report: z.infer<typeof auditReport>, scope?: string, pin?: string) {
  const inputs = report.snykInputs;
  if (inputs?.scope !== scope || (pin !== undefined && inputs?.id !== pin)) return false;
  const totals = new Map<string,{paths:number, advisories:number}>();
  if (inputs) {
    if (inputs.projects.length > inputs.lockfiles ||
        (scope === "all" && inputs.projects.length !== inputs.lockfiles)) return false;
    const missing = inputs.unlisted ?? [];
    if (missing.length !== Math.min(16,inputs.lockfiles-inputs.projects.length)) return false;
    const listed = inputs.projects.map(p=>p.lockfile);
    const files = listed.concat(missing);
    if (new Set(files).size !== files.length) return false;
    for (const lockfile of files) {
      const parts = lockfile.split("/");
      if (parts.pop() !== "package-lock.json" || /[\\:\x00-\x1f]/.test(lockfile) ||
          parts.some(p=>!p || p==="." || p==="..")) return false;
    }
    for (const lockfile of listed) {
      totals.set(lockfile,{paths:0,advisories:0});
    }
  }
  const seen = new Set<string>();
  let total = 0;
  for (const i of report.issues) {
    const d = i.dependency;
    if (i.rule.startsWith("snyk.") !== !!d) return false;
    if (!d) continue;
    const project = totals.get(i.file);
    const key = JSON.stringify([i.file,i.rule,d.package,d.version]);
    if (!project || seen.has(key) || !/^snyk\.[a-z0-9_.-]{1,256}$/i.test(i.rule) ||
        i.line !== 1 || i.endLine !== undefined ||
        (i.priority==="blocker") !== ["critical","high"].includes(d.severity) ||
        d.via.length > d.paths || !ordered(d.via) || !ordered(d.fixedIn)) return false;
    for (const step of d.via) {
      const at = step.lastIndexOf("@");
      if (at < 1 || !name.safeParse(step.slice(0,at)).success || !version.safeParse(step.slice(at+1)).success) return false;
    }
    seen.add(key);
    project.advisories++;
    project.paths += d.paths;
    total += d.paths;
  }
  return total <= 10_000 && (!inputs || inputs.projects.every(p => {
    const actual = totals.get(p.lockfile)!;
    return actual.paths === p.paths && actual.advisories === p.advisories && (!p.paths || !!p.reportedDependencies);
  }));
}
