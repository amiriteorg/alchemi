import { isDeepStrictEqual } from "node:util";
import { z } from "zod";

export const sitePage = z.string().min(1).max(4096).regex(/^[^\\:\x00-\x1f\x7f]+\.html$/)
  .refine(p => p.split("/").every(part => !!part && !part.startsWith(".")));
const count = z.number().int().nonnegative();
const limit = 4;
const effect = z.enum(["responded","navigated","missingPage","missingFragment","pageError","overflow",
  "unreachable","blank","blocked","unchanged","unstable","unavailable"]);
const reading = z.strictObject({
  loadMs: count.max(10000), lcpMs: count.max(10000).nullable(), layoutShift: z.number().nonnegative().nullable(),
  pageErrors: count, blockedRequests: count, overflowPx: count, blank: z.boolean(),
  violations: z.array(z.strictObject({
    rule: z.string().regex(/^[a-zA-Z0-9-]{1,80}$/), nodes: count.positive(),
    impact: z.enum(["minor","moderate","serious","critical"]),
  })).max(256),
  total: count.max(2000), excludedLinks: count.max(2000),
  controls: z.array(z.strictObject({
    path: z.array(count.positive().max(65535)).min(1).max(64),
    kind: z.enum(["button","link","toggle"]), tabStop: count.max(32).nullable(),
  })).max(limit),
});
const view = z.strictObject({
  page: sitePage, viewport: z.enum(["mobile","desktop"]),
  status: z.enum(["passed","failed","unverified"]), reading: reading.nullable(),
  actions: z.array(z.strictObject({
    runs: z.array(effect).min(1).max(2), effect, advice: z.string().min(1).max(240),
  })).max(limit),
});
export const exploration = z.strictObject({
  version: z.literal(1), snapshotId: z.string().regex(/^[a-f0-9]{64}$/), image: z.string(),
  limit: z.literal(limit), pagesAvailable: count.positive().max(1000), views: z.array(view).min(2).max(16),
  summary: z.strictObject({passed:count,failed:count,unverified:count,actions:count,skipped:count,excludedLinks:count}),
  verdict: z.enum(["failed","incomplete","clear"]),
});

const failures = new Set(["missingPage","pageError","overflow","unreachable","blank"]);
function classify(v: z.infer<typeof view>) {
  const r=v.reading;
  if (!r) return v.actions.length ? null : "unverified";
  if (r.controls.length !== Math.min(r.total,limit) || r.total + r.excludedLinks > 2000 ||
      r.controls.length !== v.actions.length) return null;
  let failed=r.blank || !!r.pageErrors || !!r.overflowPx ||
    r.violations.some(a=>a.impact==="serious" || a.impact==="critical");
  let incomplete=!!r.blockedRequests || r.total > limit;
  const stops=new Set<number>(), paths=new Set<string>();
  for (const [i,c] of r.controls.entries()) {
    const path=c.path.join("/");
    if (paths.has(path)) return null;
    paths.add(path);
    if (c.tabStop!==null) {
      if (v.viewport==="mobile" || stops.has(c.tabStop)) return null;
      stops.add(c.tabStop);
    } else if (v.viewport==="desktop") incomplete=true;
    const a=v.actions[i]!;
    const [first,again]=a.runs;
    if (!first || (failures.has(first) || first==="unchanged") !== (again!==undefined)) return null;
    if (a.effect !== (again && again!==first ? "unstable" : first)) return null;
    if (failures.has(a.effect)) failed=true;
    else if (!["responded","navigated"].includes(a.effect)) incomplete=true;
  }
  return failed ? "failed" : incomplete ? "unverified" : "passed";
}

export function consistentExploration(
  report: z.infer<typeof exploration>, code: number, image: string, page?: string,
): boolean {
  const { views, pagesAvailable }=report;
  if (report.image!==image || views.length!==(page ? 2 : 2*pagesAvailable)) return false;
  const seen=new Set<string>();
  const summary={passed:0, failed:0, unverified:0, actions:0, skipped:0, excludedLinks:0};
  for (const [i,v] of views.entries()) {
    if (v.viewport !== (i%2 ? "desktop" : "mobile") || (page && v.page!==page) ||
        (i%2 ? v.page!==views[i-1]?.page : seen.has(v.page)) || v.status!==classify(v)) return false;
    seen.add(v.page);
    summary[v.status]++;
    summary.actions+=v.actions.length;
    summary.skipped+=(v.reading?.total ?? 0)-v.actions.length;
    summary.excludedLinks+=v.reading?.excludedLinks ?? 0;
  }
  const verdict=summary.failed ? "failed" : summary.unverified ? "incomplete" : "clear";
  return report.verdict===verdict && code==={clear:0,failed:1,incomplete:2}[verdict] &&
    isDeepStrictEqual(summary,report.summary);
}
