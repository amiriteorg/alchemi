// Approvals cover the entire Rust CLI report. Private harness signatures
// stay in the CLI, so counts alone can never upgrade an inconclusive run.
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const path=z.string().min(1).max(4096).regex(/^[^\x00-\x1f\x7f]+$/);
const count=z.number().int().min(0).max(10000);
const lines=z.array(z.number().int().positive()).max(128);
const complete=z.strictObject({
  stage:z.literal("complete"),harnesses:count.min(1).max(64),passed:count,failed:count,ignored:count,
}).refine(a=>a.passed+a.failed+a.ignored<=10000);
const limitMiB=z.union([z.literal(2048),z.literal(6144)]);
const spaceMiB=z.union([z.literal(1024),z.literal(3072)]);
const build=z.strictObject({stage:z.literal("buildUnavailable"),oomLimitMiB:limitMiB.optional(),
  lowSpaceLimitMiB:spaceMiB.optional()});
const unavailable=z.enum(["collectionUnavailable","executionUnavailable","runnerUnavailable"]);
const limitSeconds=z.union([z.literal(60),z.literal(240)]);
const deadline=z.strictObject({stage:z.literal("runnerDeadline"),limitSeconds});
const attempts=z.array(z.union([complete,build,deadline,z.strictObject({stage:unavailable})])).max(2);
const phase=z.enum(["original","returnProbe","ignoredReplay"]);
const runnerDeadline=z.strictObject({phase,limitSeconds});
const buildOom=z.strictObject({phase,limitMiB});
const buildLowSpace=buildOom.extend({limitMiB:spaceMiB});
const guidance={
  notRun:"This is a plan. Review the inputs and run the pinned snapshot in isolation.",
  repeatedPass:"Only the selected tests passed on this commit. Check coverage before relying on them.",
  testFailure:"Reproduce the failing harness in isolation. Keep its original assertions when checking a fix.",
  ignoredTests:"Review prerequisites before approving a separate --check-ignored plan.",
  ignoredReplayFailure:"Reproduce the expanded suite twice. Keep the original assertions and check prerequisites before changing tests.",
  insufficientTests:"Check test discovery and feature selection against the approved minimum.",
  inconsistentRuns:"Reproduce both runs under the same image and investigate differences in collection or outcomes.",
  buildUnavailable:"Check the compiler and frozen dependency cache in the approved image.",
  collectionUnavailable:"Check native test discovery and harness compatibility in isolation.",
  executionUnavailable:"Check harness execution, time limits and guest resources.",
  runnerUnavailable:"Check the isolated runner and approved image before retrying.",
  runnerDeadline:"Check runner startup, compilation, discovery and test duration in isolation.",
  returnProbeIncomplete:"Check the instrumented build and repeat both pairs before drawing conclusions about test guards.",
  earlyReturnObserved:"Inspect the opening guards at the reported lines. Restore their prerequisites and verify that the assertions run.",
};
const status=z.enum(["passed","failed","unverified"]);
const report=z.strictObject({
  version:z.literal(1),headCommit:z.string().regex(/^(?!0+$)(?:[a-f0-9]{40}|[a-f0-9]{64})$/),
  snapshotId:digest,image:z.string().regex(/^sha256:[a-f0-9]{64}$/),
  package:z.string().regex(/^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$/).nullable(),standalone:path.nullable(),
  minTests:count.positive(),buildProfile:z.enum(["large","lean","release"]).optional(),
  inputs:z.array(path).min(1).max(1000),fixtures:z.record(path,digest).optional(),
  ignoredReplay:z.strictObject({status:z.enum(["notRun","inconclusive","passed","failed"]),attempts}).optional(),
  returnProbe:z.strictObject({file:path,lines:lines.min(1),attempts,returnedEarly:lines}).optional(),
  attempts,behavior:status,reason:z.enum(Object.keys(guidance) as (keyof typeof guidance)[]),
});
export type RustReport=z.infer<typeof report>;
// The reader supplies the selection and file names from its own approval.
export const rustObservations=report.pick({snapshotId:true,minTests:true,buildProfile:true,
  attempts:true,ignoredReplay:true,reason:true}).extend({
  returnProbe:report.shape.returnProbe.unwrap().omit({file:true}).optional(),
});
export const rustSummary=z.strictObject({
  ...report.pick({headCommit:true,snapshotId:true,image:true,package:true,standalone:true,minTests:true,
    buildProfile:true,ignoredReplay:true,behavior:true,reason:true}).shape,
  approvedHead:report.shape.headCommit.optional(),approvalSha256:digest,source:z.enum(["approved","recheck","scheduled"]),canRecheck:z.boolean(),
  reviewedAt:z.iso.datetime().optional(),generatedAt:z.iso.datetime().optional(),
  inputs:count,fixtures:count,observed:complete.optional(),
  probe:z.strictObject({file:path,guards:count,returnedEarly:lines}).optional(),
  buildOom:buildOom.optional(),buildLowSpace:buildLowSpace.optional(),runnerDeadline:runnerDeadline.optional(),
  nextStep:z.string(),verifiedPatch:z.literal(false),
});

function check(ok:boolean) {
  if (!ok) throw Error("Inconsistent Rust evidence");
}

function outcome(pair:RustReport["attempts"],minimum:number) {
  const [a,b]=pair;
  if (!a) return "notRun";
  check(!!b);
  if (a.stage==="buildUnavailable" && b?.stage===a.stage) return a.stage;
  if (!isDeepStrictEqual(a,b)) return "inconsistentRuns";
  if (a.stage!=="complete") return a.stage;
  if (a.failed) return "testFailure";
  if (a.ignored) return "ignoredTests";
  return a.passed<minimum?"insufficientTests":"repeatedPass";
}

export function parseRust(raw:unknown) {
  const r=report.parse(raw), p=r.returnProbe, replay=r.ignoredReplay;
  check((r.package===null)!==(r.standalone===null) && (!r.buildProfile || !!r.package) && Object.keys(r.fixtures??{}).length<=32);
  for (const a of [...r.attempts,...(p?.attempts??[]),...(replay?.attempts??[])]) {
    if (a.stage==="runnerDeadline") check(a.limitSeconds===(r.buildProfile?240:60));
    if (a.stage==="buildUnavailable" && a.oomLimitMiB!==undefined)
      check(a.oomLimitMiB===(r.buildProfile?6144:2048));
    if (a.stage==="buildUnavailable" && a.lowSpaceLimitMiB!==undefined)
      check(a.lowSpaceLimitMiB===(r.buildProfile?3072:1024));
  }
  let reason:RustReport["reason"]=outcome(r.attempts,r.minTests);
  // Matching public counts may conceal divergent names or outcomes.
  if (r.reason==="inconsistentRuns" && r.attempts[0]?.stage==="complete") reason=r.reason;
  if (replay) {
    check(!p);
    if (reason!=="ignoredTests") check(replay.status==="notRun" && !replay.attempts.length);
    else {
      check(replay.attempts.length===2 && replay.status!=="notRun");
      if (replay.status!=="inconclusive") {
        const base=r.attempts[0], expanded=replay.attempts[0];
        check(base?.stage==="complete" && expanded?.stage==="complete" && !expanded.ignored &&
          expanded.harnesses===base.harnesses && expanded.passed+expanded.failed===base.passed+base.ignored &&
          outcome(replay.attempts,r.minTests)===(replay.status==="passed"?"repeatedPass":"testFailure"));
        if (replay.status==="failed") reason="ignoredReplayFailure";
      }
    }
  }
  if (p) {
    check(p.attempts.length!==1 && new Set(p.lines).size===p.lines.length &&
      isDeepStrictEqual(p.lines.filter(n=>p.returnedEarly.includes(n)),p.returnedEarly));
    if (reason!=="repeatedPass") check(!p.attempts.length && !p.returnedEarly.length);
    else if (r.reason==="returnProbeIncomplete") {
      check(!p.returnedEarly.length && p.attempts.length===2);
      reason=r.reason;
    } else {
      const first=r.attempts[0];
      check(first?.stage==="complete" && p.lines.length<=first.passed && isDeepStrictEqual(r.attempts,p.attempts));
      if (p.returnedEarly.length) reason="earlyReturnObserved";
    }
  }
  check(r.reason===reason && r.behavior===(reason==="repeatedPass"?"passed":(reason==="testFailure" || reason==="ignoredReplayFailure")?"failed":"unverified"));
  return r;
}

function plan(r:RustReport) {
  const {attempts,reason,behavior,returnProbe,ignoredReplay,...selection}=r;
  return {...selection,attempts:[],reason:"notRun",behavior:"unverified",
    ...(ignoredReplay && {ignoredReplay:{status:"notRun",attempts:[]}}),
    ...(returnProbe && {returnProbe:{...returnProbe,attempts:[],returnedEarly:[]}})};
}

export function checkRust(raw:unknown,code:number,approved:RustReport,run:boolean) {
  const r=parseRust(raw);
  check(isDeepStrictEqual(plan(approved),plan(r)));
  if (run) check(r.attempts.length===2 && code===({passed:0,failed:1,unverified:2})[r.behavior]);
  else check(code===0 && r.reason==="notRun");
  return run?r:approved;
}

export function rustInvocation(root:string,r:RustReport,socket?:string,followHead?:string) {
  check(followHead===undefined || socket===undefined);
  const args=["rust-test",root,"--head",r.headCommit,"--sandbox-image",r.image,"--min-tests",String(r.minTests),
    "--snapshot",r.snapshotId,r.package?"--package="+r.package:"--standalone="+r.standalone];
  if (r.buildProfile) args.push("--"+r.buildProfile+"-build");
  if (r.ignoredReplay) args.push("--check-ignored");
  if (r.returnProbe) args.push("--probe-returns="+r.returnProbe.file);
  for (const [file,hash] of Object.entries(r.fixtures??{})) args.push("--fixture="+file+"="+hash);
  if (socket) args.push("--docker-socket",socket);
  else args.push("--plan");
  if (followHead!==undefined) args.push("--follow-head",followHead);
  const seconds=(r.buildProfile?240:60)*(r.returnProbe || r.ignoredReplay?4:2)+60;
  return {args,timeout:socket?seconds*1000:60_000,allowReport:!!socket};
}

// A failed original pair and a failed instrumented pair are separate observations.
export function buildObservations(r:RustReport):{
  buildOom?:z.infer<typeof buildOom>,buildLowSpace?:z.infer<typeof buildLowSpace>,
  runnerDeadline?:z.infer<typeof runnerDeadline>
} {
  const phase=r.reason==="returnProbeIncomplete"?"returnProbe":r.ignoredReplay?.attempts.length?"ignoredReplay":"original";
  const [a,b]=phase==="original"?r.attempts:r[phase]?.attempts??[];
  if (a?.stage==="runnerDeadline" && b?.stage===a.stage && a.limitSeconds===b.limitSeconds)
    return {runnerDeadline:{phase,limitSeconds:a.limitSeconds}};
  if (a?.stage!=="buildUnavailable" || b?.stage!==a.stage) return {};
  return {
    ...(a.oomLimitMiB && a.oomLimitMiB===b.oomLimitMiB && {buildOom:{phase,limitMiB:a.oomLimitMiB}}),
    ...(a.lowSpaceLimitMiB && a.lowSpaceLimitMiB===b.lowSpaceLimitMiB &&
      {buildLowSpace:{phase,limitMiB:a.lowSpaceLimitMiB}}),
  };
}

// Existing scheduled workers can continue reading memory evidence during an upgrade.
export function repeatedBuildOom(r:RustReport) {
  return buildObservations(r).buildOom;
}

function buildLabel(phase:z.infer<typeof buildOom>["phase"]) {
  return phase==="returnProbe"?"instrumented builds":phase==="ignoredReplay"?"replay builds":"builds";
}

function memoryGuidance(r:RustReport,oom:z.infer<typeof buildOom>) {
  const phase=buildLabel(oom.phase);
  const action=r.package && !r.buildProfile
    ? "Review a separate --large-build plan before retrying."
    : r.buildProfile==="large"
    ? "Review a separate --lean-build plan for the same memory limit with one Cargo job and reduced optimization."
    : "Profile peak build memory in isolation and review the build inputs before retrying.";
  return `Both ${phase} recorded an out-of-memory kill at the ${oom.limitMiB/1024} GiB guest limit. ${action}`;
}

export function summarizeRust(r:RustReport,approvalSha256:string,canRecheck:boolean,recheck=false) {
  const {headCommit,snapshotId,image,buildProfile,minTests,standalone,behavior,reason,returnProbe:p}=r;
  const first=r.attempts[0],observations=buildObservations(r);
  const {buildOom:oom,buildLowSpace:space,runnerDeadline:timeout}=observations;
  const run=timeout?.phase==="returnProbe"?"instrumented":timeout?.phase==="ignoredReplay"?"expanded":"original";
  const advice=[
    timeout && `Both ${run} runs reached the ${timeout.limitSeconds}-second host deadline. ${guidance.runnerDeadline}`,
    oom && memoryGuidance(r,oom),
    oom?.phase==="original" && buildProfile==="lean" &&
      "Ask the operator to review a separate rust-check --plan for compiler diagnostics. Test execution still needs rust-test.",
    space && `Both failed ${buildLabel(space.phase)} left at most 1% free on the ${space.limitMiB/1024} GiB build volume. Check artifact sizes and dependency features in isolation before changing the approved plan.`,
  ].filter(Boolean);
  const nextStep=advice.length?advice.join(" "):
    r.ignoredReplay?.status==="passed"?"The expanded suite passed twice. Review why the default suite still skips tests.":
    r.ignoredReplay?.status==="inconclusive"?"Check the expanded collection, prerequisites and minimum. Repeat both pairs in fresh guests.":
    guidance[reason];
  return rustSummary.parse({headCommit,snapshotId,image,buildProfile,minTests,standalone,package:r.package,
    behavior,reason,approvalSha256,source:recheck?"recheck":"approved",canRecheck,
    observed:first?.stage==="complete" && reason!=="inconsistentRuns"?first:undefined,
    inputs:r.inputs.length,fixtures:Object.keys(r.fixtures??{}).length,
    probe:p?{file:p.file,guards:p.lines.length,returnedEarly:p.returnedEarly}:undefined,
    ...(r.ignoredReplay && {ignoredReplay:r.ignoredReplay}),
    ...observations,nextStep,verifiedPatch:false});
}

const guardChanges=z.discriminatedUnion("status",[
  z.strictObject({status:z.literal("matched"),newlyReached:lines,newlySkipped:lines,stillSkipped:lines}),
  z.strictObject({status:z.literal("differentSuite")}),
  z.strictObject({status:z.literal("inconclusive")}),
]);
const pair=z.strictObject({
  version:z.literal(1),kind:z.literal("rustGuardComparison"),original:report,alternative:report,
  behavior:status,comparison:guardChanges,verifiedPatch:z.literal(false),
});
export const rustComparisonSummary=pair.pick({behavior:true,comparison:true,verifiedPatch:true}).extend({
  approvalSha256:digest,original:rustSummary,alternative:rustSummary,nextStep:z.string(),
});

const pairPlan=pair.extend({comparison:z.strictObject({status:z.literal("notRun")}),behavior:z.literal("unverified")});
export type RustApproval=RustReport | z.infer<typeof pairPlan>;
export const scheduledRustPair=rustComparisonSummary.extend({
  approvedHead:report.shape.headCommit.optional(),source:z.literal("scheduled"),reviewedAt:z.iso.datetime(),generatedAt:z.iso.datetime(),
});

function sameSelection(a:RustReport,b:RustReport) {
  check(!!a.returnProbe && !!b.returnProbe && a.image!==b.image && a.snapshotId!==b.snapshotId &&
    isDeepStrictEqual({...plan(a),image:b.image,snapshotId:b.snapshotId},plan(b)));
}

export function parseRustApproval(raw:unknown):RustApproval {
  if (!raw || typeof raw!=="object" || !("kind" in raw)) {
    const single=parseRust(raw);
    check(Buffer.byteLength(JSON.stringify(raw,null,2)+"\n")<=1024*1024);
    return single;
  }
  const approved=pairPlan.parse(raw);
  for (const r of [approved.original,approved.alternative]) check(parseRust(r).reason==="notRun");
  sameSelection(approved.original,approved.alternative);
  return approved;
}

// Git content equality is established by the CLI. Keep every other approval
// field fixed, including both image IDs and the exact set of probe lines.
export function followedRustPlan(raw:unknown,approved:RustApproval,target:string) {
  const current=parseRustApproval(raw);
  function side(before:RustReport,after:RustReport) {
    check(before.reason==="notRun" && before.headCommit!==target && before.snapshotId!==after.snapshotId &&
      isDeepStrictEqual({...before,headCommit:target,snapshotId:after.snapshotId},after));
  }
  if ("original" in current && "original" in approved) {
    side(approved.original,current.original);
    side(approved.alternative,current.alternative);
  } else if (!("original" in current) && !("original" in approved)) side(approved,current);
  else throw Error("Different Rust plan type");
  return current;
}

// Revalidate the selection before removing private input names from a receipt.
export function followedRustSelection(raw:unknown,approved:RustApproval,target:string) {
  if ("original" in approved) {
    const run=pair.parse(raw);
    return followedRustPlan({...approved,original:plan(run.original),alternative:plan(run.alternative)},approved,target);
  }
  return followedRustPlan(plan(parseRust(raw)),approved,target);
}

// Only the CLI has both private harness signatures. Public counts can
// disprove a match but cannot establish one.
function parsePair(raw:unknown) {
  const result=pair.parse(raw);
  const {original:a,alternative:b,behavior,comparison:c}=result;
  for (const r of [a,b]) check(parseRust(r).attempts.length===2);
  sameSelection(a,b);
  const comparable=[a,b].every(r=>r.reason==="repeatedPass" || r.reason==="earlyReturnObserved");
  check(comparable===(c.status!=="inconclusive"));
  if (c.status==="matched") {
    const before=a.returnProbe!.returnedEarly, after=b.returnProbe!.returnedEarly;
    check(isDeepStrictEqual(a.attempts,b.attempts) &&
      isDeepStrictEqual(c.newlyReached,before.filter(n=>!after.includes(n))) &&
      isDeepStrictEqual(c.newlySkipped,after.filter(n=>!before.includes(n))) &&
      isDeepStrictEqual(c.stillSkipped,before.filter(n=>after.includes(n))));
  }
  const failed=a.behavior==="failed" || b.behavior==="failed";
  const passed=c.status==="matched" && a.behavior==="passed" && b.behavior==="passed";
  check(behavior===(failed?"failed":passed?"passed":"unverified"));
  return result;
}

export function checkRustPair(raw:unknown,code:number,approved:z.infer<typeof pairPlan>) {
  const result=parsePair(raw);
  for (const key of ["original","alternative"] as const)
    check(isDeepStrictEqual(plan(result[key]),approved[key]));
  check(code===({passed:0,failed:1,unverified:2})[result.behavior]);
  return result;
}

export function summarizePair(result:z.infer<typeof pair>,approvalSha256:string,
  times?:{reviewedAt:string,generatedAt:string}) {
  const {original:a,alternative:b,behavior,comparison:c}=result;
  const summary=(r:RustReport)=>({...summarizeRust(r,approvalSha256,false),
    ...(times && {source:"scheduled" as const,...times})});
  const original=summary(a),alternative=summary(b);
  const resources=[original,alternative].flatMap((side,index)=>side.buildOom || side.buildLowSpace || side.runnerDeadline?
    [(index===0?"Original":"Alternative")+" image. "+side.nextStep]:[]);
  const nextStep=behavior==="unverified" && resources.length?resources.join(" "):
    c.status==="differentSuite"?"Align test discovery before comparing guard lines.":
    c.status==="inconclusive"?"Check each image’s outcome and repeat the incomplete or failing checks.":
    "Review skipped lines and the prerequisites that differ between images. Reaching a guard’s next statement does not prove later assertions ran.";
  return rustComparisonSummary.parse({approvalSha256,original,alternative,behavior,comparison:c,nextStep,verifiedPatch:false});
}

export async function readRustComparison(raw:unknown,approvalSha256:string,
  reconstruct:(r:RustReport)=>Promise<void>) {
  const result=parsePair(raw);
  await reconstruct(result.original);
  await reconstruct(result.alternative);
  return summarizePair(result,approvalSha256);
}
