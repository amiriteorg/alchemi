import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { commitId } from "./bisect.js";
import { readExternal } from "./inbox.js";
import { consistentTrial, trial } from "./review.js";
import { path, planInput } from "./trace.js";

const hash = z.string().regex(/^[a-f0-9]{64}$/);
export const testImage = z.string().regex(/^sha256:[a-f0-9]{64}$/);
const status = z.enum(["passed", "failed", "unverified"]);
const count = z.number().int().nonnegative();
const state = z.enum(["repeated", "changed", "incomplete"]);
const actions = {
  assertion: "Reproduce the expected behavior with a minimal input and check the contract.",
  missingFile: "Check fixture pins and required tools in the guest.",
  import: "Check the Python import root, selected helpers and guest dependencies.",
  permission: "Check file modes and writable guest paths without weakening isolation.",
  timeout: "Check guest deadlines and external service assumptions.",
  process: "Repeat the child process in isolation with the same offline tools.",
  multiple: "Inspect setup, subtests and teardown separately.",
  other: "Reproduce the failing case in isolation with the same revision and dependencies.",
};
const failures = z.partialRecord(z.enum(Object.keys(actions) as (keyof typeof actions)[]), count.positive());
const inputActions = {
  fixture: "Review the data for secrets and verify its SHA-256 before pinning it.",
  shellSource: "Review the shell source as code before pinning it. Keep guest execution restrictions.",
  python: "Review the Python paths and import root in the input manifest.",
  executable: "Check for a trusted tool in the guest image. Keep executable restrictions in place.",
  unsupported: "Check the prerequisite independently. Keep credentials and unsupported files out of the guest.",
};
const visiblePath = path.refine(p=>p.split("/").every(part=>
  !part.startsWith(".") && !["node_modules","target","dist","coverage"].includes(part)));
const missingInputs = z.array(z.strictObject({
  path:visiblePath.refine(p=>Buffer.byteLength(p)<=512),
  kind:z.enum(Object.keys(inputActions) as (keyof typeof inputActions)[]),
  count:count.positive(),
})).max(16).optional();
const diagnostics = z.strictObject({
  missingInputs,
  state, failures, next:z.array(z.string().max(512)).max(10),
});
const file = z.strictObject({
  test:path.refine(p=>p.endsWith(".py")), status, diagnostics,
  first:trial.nullable(), second:trial.nullable(),
});
const selected = z.strictObject({
  version:z.literal(1), headCommit:commitId, snapshotId:hash, selectionId:hash, diagnose:z.literal(true),
  diagnoseInputs:z.literal(true).optional(),
  backend:z.enum(["docker","rootless","microvm","macos-vm"]), image:testImage,
  framework:z.enum(["unittest","pytest"]), pytestAsyncio:z.literal(true).optional(),
  minTests:count.positive().max(1_000_000), pythonRoot:path.optional(),
  pythonPaths:z.array(path).min(1).max(512).optional(), fixtures:z.record(path,hash),
  shellSources:z.record(visiblePath.refine(p=>p.endsWith(".sh")),hash).optional(),
  tests:z.array(file).min(1).max(64), status,
});
export type Selected = z.infer<typeof selected>;
type File = z.infer<typeof file>;

function validFile(f:File, min:number) {
  const {first:a,second:b,diagnostics:d} = f;
  if ((a && !consistentTrial(a,false)) || (b && !consistentTrial(b,false))) return false;
  const total = Object.values(d.failures).reduce((sum,n)=>sum+n,0);
  if (!a || !b) return d.state==="incomplete" && !total && f.status==="unverified";
  // A changed category assignment can be hidden behind equal public trial counts.
  if (d.state==="changed") return !total && f.status==="unverified" &&
    (!isDeepStrictEqual(a,b) || a.failed>0);
  if (d.state!=="repeated" || !isDeepStrictEqual(a,b) || total!==a.failed) return false;
  return f.status===(a.skipped || a.collected<min ? "unverified" : a.failed ? "failed" : "passed");
}

function consistentInputs(r:Selected) {
  const staged=new Set([...r.tests.map(f=>f.test),...Object.keys(r.fixtures),...Object.keys(r.shellSources??{})]);
  return r.tests.every(({diagnostics:d})=>{
    if (!r.diagnoseInputs || d.state!=="repeated") return d.missingInputs===undefined;
    if (!d.missingInputs) return false;
    let remaining=d.failures.missingFile??0;
    let previous="";
    for (const {path:p,kind,count} of d.missingInputs) {
      if (count>remaining || staged.has(p) || Buffer.compare(Buffer.from(previous),Buffer.from(p))>=0 ||
          (kind==="python")!==p.endsWith(".py") || (kind==="shellSource")!==p.endsWith(".sh") ||
          (kind==="fixture" && !/\.(txt|json|csv|order|svg|yaml|yml|md|toml|conf)$/.test(p))) return false;
      previous=p;
      remaining-=count;
    }
    return true;
  });
}

export function parseSelected(data:unknown) {
  const r = selected.parse(data);
  planInput.parse({paths:r.tests.map(f=>f.test)});
  const scripts=Object.keys(r.shellSources??{});
  const overall = r.tests.some(f=>f.status==="unverified") ? "unverified" :
    r.tests.some(f=>f.status==="failed") ? "failed" : "passed";
  if (overall!==r.status || !consistentInputs(r) || !r.tests.every(f=>validFile(f,r.minTests)) ||
      (r.pytestAsyncio && r.framework!=="pytest") ||
      (r.shellSources && (!r.pythonPaths || !scripts.length || scripts.length>32)) ||
      Object.keys(r.fixtures).some(p=>p.endsWith(".sh")) ||
      Object.keys(r.fixtures).length+scripts.length>(r.pythonPaths ? 512 : 32) ||
      (r.pythonPaths && new Set(r.pythonPaths).size!==r.pythonPaths.length)) throw Error("Invalid test evidence");
  return r;
}

export function readSelected(root:string, report:string, digest:string) {
  return parseSelected(readExternal(root,report,digest,1024*1024,true));
}

export function replaySelected(root:string, r:Selected, head:string, snapshot:string, socket:string) {
  const args = ["run-tests",root,"--head",head,"--snapshot-id",snapshot,"--diagnose",
    "--framework",r.framework,"--min-tests",String(r.minTests),"--sandbox-image",r.image,
    "--docker-socket",socket,...r.tests.map(f=>"--test="+f.test)];
  if (r.diagnoseInputs) args.push("--diagnose-inputs");
  if (r.pythonRoot) args.push("--python-root="+r.pythonRoot);
  if (r.pytestAsyncio) args.push("--pytest-asyncio");
  let stdin;
  if (r.pythonPaths) {
    args.push("--input-manifest");
    stdin=JSON.stringify({version:1,pythonPaths:r.pythonPaths,fixtures:r.fixtures,shellSources:r.shellSources});
  } else {
    for (const [file,pin] of Object.entries(r.fixtures)) args.push("--fixture="+file+"="+pin);
  }
  return {args,stdin,timeout:60_000+30_000*r.tests.length,allowReport:true};
}

export function checkedReplay(data:unknown,code:number,base:Selected,head:string,snapshot:string,test?:string) {
  const r=parseSelected(data);
  const scope=({selectionId,headCommit,snapshotId,status,tests,...rest}:Selected)=>
    ({...rest,tests:tests.map(f=>f.test)});
  const expected=scope(base);
  if (test!==undefined) expected.tests=expected.tests.filter(path=>path===test);
  const sameSelection=base.snapshotId===snapshot && expected.tests.length===base.tests.length &&
    (!base.diagnoseInputs || base.headCommit===head);
  if (r.headCommit!==head || r.snapshotId!==snapshot || !isDeepStrictEqual(expected,scope(r)) ||
      sameSelection!==(r.selectionId===base.selectionId) ||
      code!==({passed:0,failed:1,unverified:2})[r.status]) throw Error("Inconsistent rerun");
  return r;
}

const change=z.enum(["baseline","unchanged","nowPassing","nowFailing","differentFailures","collectionChanged","unverified"]);
export const selectedSummary=z.strictObject({
  reportSha256:hash, baselineCommit:commitId, headCommit:commitId, snapshotId:hash, selectionId:hash,
  candidate:commitId.nullable(), status, scope:z.literal("selected-python"), verifiedPatch:z.literal(false),
  reportFiles:count, partial:z.boolean(), observedFiles:count, collected:count, passed:count, failed:count, skipped:count,
  files:z.array(z.strictObject({
    test:path,status,state,change,failures,missingInputs,next:z.array(z.string()),
    observation:trial.nullable(),
  })),
});

function compare(f:File, old?:File):z.infer<typeof change> {
  if (!old) return "baseline";
  if (old.diagnostics.state!=="repeated" || f.diagnostics.state!=="repeated") return "unverified";
  if (old.first!.suiteId!==f.first!.suiteId || old.first!.collected!==f.first!.collected) return "collectionChanged";
  if (old.status==="unverified" || f.status==="unverified") return "unverified";
  if (f.status!==old.status) return f.status==="passed" ? "nowPassing" : "nowFailing";
  if (old.first!.failureId!==f.first!.failureId ||
      !isDeepStrictEqual(old.diagnostics.missingInputs,f.diagnostics.missingInputs) ||
      !isDeepStrictEqual(old.diagnostics.failures,f.diagnostics.failures)) return "differentFailures";
  return "unchanged";
}

export function summarizeSelected(r:Selected, digest:string, candidate:string|null, base?:Selected) {
  let observedFiles=0, collected=0, failed=0, skipped=0;
  const files=r.tests.map(f=>{
    const {test,status,diagnostics:{state,failures,missingInputs}}=f;
    const observation=state==="repeated" ? f.first : null;
    const change=compare(f,base?.tests.find(old=>old.test===test));
    const next:string[]=[];
    if (change==="collectionChanged") next.push("Review changed test identities before comparing outcomes.");
    if (!observation) next.push("Recheck collection and guest availability in fresh isolated runs.");
    else {
      observedFiles++;
      collected+=observation.collected;
      failed+=observation.failed;
      skipped+=observation.skipped;
      if (observation.collected<r.minTests) next.push("Check test discovery and the collection minimum.");
      if (observation.skipped) next.push("Review skip conditions and guest prerequisites.");
      for (const kind of Object.keys(failures) as (keyof typeof actions)[]) next.push(actions[kind]);
      for (const kind of new Set(missingInputs?.map(m=>m.kind))) next.push(inputActions[kind]);
    }
    return {test,status,state,change,failures,next,observation,...(missingInputs && {missingInputs})};
  });
  return selectedSummary.parse({
    reportSha256:digest,baselineCommit:base?.headCommit??r.headCommit,headCommit:r.headCommit,
    snapshotId:r.snapshotId,selectionId:r.selectionId,candidate,status:r.status,
    reportFiles:base?.tests.length??files.length,partial:!!base && base.tests.length!==files.length,
    scope:"selected-python",verifiedPatch:false,observedFiles,collected,passed:collected-failed-skipped,
    failed,skipped,files,
  });
}
