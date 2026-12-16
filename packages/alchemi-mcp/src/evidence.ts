// Operator observations are read-only and separate from any replay approval.
import {isDeepStrictEqual} from "node:util";
import {isAbsolute} from "node:path";
import {z} from "zod";
import {readSelected,selectedSummary,summarizeSelected,testImage,type Selected} from "./selected.js";
import {planInput} from "./trace.js";

const maxFiles=64;
export const reportLimits={"test-evidence":maxFiles,"python-comparison":16} as const;
// Only report pins may repeat in a generated configuration or a scoped launch.
export function optionCount(values:{"test-evidence"?:string[],"python-comparison"?:string[]}) {
  const extra=(args?:string[])=>Math.max(0,(args?.length??0)-1);
  return Object.keys(values).length+extra(values["test-evidence"])+extra(values["python-comparison"]);
}

export function evidencePins(args:string[],kind:keyof typeof reportLimits="test-evidence") {
  if (args.length>reportLimits[kind]) throw Error("Too many reports");
  return args.map(arg=>{
    const digest=arg.slice(0,64),file=arg.slice(65);
    if (!/^[0-9a-f]{64}$/.test(digest) || arg[64]!=="=" || !isAbsolute(file))
      throw Error("Expected SHA256=/absolute/path");
    return {digest,file};
  });
}

// The validated scheduled run has already been checked against its approval.
// Compare configuration only, without returning the approved paths or values.
const settings=["backend","image","framework","minTests","pythonRoot","pytestAsyncio",
  "pythonPaths","fixtures","shellSources","imageTools","packageFiles","generatedHelpers"] as const;
const detail=selectedSummary.shape.files.element.pick({
  test:true,status:true,state:true,observation:true,failures:true,locations:true,next:true,
}).extend({differentSettings:z.array(z.enum(settings)).optional()});
const report=selectedSummary.pick({
  reportSha256:true,selectionId:true,status:true,generatedHelpers:true,
}).extend({
  backend:z.enum(["docker","rootless","microvm","macos-vm"]),image:testImage,
  framework:z.enum(["unittest","pytest"]),minTests:z.number().int().positive(),
  packageFileCount:z.number().int().nonnegative(),files:z.array(detail).min(1).max(maxFiles),
});
export const evidenceTotals=selectedSummary.pick({
  status:true,observedFiles:true,collected:true,passed:true,failed:true,skipped:true,reportFiles:true,
});
export const evidenceSummary=evidenceTotals.extend({
  ...selectedSummary.pick({headCommit:true,snapshotId:true,verifiedPatch:true,scope:true}).shape,
  reports:z.array(report).min(1).max(reportLimits["test-evidence"]),
});
export type TestEvidence=z.infer<typeof evidenceSummary>;

export async function readEvidence(root:string,pins:ReturnType<typeof evidencePins>,
  plan:(paths:string[],head:string)=>Promise<string>,expectedHead?:string,scheduled?:Selected):Promise<TestEvidence> {
  // Keep the original total ceiling of sixteen 1 MiB inputs. Charge the
  // open descriptor before allocating, even when the path is rotated.
  const budget={remaining:16*1024*1024};
  const entries=pins.map(({file,digest})=>({r:readSelected(root,file,digest,budget),digest}));
  const result=summarizeEvidence(entries,expectedHead,scheduled);
  const paths=entries.flatMap(({r})=>r.tests.map(f=>f.test));
  if (await plan(paths,result.headCommit)!==result.snapshotId) throw Error("Snapshot mismatch");
  return result;
}

export function summarizeEvidence(entries:{r:Selected;digest:string}[],expectedHead?:string,scheduled?:Selected):TestEvidence {
  const paths:string[]=[];
  const selections=new Set<string>();
  let headCommit=expectedHead,snapshotId:string|undefined;
  let observedFiles=0,collected=0,passed=0,failed=0,skipped=0;
  const reports=entries.map(({r,digest})=>{
    headCommit??=r.headCommit;
    snapshotId??=r.snapshotId;
    if (r.headCommit!==headCommit || r.snapshotId!==snapshotId || selections.has(r.selectionId) ||
        r.testReplay || r.fixtureProbe || paths.length+r.tests.length>maxFiles)
      throw Error("Incompatible test evidence");
    selections.add(r.selectionId);
    paths.push(...r.tests.map(f=>f.test));
    const differentSettings=scheduled && settings.filter(k=>!isDeepStrictEqual(scheduled[k],r[k]));
    const s=summarizeSelected(r,digest,null);
    observedFiles+=s.observedFiles;
    collected+=s.collected;
    passed+=s.passed;
    failed+=s.failed;
    skipped+=s.skipped;
    const {reportSha256,selectionId,status,generatedHelpers}=s;
    const {backend,image,framework,minTests}=r;
    return {reportSha256,selectionId,status,generatedHelpers,backend,image,framework,minTests,
      packageFileCount:Object.keys(r.packageFiles??{}).length,
      files:s.files.map(({test,status,state,observation,failures,locations,next})=>
        ({test,status,state,observation,failures,locations,next,
          ...(scheduled?.tests.some(t=>t.test===test) && {differentSettings})}))};
  });
  // One plan for the union prevents double-counting files and binds every
  // result to the same committed snapshot, even with multiple guest images.
  planInput.parse({paths});
  const status=reports.some(r=>r.status==="unverified")?"unverified":failed?"failed":"passed";
  return evidenceSummary.parse({headCommit,snapshotId,scope:"selected-python",verifiedPatch:false,
    status,observedFiles,collected,passed,failed,skipped,reportFiles:paths.length,reports});
}
