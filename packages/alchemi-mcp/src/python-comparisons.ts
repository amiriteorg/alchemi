// Historical observations only. Never convert these receipts into test approvals.
import {z} from "zod";
import {commitId} from "./bisect.js";
import type {evidencePins} from "./evidence.js";
import {fingerprint} from "./fingerprint.js";
import {readExternal} from "./inbox.js";
import {inputResult,outcome,regressionAdvice,regressionReceipt,validateRegression} from "./python-regression.js";
import {checkComparisonGroup,selectedFile,testImage,transition} from "./selected.js";
import {path,planInput} from "./trace.js";

const digest=z.string().regex(/^[0-9a-f]{64}$/);
const count=z.int().min(0).max(1_000_000);
const status=z.enum(["passed","failed","unverified"]);
const group=z.strictObject({image:testImage,selectionId:digest,status});
const event=z.enum(["quiet","partial","oomKill","unavailable"]);
const events=z.array(event).length(2);
const helpers=z.strictObject({
  deadlineSeconds:z.literal(60),before:z.literal("noexec"),after:z.literal("exec"),
});
const milliseconds=z.int().min(0).max(120000);
const timing=z.strictObject({
  baselineSeconds:z.union([z.literal(6),z.literal(30),z.literal(60)]),
  profileSeconds:z.literal(120),generatedHelpers:z.boolean(),
  lines:z.array(z.strictObject({line:z.int().min(1).max(2097152),cases:z.int().min(1).max(1024),
    ms:z.tuple([milliseconds,milliseconds])})).min(1).max(1024).nullable(),
});
const memory=z.strictObject({
  deadlineSeconds:z.literal(120),
  before:z.strictObject({limitMiB:z.literal(512),events}),
  after:z.strictObject({limitMiB:z.union([z.literal(1024),z.literal(2048)]),events}),
  assessment:z.enum(["passedWithMoreMemory","passedAtBothLimits","inconclusive"]),
});
const row=z.strictObject({passed:count,failed:count,skipped:count});
const transitions=z.strictObject({fromPassed:row,fromFailed:row,fromSkipped:row}).nullable();
const file=z.strictObject({test:path,before:selectedFile,after:selectedFile,transitions});
const pins=z.record(path,digest);
const line=z.int().min(1).max(4294967295);
export const pytestRange=z.strictObject({firstLine:line,lastLine:line,fullSuiteId:digest})
  .refine(r=>r.firstLine<=r.lastLine);
const common={
  version:z.literal(1),headCommit:commitId,snapshotId:digest,comparisonId:digest,
  backend:z.literal("docker"),framework:z.enum(["pytest","unittest"]),minTests:count.positive(),
  diagnoseInputs:z.boolean(),failureLines:z.boolean(),pytestAsyncio:z.boolean(),
  pythonRoot:path.nullable(),pythonPaths:z.array(path).min(1).max(512).nullable(),
  fixtures:pins,imageTools:pins,shellSources:pins,packageFiles:pins,
  before:group,after:group,files:z.array(file).min(1).max(64),status,verifiedPatch:z.literal(false),
};
const receipt=z.discriminatedUnion("kind",[
  z.strictObject({...common,kind:z.literal("pythonImageComparison"),extendedImageCheck:z.boolean(),pytestRange:pytestRange.optional()}),
  z.strictObject({...common,kind:z.literal("pythonMemoryComparison"),memory,pytestRange:pytestRange.optional()}),
  z.strictObject({...common,kind:z.literal("pythonHelperComparison"),helpers}),
  z.strictObject({...common,kind:z.literal("pythonTimingComparison"),timing}),
]);
type Receipt=z.infer<typeof receipt>;
type File=z.infer<typeof file>;

function checkSide(r:Receipt,side:"before"|"after") {
  const present=(v:Record<string,string>)=>Object.keys(v).length?v:undefined;
  checkComparisonGroup({
    version:1,headCommit:r.headCommit,snapshotId:r.snapshotId,backend:r.backend,...r[side],
    framework:r.framework,minTests:r.minTests,diagnose:true,pytestAsyncio:r.pytestAsyncio||undefined,
    generatedHelpers:(r.kind==="pythonHelperComparison" && side==="after") ||
      (r.kind==="pythonTimingComparison" && r.timing.generatedHelpers) || undefined,
    diagnoseInputs:r.diagnoseInputs||undefined,failureLines:r.failureLines||undefined,
    pythonRoot:r.pythonRoot??undefined,pythonPaths:r.pythonPaths??undefined,fixtures:r.fixtures,
    shellSources:present(r.shellSources),packageFiles:present(r.packageFiles),imageTools:present(r.imageTools),
    tests:r.files.map(f=>f[side]),
  });
}

// Row totals describe the original suite. Column totals must reproduce the
// second suite even when equal aggregate counts conceal exchanged failures.
function checkFile({test,before,after,transitions:t}:File,minimum:number) {
  if (test!==before.test || test!==after.test) throw Error("Different test files");
  if (!t) return;
  const a=before.first,b=after.first;
  if (!a || !b || before.diagnostics.state!=="repeated" || after.diagnostics.state!=="repeated" ||
      a.suiteId!==b.suiteId || a.collected!==b.collected || a.collected<minimum)
    throw Error("Unmatched test collections");
  const {fromPassed:p,fromFailed:f,fromSkipped:s}=t;
  const sum=(v:z.infer<typeof row>)=>v.passed+v.failed+v.skipped;
  if (sum(p)!==a.collected-a.failed-a.skipped || sum(f)!==a.failed || sum(s)!==a.skipped ||
      p.failed+f.failed+s.failed!==b.failed || p.skipped+f.skipped+s.skipped!==b.skipped ||
      (a.failureId===b.failureId)!==(f.failed===a.failed && f.failed===b.failed))
    throw Error("Inconsistent transition counts");
}

function checkTiming(f:File,lines:z.infer<typeof timing>["lines"]) {
  const trial=f.after.first;
  if (!lines) return;
  if (f.after.status!=="passed" || !trial || [f.before.first,f.before.second].some(t=>
      t && (t.suiteId!==trial.suiteId || t.collected!==trial.collected)))
    throw Error("Inconsistent timing collection");
  let previous=0,cases=0,first=0,second=0;
  for (const row of lines) {
    if (row.line<=previous) throw Error("Unordered timing lines");
    previous=row.line;
    cases+=row.cases;
    first+=row.ms[0];
    second+=row.ms[1];
  }
  if (cases!==trial.collected || cases>1024 || first>120000 || second>120000)
    throw Error("Inconsistent timing totals");
}

function validate(r:Receipt) {
  const {before:a,after:b,files}=r;
  const budget=r.kind==="pythonMemoryComparison";
  const sameImage=r.kind!=="pythonImageComparison";
  const profile=r.kind==="pythonTimingComparison";
  const domain=profile?"python-timing-comparison/v1":budget?"python-memory-comparison/v1":sameImage?"python-helper-comparison/v1":"python-image-comparison/v1";
  const parts=[domain,r.headCommit,a.selectionId,b.selectionId];
  if (profile) {
    const baseline=r.timing.generatedHelpers?60:Object.keys(r.imageTools).length?30:6;
    if (r.framework!=="unittest" || r.timing.baselineSeconds!==baseline) throw Error("Invalid timing scope");
    parts.push("unittest-timing/v1/"+baseline+"/120");
  }
  if ("pytestRange" in r && r.pytestRange) {
    if (r.framework!=="pytest" || (r.kind==="pythonImageComparison" && !r.extendedImageCheck))
      throw Error("Invalid pytest range");
    const {fullSuiteId,firstLine,lastLine}=r.pytestRange;
    parts.push("pytest-range/v1/"+fullSuiteId+"/"+firstLine+"-"+lastLine);
  }
  if ((sameImage || r.extendedImageCheck) && (!r.pythonPaths || files.length!==1) ||
      (a.image===b.image)!==sameImage || a.selectionId===b.selectionId ||
      fingerprint(...parts)!==r.comparisonId)
    throw Error("Invalid comparison scope");
  checkSide(r,"before");
  checkSide(r,"after");
  for (const f of files) {
    if (r.pythonPaths && !r.pythonPaths.some(p=>f.test===p || f.test.startsWith(p+"/")))
      throw Error("Test outside selection");
    checkFile(f,r.minTests);
    if (profile) checkTiming(f,r.timing.lines);
  }
  let incomplete=files.some(f=>!f.transitions) || a.status==="unverified" || b.status==="unverified";
  if (profile && b.status==="passed" && !r.timing.lines) incomplete=true;
  if (budget) {
    const m=r.memory;
    const valid=(e:string[],s:string)=>e.every(x=>x==="quiet") || (s==="failed" && e.every(x=>x==="oomKill"));
    incomplete ||= !valid(m.before.events,a.status) || !valid(m.after.events,b.status);
    const assessment=incomplete?"inconclusive":
      a.status==="passed" && b.status==="passed"?"passedAtBothLimits":
      a.status==="failed" && b.status==="passed" && m.before.events.every(e=>e==="oomKill")
        ?"passedWithMoreMemory":"inconclusive";
    if (assessment!==m.assessment) throw Error("Inconsistent memory assessment");
  }
  const expected=incomplete?"unverified":a.status==="failed" || b.status==="failed"?"failed":"passed";
  if (r.status!==expected) throw Error("Inconsistent comparison status");
}

const observation=z.strictObject({
  status,state:selectedFile.shape.diagnostics.shape.state,trial:selectedFile.shape.first,
  failures:selectedFile.shape.diagnostics.shape.failures,lines:selectedFile.shape.diagnostics.shape.lines,
});
function observe(f:File["before"]) {
  const {state,failures,lines}=f.diagnostics;
  return {status:f.status,state,trial:state==="repeated"?f.first:null,failures,lines};
}
const advice=z.strictObject({
  reason:z.enum(["slow-tests","helper-recovery","memory-recovery","memory-pressure","incomparable","new-failures","failure-location-changed","persistent-failures",
    "changed-outcome","lost-coverage","skipped","new-coverage","candidate-failed","missed-regression","regression-detected","unconfirmed-failure"]),
  previousLine:line.optional(),line:count.positive().optional(),lineCases:count.positive().optional(),side:z.literal("head").optional(),
  suggestion:z.string(),verify:z.string(),cases:count.positive().optional(),
}).optional();

function guidance(r:Receipt,f:File):z.infer<typeof advice> {
  const result=baseGuidance(r,f);
  if (!result || !("pytestRange" in r) || !r.pytestRange) return result;
  const {firstLine,lastLine}=r.pytestRange;
  const suggestion=f.transitions || result.reason==="memory-pressure"?result.suggestion:
    "Check the full collection ID, selected lines, prerequisites and guest deadline before comparing outcomes.";
  return {...result,suggestion:"Selected pytest lines "+firstLine+"–"+lastLine+" only. "+suggestion,
    verify:result.verify+" Run the whole file separately before claiming full coverage."};
}

function baseGuidance(r:Receipt,f:File):z.infer<typeof advice> {
  const t=f.transitions;
  const verify="Repeat both controls twice at the same commit and compare test identities before changing assertions.";
  if (r.kind==="pythonTimingComparison" && r.timing.lines && r.before.status!=="failed") {
    const slowest=r.timing.lines.reduce((a,b)=>Math.min(...a.ms)>=Math.min(...b.ms)?a:b);
    if (Math.min(...slowest.ms)>=1000) return {
      reason:"slow-tests",line:slowest.line,lineCases:slowest.cases,cases:slowest.cases,side:"head",
      suggestion:"Cases at this line took "+slowest.ms[0]+" and "+slowest.ms[1]+
        " ms in the two longer runs. Check setup, waits and subprocess cleanup. Timing alone cannot explain a missing result.",
      verify:"Repeat the same selection twice at the original "+r.timing.baselineSeconds+
        " second limit. Preserve test identities and assertions."};
  }
  if (r.kind==="pythonMemoryComparison") {
    const m=r.memory;
    if (m.assessment==="passedWithMoreMemory") return {
      reason:"memory-recovery",cases:t!.fromFailed.passed,
      suggestion:"Profile peak memory and subprocess lifetimes. The same suite passed at "+m.after.limitMiB+
        " MiB after repeated kills at 512 MiB. Keep the original failure visible.",verify};
    if (r.before.status==="failed" && m.before.events.every(e=>e==="oomKill") &&
        m.after.events.every(e=>e==="quiet") && f.after.diagnostics.state==="incomplete") {
      const narrow=r.framework==="pytest" && !r.pytestRange && f.before.first!.collected>1;
      return {reason:"memory-pressure",
        suggestion:"Both 512 MiB runs recorded memory kills. The "+m.after.limitMiB+
          " MiB runs had quiet counters but incomplete test evidence. Check the guest deadline and subprocess exits."+
          (narrow?" Ask the operator to isolate each failing pytest case with --pytest-range and the original full-file --pytest-suite-id.":""),
        verify};
    }
    if ([m.before,m.after].some(g=>g.events.every(e=>e==="oomKill"))) return {
      reason:"memory-pressure",suggestion:"Inspect the limit and process memory in each guest. Repeated kills cannot identify the affected process or establish a cause.",verify};
    if (r.status==="unverified" && [m.before,m.after].some(g=>g.events.some(e=>e!=="quiet")))
      return {reason:"incomparable",suggestion:"Check local cgroup v2 support, memory limits and repeatability before interpreting the comparison.",verify};
  }
  if (!t) return {reason:"incomparable",suggestion:"Check collection, skipped cases and the minimum test count before comparing outcomes.",verify};
  if (t.fromPassed.failed+t.fromSkipped.failed) return {
    reason:"new-failures",cases:t.fromPassed.failed+t.fromSkipped.failed,
    suggestion:"Reproduce newly failing cases. Check changed runtime prerequisites and distinguish previous skips from previous passes.",verify};
  // The transition and both repeated collections must identify one common
  // failure. Aggregate locations cannot pair individual cases in a larger set.
  if (t.fromFailed.failed===1 && f.before.first?.failed===1 && f.after.first?.failed===1) {
    const location=(side:File["before"])=>{
      const lines=side.diagnostics.lines;
      return lines?.length===1 && lines[0]?.count===1?lines[0].line:undefined;
    };
    const previousLine=location(f.before),line=location(f.after);
    if (previousLine && line && previousLine!==line) return {
      reason:"failure-location-changed",cases:1,lineCases:1,side:"head",previousLine,line,
      suggestion:"The same case still failed. Compare the earlier failure at line "+previousLine+
        " with line "+line+" under the second setting. Check both paths before inferring a cause.",verify};
  }
  if (t.fromFailed.failed) return {reason:"persistent-failures",cases:t.fromFailed.failed,
    suggestion:"Check shared prerequisites and reproduce the failures at the reported test locations under both settings.",verify};
  if (t.fromFailed.skipped+t.fromPassed.skipped) return {
    reason:"lost-coverage",cases:t.fromFailed.skipped+t.fromPassed.skipped,
    suggestion:"Restore the missing coverage and check skip conditions before drawing conclusions.",verify};
  if (r.kind==="pythonHelperComparison" && r.status==="failed" && f.after.status==="passed" && t.fromFailed.passed) {
    const lines=f.before.diagnostics.lines;
    return {reason:"helper-recovery",cases:t.fromFailed.passed,
      ...(lines?.length===1 && lines[0]?.line && lines[0].count===t.fromFailed.passed
        ?{line:lines[0].line,lineCases:lines[0].count,side:"head" as const}:{}),
      suggestion:"Inspect temporary programs created by the failing tests. They passed when the temporary directory allowed execution. Preserve the restricted failure and check helper setup before changing assertions.",
      verify:"Reproduce both mount modes in isolated CI at this commit. Check helper startup independently. Keep the default sandbox restrictions."};
  }
  if (t.fromFailed.passed) return {reason:"changed-outcome",cases:t.fromFailed.passed,
    suggestion:"Investigate why the same tests pass under the second setting. Preserve the baseline failure.",verify};
  if (t.fromSkipped.skipped) return {reason:"skipped",cases:t.fromSkipped.skipped,
    suggestion:"Review shared skip conditions and check required tools in both environments.",verify};
  if (t.fromSkipped.passed) return {reason:"new-coverage",cases:t.fromSkipped.passed,
    suggestion:"Verify which prerequisite enabled skipped cases. Review the image before adopting it.",verify};
}

const summary=z.strictObject({
  reportSha256:digest,comparisonId:digest,kind:z.enum(["pythonImageComparison","pythonMemoryComparison","pythonHelperComparison","pythonTimingComparison"]),
  before:group,after:group,framework:common.framework,minTests:common.minTests,status,
  timing:timing.optional(),helpers:helpers.optional(),memory:memory.optional(),extendedImageCheck:z.boolean().optional(),pytestRange:pytestRange.optional(),
  files:z.array(z.strictObject({test:path,before:observation,after:observation,transitions,advice})).min(1).max(64),
});
const regressionSummary=summary.omit({timing:true,helpers:true,memory:true,extendedImageCheck:true,pytestRange:true}).extend({
  kind:z.literal("pythonRegression"),baseCommit:commitId,baseSnapshotId:digest,baselineWithTestsId:digest,
  behavior:z.literal("unverified"),inputsMatch:z.literal(true),
  files:z.array(z.strictObject({test:path,before:observation,after:observation,outcome,changes:transition,advice})).min(1).max(64),
});
export const pythonComparisons=z.strictObject({
  headCommit:commitId,snapshotId:digest,verifiedPatch:z.literal(false),
  reports:z.array(z.discriminatedUnion("kind",[summary,regressionSummary])).min(1).max(16),
});
export type PythonComparisons=z.infer<typeof pythonComparisons>;

export async function readPythonComparisons(root:string,entries:ReturnType<typeof evidencePins>,
  plan:(paths:string[],head:string)=>Promise<string>,expectedHead?:string,
  review?:(file:string,pin:string,head:string)=>Promise<unknown>):Promise<PythonComparisons> {
  const checks:(()=>Promise<void>)[]=[];
  const paths=new Set<string>(), ids=new Set<string>();
  let head=expectedHead,snapshot:string|undefined,total=0;
  const reports=entries.map(({file,digest})=>{
    const data=readExternal(root,file,digest,1024*1024,true);
    const r=z.union([receipt,regressionReceipt]).parse(data);
    head??=r.headCommit;
    snapshot??=r.snapshotId;
    total+=r.files.length;
    if (r.headCommit!==head || r.snapshotId!==snapshot || ids.has(r.comparisonId) || total>64)
      throw Error("Incompatible comparisons");
    ids.add(r.comparisonId);
    for (const f of r.files) paths.add(f.test);
    const {comparisonId,kind,framework,minTests,status}=r;
    if (kind==="pythonRegression") {
      if (!review) throw Error("Missing regression input check");
      const {before,after}=validateRegression(r);
      const {baseCommit,baseSnapshotId,baselineWithTestsId,behavior}=r;
      checks.push(async()=>{
        const result=inputResult.parse(await review(file,digest,r.headCommit));
        if (result.headCommit!==r.headCommit || result.baseCommit!==baseCommit ||
            result.reportSha256!==digest || result.comparisonId!==comparisonId) throw Error("Regression inputs changed");
      });
      return {reportSha256:digest,comparisonId,kind,before,after,framework,minTests,status,behavior,
        baseCommit,baseSnapshotId,baselineWithTestsId,inputsMatch:true,
        files:r.files.map(f=>({test:f.test,before:observe(f.baseline),after:observe(f.candidate),
          outcome:f.outcome,changes:f.changes,advice:regressionAdvice(f)}))};
    }
    validate(r);
    const {before,after}=r;
    return {reportSha256:digest,comparisonId,kind,before,after,framework,minTests,status,
      ...(r.kind==="pythonMemoryComparison"?{memory:r.memory,pytestRange:r.pytestRange}:
          r.kind==="pythonTimingComparison"?{timing:r.timing}:
          r.kind==="pythonHelperComparison"?{helpers:r.helpers}:
          {extendedImageCheck:r.extendedImageCheck,pytestRange:r.pytestRange}),
      files:r.files.map(f=>({test:f.test,before:observe(f.before),after:observe(f.after),transitions:f.transitions,advice:guidance(r,f)}))};
  });
  // The same file can appear at several limits. Replan it once and never sum cases across controls.
  const tests=planInput.parse({paths:[...paths]}).paths;
  if (!head || await plan(tests,head)!==snapshot) throw Error("Snapshot mismatch");
  for (const check of checks) await check();
  return pythonComparisons.parse({headCommit:head,snapshotId:snapshot,verifiedPatch:false,reports});
}
