import { z } from "zod";
import { isDeepStrictEqual } from "node:util";
import { repairReport } from "./repair.js";
import { consistentMeasurement } from "./scaling.js";

const path = z.string().min(1).max(4096);
const paths = z.array(path);
const hash = z.string().regex(/^[0-9a-f]{64}$/);
const count = z.number().int().nonnegative();
const run = repairReport.shape.baseline;
export const trial=z.strictObject({
  suiteId:hash,collected:count.max(1_000_000),failed:count,skipped:count,failureId:hash.optional(),
});
const replay=z.strictObject({
  files:paths.min(1).max(2000), control:trial.nullable(), first:trial.nullable(), second:trial.nullable(),
  status:z.enum(["passed","failed","unverified"]),
});

// Mirror the runtime subset and test paths used by change/replay.rs.
// Refuse a missing replay even if removing it would leave two passing suites.
export function testInput(file:string,node:boolean):boolean {
  const parts=file.split("/"), name=parts.at(-1)!;
  if (parts.some(p=>p.startsWith(".")) ||
      !(node ? /\.(?:[cm]?[jt]s|[jt]sx)$/.test(name) : name.endsWith(".py"))) return false;
  const stem=name.slice(0,name.lastIndexOf("."));
  return parts.some(p=>["test","tests","__tests__","spec","specs"].includes(p)) ||
    name.includes(".test.") || name.includes(".spec.") || /^test[._]/.test(name) ||
    (node ? stem.startsWith("test-") || /[-_]test$/.test(stem)
          : name.startsWith("test") || name.endsWith("_test.py") || name==="conftest.py");
}

export function consistentTrial(t:z.infer<typeof trial>, node:boolean):boolean {
  return t.failed+t.skipped<=t.collected && (!node || t.collected<=10_000) &&
    Boolean(t.failureId)===(t.failed>0) &&
    (!t.failureId || (t.failureId===t.suiteId)===(t.failed===t.collected));
}

function consistentReplay(evidence:z.infer<typeof replay>,id:string,node:boolean):boolean {
  const {control,first,second}=evidence;
  if ([control, first, second].some(t => t && !consistentTrial(t, node))) return false;
  const clean=control && control.suiteId===id && control.collected>0 && !control.failed && !control.skipped;
  if (!clean && (first || second)) return false;
  if (!clean || !first || !second || first.suiteId!==id || first.collected!==control.collected ||
      first.skipped || !isDeepStrictEqual(first,second)) return evidence.status==="unverified";
  return evidence.status===(first.failed?"failed":"passed");
}

export const reviewReport = z.strictObject({
  version:z.literal(1), baseCommit:z.string().regex(/^[a-f0-9]{40}([a-f0-9]{24})?$/),
  baselineId:hash, snapshotId:hash, verdict:z.enum(["blocked","review","incomplete","no-new-findings"]),
  behavior:z.enum(["passed","failed","unverified"]),
  impact:z.strictObject({changed:paths,dependents:paths,tests:paths}),
  findings:z.array(z.strictObject({file:path,line:count.positive(),priority:z.enum(["blocker","review"]),
    rule:z.string(), title:z.string(), evidence:z.string(), action:z.string()})),
  existing:count, resolved:count, unparsed:paths,
  comparison:z.strictObject({image:z.string(),baseline:run,current:run,regressions:paths,
    fixed:paths,removedChecks:paths,suiteChanged:z.boolean(),testReplay:replay.optional()}).optional(),
});

export function consistentReview(r:z.infer<typeof reviewReport>, code:number, base:string, image?:string):boolean {
  const pair=r.comparison;
  if (pair?.image !== image || (/^[a-f0-9]{40}([a-f0-9]{24})?$/.test(base) && r.baseCommit!==base) ||
      (r.baselineId===r.snapshotId)!==(r.impact.changed.length===0)) return false;
  let behavior="unverified";
  if (pair) {
    const {baseline,current}=pair;
    if (r.baselineId!==baseline.snapshotId || r.snapshotId!==current.snapshotId ||
        !isDeepStrictEqual(Object.keys(baseline.outcomes).sort(),Object.keys(current.outcomes).sort()) ||
        pair.suiteChanged!==(baseline.suiteId!==current.suiteId)) return false;
    const regressed:string[]=[],fixed:string[]=[],removed:string[]=[];
    for (const group of ["outcomes","checks"] as const) {
      for (const [k,v] of Object.entries(baseline[group])) {
        const name=group==="checks"?"project "+k:k, next=current[group][k];
        if (!next) removed.push(name);
        if (v==="passed" && next==="failed") regressed.push(name);
        if (v==="failed" && next==="passed") fixed.push(name);
      }
    }
    const node=baseline.checks["node:test"]!==undefined;
    const native=node?"node:test":"test";
    const eligible=[baseline,current].every(run=>run.suiteId && run.checks[native]==="passed" &&
      (run.checks["node:test"]!==undefined)===node);
    const files=eligible?r.impact.changed.filter(file=>testInput(file,node)):[];
    const replay=pair.testReplay;
    if (Boolean(replay)!==Boolean(files.length)) return false;
    if (replay) {
      if (!baseline.suiteId || baseline.skippedTests || current.skippedTests ||
          !isDeepStrictEqual(replay.files,files) || !consistentReplay(replay,baseline.suiteId,node)) return false;
      if (replay.status==="failed") regressed.push("original tests");
    }
    if (!isDeepStrictEqual(regressed,pair.regressions) || !isDeepStrictEqual(fixed,pair.fixed) ||
        !isDeepStrictEqual(removed,pair.removedChecks)) return false;
    const statuses=(run:typeof baseline)=>[...Object.values(run.outcomes),...Object.values(run.checks)];
    let complete=!removed.length && replay?.status!=="unverified";
    for (const item of [baseline,current]) {
      if (Object.entries(item.scaling??{}).some(([k,m])=>item.outcomes[k]!==m.status || !consistentMeasurement(m)))return false;
      const state=statuses(item);
      const missing=!Object.keys(item.outcomes).length || state.includes("unverified");
      const verdict=item.blockers || state.includes("failed") ? "failed" : missing ? "incomplete" : "passed";
      if (item.verdict!==verdict || (item.suiteId===undefined)!==(item.skippedTests===undefined) ||
          (item.suiteId && !item.checks.test && !item.checks["node:test"]) ||
          (item.checks["node:test"]==="passed" && !item.suiteId)) return false;
      if (missing || item.skippedTests) complete=false;
    }
    if (complete) behavior=replay?.status==="failed" || statuses(current).includes("failed")?"failed":"passed";
  }
  const verdict=r.unparsed.length || (pair && behavior==="unverified")?"incomplete":
    behavior==="failed" || r.findings.some(f=>f.priority==="blocker")?"blocked":
    r.findings.length || pair?.suiteChanged?"review":"no-new-findings";
  return r.behavior===behavior && r.verdict===verdict &&
    code===({"no-new-findings":0,blocked:1,review:1,incomplete:2})[verdict];
}
