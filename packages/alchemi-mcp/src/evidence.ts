// Operator observations are read-only and separate from any replay approval.
import {createHash} from "node:crypto";
import {readExternalBytes} from "./inbox.js";
import {isDeepStrictEqual} from "node:util";
import {isAbsolute} from "node:path";
import {z} from "zod";
import {parseSelected,readSelected,selectedSummary,summarizeSelected,testImage,type Selected} from "./selected.js";
import {planInput} from "./trace.js";

const maxFiles=64;
const bundleFiles=256;
const maxBytes=16*1024*1024;
type Pin={file:string,digest:string};
type Entry={r:Selected,digest:string};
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
export const settings=["backend","image","framework","minTests","pythonRoot","pytestAsyncio",
  "pythonPaths","fixtures","shellSources","imageTools","packageFiles","generatedHelpers"] as const;
const detail=selectedSummary.shape.files.element.pick({
  test:true,status:true,state:true,observation:true,failures:true,locations:true,next:true,
}).extend({differentSettings:z.array(z.enum(settings)).optional()});
const report=selectedSummary.pick({
  reportSha256:true,selectionId:true,status:true,generatedHelpers:true,
}).extend({
  backend:z.enum(["docker","rootless","microvm","macos-vm","enclosing-vm"]),image:testImage,
  framework:z.enum(["unittest","pytest"]),minTests:z.number().int().positive(),
  packageFileCount:z.number().int().nonnegative(),files:z.array(detail).min(1).max(maxFiles),
});
export const evidenceTotals=selectedSummary.pick({
  status:true,observedFiles:true,collected:true,passed:true,failed:true,skipped:true,reportFiles:true,
});
export const evidenceSummary=evidenceTotals.extend({
  ...selectedSummary.pick({headCommit:true,snapshotId:true,verifiedPatch:true,scope:true}).shape,
  reports:z.array(report).min(1).max(bundleFiles),
});
export type TestEvidence=z.infer<typeof evidenceSummary>;

// A bundle is a concatenation of original compact CLI reports. No paths
// inside the file are resolved, and each line keeps its own digest.
export function readBundle(root:string,pin:Pin):Entry[] {
  const bytes=readExternalBytes(root,pin.file,pin.digest,maxBytes);
  const entries:Entry[]=[];
  let files=0;
  for (let start=0;start<bytes.length;) {
    const end=bytes.indexOf(10,start);
    if (end<=start || end-start+1>1024*1024 || entries.length>=bundleFiles)
      throw Error("Invalid test bundle");
    const line=bytes.subarray(start,end+1);
    const raw:unknown=JSON.parse(line.toString("utf8"));
    if (!line.equals(Buffer.from(JSON.stringify(raw)+"\n"))) throw Error("Invalid report encoding");
    const r=parseSelected(raw);
    files+=r.tests.length;
    if (files>bundleFiles) throw Error("Too many test files");
    entries.push({r,digest:createHash("sha256").update(line).digest("hex")});
    start=end+1;
  }
  return entries;
}

type Plan=(paths:string[],head:string)=>Promise<string>;
export async function readTestSet(root:string,pins:Pin[],plan:Plan,
  expectedHead?:string,scheduled?:Selected,bundle?:Pin) {
  if (bundle && pins.length) throw Error("Choose one test source");
  const budget={remaining:maxBytes};
  const entries=bundle?readBundle(root,bundle):
    pins.map(({file,digest})=>({r:readSelected(root,file,digest,budget),digest}));
  const result=summarize(entries,expectedHead,scheduled,bundle?bundleFiles:maxFiles);
  const paths=entries.flatMap(({r})=>r.tests.map(f=>f.test));
  if (await plan(paths,result.headCommit)!==result.snapshotId) throw Error("Snapshot mismatch");
  return {result,entries};
}

export async function readEvidence(root:string,pins:Pin[],plan:Plan,
  expectedHead?:string,scheduled?:Selected,bundle?:Pin):Promise<TestEvidence> {
  return (await readTestSet(root,pins,plan,expectedHead,scheduled,bundle)).result;
}

export function summarizeEvidence(entries:Entry[],expectedHead?:string,scheduled?:Selected):TestEvidence {
  return summarize(entries,expectedHead,scheduled,maxFiles);
}

function summarize(entries:Entry[],expectedHead:string|undefined,scheduled:Selected|undefined,limit:number):TestEvidence {
  const paths:string[]=[];
  const selections=new Set<string>();
  let headCommit=expectedHead,snapshotId:string|undefined;
  let observedFiles=0,collected=0,passed=0,failed=0,skipped=0;
  const reports=entries.map(({r,digest})=>{
    headCommit??=r.headCommit;
    snapshotId??=r.snapshotId;
    if (r.headCommit!==headCommit || r.snapshotId!==snapshotId || selections.has(r.selectionId) ||
        r.testReplay || r.fixtureProbe || paths.length+r.tests.length>limit)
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
