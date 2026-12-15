// Validation shared between the operator job and read-only agent inbox.
import type {SelectionBinding} from "./handoff.js";
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {checkedCommand,commandPlan,commandSummary} from "./command.js";
import {checkRust,checkRustPair,followedRustSelection,rustObservations,rustSummary,scheduledRustPair,summarizePair,summarizeRust,type RustApproval,type RustReport} from "./rust.js";
import {commitId} from "./bisect.js";
import {projectName,pull,readExternal,type Brief} from "./inbox.js";
import {checkedReplay,selectedSummary,summarizeSelected,type Selected} from "./selected.js";
import {consistentPlan,path,planReport} from "./trace.js";

const plan=planReport.extend({headCommit:commitId});
export function selectedSnapshot(raw:unknown,head:string,paths:string[]) {
  const p=plan.parse(raw);
  if (p.headCommit!==head || p.unlinked.length || p.tests.length!==paths.length ||
      !p.tests.every(f=>f.requested) || !consistentPlan(p,{paths})) throw Error("Test files changed");
  return p.snapshotId;
}

const changed=z.array(path).max(64);
const behavior=z.enum(["passed","failed","unverified"]);
const scope=z.strictObject({
  version:z.literal(1),repository:projectName,
  id:z.number().int().positive(),head:commitId,base:commitId.optional(),pull:pull.optional(),
  briefAt:z.iso.datetime(),reviewedAt:z.iso.datetime(),generatedAt:z.iso.datetime(),
  approvalSha256:z.string().regex(/^[a-f0-9]{64}$/),behavior,
  code:z.number().int().min(0).max(2),report:z.unknown(),
});
const receipt=scope.extend({
  kind:z.literal("selection"),changedTests:changed,
  replayOriginal:z.literal(true).optional(),compareCases:z.literal(true).optional(),
});
const commandReceipt=scope.extend({kind:z.literal("command")});
const rustReceipt=scope.extend({kind:z.literal("rust"),approvedHead:commitId.optional()});
export const scheduledSelection=z.strictObject({
  changedTests:changed,behavior,results:selectedSummary,
  generatedAt:z.iso.datetime(),reviewedAt:z.iso.datetime(),
});

export function compareSelection(report:Selected,approved:Selected,digest:string,changedTests:string[]) {
  const known=approved.tests.map(f=>f.test);
  changed.parse(changedTests);
  if (!isDeepStrictEqual(changedTests,known.filter(test=>changedTests.includes(test))) ||
      (report.headCommit===approved.headCommit && changedTests.length)) throw Error("Invalid test changes");
  const results=summarizeSelected(report,digest,null,approved);
  if (report.testReplay && changedTests.some(p=>!report.testReplay!.files.includes(p)))
    throw Error("Missing changed test from replay");
  for (const file of results.files) {
    if (changedTests.includes(file.test)) {
      // A repeated failure against the approved assertions can disprove a fix.
      // Keep changed tests ineligible for a scheduled pass even if both versions pass.
      if (file.original?.status==="failed" && report.status==="failed") continue;
      file.change="unverified";
      file.next.unshift(file.original
        ? "Review the changed test against the intended behavior before approving a new baseline."
        : "Review changes to the test itself and rerun the original assertions independently.");
    }
  }
  // A candidate can delete an assertion without changing the collected test IDs.
  const comparable=results.files.every(f=>
    f.change!=="collectionChanged" && f.change!=="unverified");
  const disproved=report.status==="failed" && results.files.some(f=>f.original?.status==="failed");
  const changedInputs=!!report.testReplay?.files.length;
  return {results,behavior:disproved || (comparable && !changedInputs) ? results.status : "unverified" as const};
}

function checkScope(r:z.infer<typeof scope>,b:Brief,digest:string) {
  const times=[r.briefAt,r.reviewedAt,r.generatedAt].map(t=>Date.parse(t));
  const now=Date.now();
  if (r.repository!==b.repository.toLowerCase() || r.head!==b.head || r.briefAt!==b.generatedAt ||
      b.warnings?.length || b.behavior!=="unverified" || b.verdict==="incomplete" ||
      !isDeepStrictEqual(r.pull,b.pull) || (b.pull ? r.id!==b.pull.repositoryId || r.base!==b.base : r.base!==undefined) ||
      r.approvalSha256!==digest ||
      times.some((t,i)=>now-t>7200000 || now-t< -60000 || (i>0 && times[i-1]! > t)))
    throw Error("Mismatched or stale scheduled evidence");
}

// The inbox has the approved CLI plan, never the private example file or socket.
export function readScheduledCommand(root:string,b:Brief,file:string,approval:string,digest:string,id:number) {
  const plan=commandPlan(readExternal(root,approval,digest,65536,"pretty"));
  if (plan.headCommit!==b.head) return undefined;
  const r=commandReceipt.parse(readExternal(root,file,undefined,65536,true));
  checkScope(r,b,digest);
  const run=checkedCommand(r.report,r.code,plan);
  if (r.id!==id || run.behavior!==r.behavior) throw Error("Mismatched command job");
  return commandSummary.parse({headCommit:run.headCommit,snapshotId:run.snapshotId,approvalSha256:digest,
    reviewedAt:r.reviewedAt,generatedAt:r.generatedAt,cases:run.cases,behavior:run.behavior,
    ...(run.version===2 && {generatedFiles:run.generatedFiles}),verifiedPatch:false});
}

const pairObservations=z.strictObject({
  original:rustObservations.extend({behavior}),alternative:rustObservations.extend({behavior}),
  comparison:scheduledRustPair.shape.comparison,
});

function observations(run:RustReport) {
  const {snapshotId,minTests,buildProfile,attempts,reason,ignoredReplay,returnProbe}=run;
  const probe=returnProbe && {lines:returnProbe.lines,attempts:returnProbe.attempts,returnedEarly:returnProbe.returnedEarly};
  return rustObservations.parse({snapshotId,minTests,buildProfile,attempts,reason,ignoredReplay,returnProbe:probe});
}

function restore(approved:RustReport,observed:z.infer<typeof rustObservations>,outcome:RustReport["behavior"]) {
  if (!!observed.ignoredReplay!==!!approved.ignoredReplay || !!observed.returnProbe!==!!approved.returnProbe || observed.buildProfile!==approved.buildProfile)
    throw Error("Different Rust probe or build");
  return {...approved,...observed,behavior:outcome,
    ...(observed.returnProbe && {returnProbe:{...observed.returnProbe,file:approved.returnProbe!.file}})};
}

export function exportRust(raw:unknown,b:Brief,approved:RustApproval,digest:string) {
  const r=rustReceipt.parse(raw);
  checkScope(r,b,digest);
  const origin="original" in approved?approved.original.headCommit:approved.headCommit;
  if (b.pull || r.approvedHead!==(origin===b.head?undefined:origin)) throw Error("Unexpected Rust job");
  if (r.approvedHead) approved=followedRustSelection(r.report,approved,b.head);
  if ("original" in approved) {
    const pair=checkRustPair(r.report,r.code,approved);
    if (r.head!==pair.original.headCommit || r.behavior!==pair.behavior) throw Error("Unexpected comparison");
    const scrub=(run:RustReport)=>({...observations(run),behavior:run.behavior});
    return {...r,report:pairObservations.parse({original:scrub(pair.original),alternative:scrub(pair.alternative),
      comparison:pair.comparison})};
  }
  const run=checkRust(r.report,r.code,approved,true);
  if (r.head!==run.headCommit || r.behavior!==run.behavior) throw Error("Unexpected Rust job");
  return {...r,report:observations(run)};
}

// The caller has already reconstructed the approved Rust plans from local Git.
export function readScheduledRust(root:string,file:string,b:Brief,approved:RustApproval,
  digest:string,canRun:boolean,binding?:SelectionBinding,approvedHead?:string) {
  const pin=binding?.entry.rust;
  const sha=pin && "receiptSha256" in pin ? pin.receiptSha256 : undefined;
  if (binding && !sha) throw Error("Missing Rust pin");
  const r=rustReceipt.parse(readExternal(root,file,sha,binding?65536:2*1024*1024,true));
  checkScope(r,b,digest);
  if (r.approvedHead!==approvedHead || approvedHead===b.head) throw Error("Different Rust approval");
  if (binding && (!pin || !("approvalSha256" in pin) || pin.approvedHead!==approvedHead ||
      pin.approvalSha256!==digest || binding.entry.id!==r.id ||
      r.behavior!==pin.behavior || Date.parse(r.generatedAt)>binding.end)) throw Error("Rust job outside handoff");
  const times={reviewedAt:r.reviewedAt,generatedAt:r.generatedAt,...(approvedHead && {approvedHead})};
  if ("original" in approved) {
    if (binding) {
      const o=pairObservations.parse(r.report);
      r.report={...approved,behavior:r.behavior,comparison:o.comparison,
        original:restore(approved.original,o.original,o.original.behavior),
        alternative:restore(approved.alternative,o.alternative,o.alternative.behavior)};
    }
    const result=checkRustPair(r.report,r.code,approved);
    if (result.original.headCommit!==b.head || r.behavior!==result.behavior) throw Error("Mismatched comparison");
    return scheduledRustPair.parse({...summarizePair(result,digest,times),source:"scheduled",...times});
  }
  if (binding) r.report=restore(approved,rustObservations.parse(r.report),r.behavior);
  const run=checkRust(r.report,r.code,approved,true);
  if (run.headCommit!==b.head || r.behavior!==run.behavior) throw Error("Mismatched Rust job");
  return rustSummary.parse({...summarizeRust(run,digest,canRun),source:"scheduled",...times});
}

export async function readScheduledSelection(root:string,file:string,b:Brief,approved:Selected,
  digest:string,snapshotFor:(report:Selected,head:string)=>Promise<string>,binding?:SelectionBinding) {
  const pin=binding?.entry.selection;
  if (binding && (!pin?.receiptSha256 || pin.approvalSha256!==digest)) throw Error("Missing selection pin");
  const r=receipt.parse(readExternal(root,file,pin?.receiptSha256,2*1024*1024,true));
  if (binding && (r.id!==binding.entry.id || r.behavior!==pin?.behavior || !r.replayOriginal ||
      r.compareCases!==pin.compareCases || r.changedTests.length!==pin.changedTestFiles ||
      approved.tests.length!==pin.files || Date.parse(r.generatedAt)>binding.end))
    throw Error("Selection outside handoff");
  checkScope(r,b,digest);
  if (approved.backend!=="docker") throw Error("Unexpected selection backend");
  const saved=await snapshotFor(approved,approved.headCommit);
  if (saved!==approved.snapshotId) throw Error("Wrong baseline");
  const snapshot=r.head===approved.headCommit?saved:await snapshotFor(approved,r.head);
  if (r.compareCases && !r.replayOriginal) throw Error("Case comparison requires original replay");
  const run=checkedReplay(r.report,r.code,approved,r.head,snapshot,undefined,r.compareCases?"cases":r.replayOriginal);
  const result=compareSelection(run,approved,digest,r.changedTests);
  if (result.behavior!==r.behavior) throw Error("Invalid selection outcome");
  return scheduledSelection.parse({...result,changedTests:r.changedTests,generatedAt:r.generatedAt,reviewedAt:r.reviewedAt});
}
