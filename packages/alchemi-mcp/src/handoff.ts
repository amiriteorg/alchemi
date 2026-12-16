// One operator-supplied default-branch handoff. Resolve the generation once
// per call and never derive a filesystem path from a receipt.
import {createHash} from "node:crypto";
import {lstatSync,realpathSync} from "node:fs";
import {join} from "node:path";
import {z} from "zod";
import {imageIssue,projectName,readBrief,readExternal,type inboxReport} from "./inbox.js";
import type {scheduledSelection} from "./scheduled.js";
import type {inputReview,Selected} from "./selected.js";
import {checkRegression,regressionPin,regressionSummary} from "./regression.js";
import {isolationPin} from "./isolation.js";
import {commitId} from "./bisect.js";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const count=z.number().int().nonnegative();
const positive=count.positive();
const behavior=z.enum(["passed","failed","unverified"]);
const status=z.enum(["gap","detected","unverified"]);
const selection=z.object({
  inputChanges:z.unknown().optional(),behavior,approvalSha256:digest.optional(),receiptSha256:digest.optional(),
  files:positive.max(64).optional(),changedTestFiles:count.max(64).optional(),compareCases:z.literal(true).optional(),
});
const project=z.strictObject({
  repository:projectName,id:positive,head:commitId,behavior,verdict:z.string(),
  total:positive.optional(),failed:count.optional(),reason:z.string().optional(),
  filesSha256:digest.optional(),pythonHintsSha256:digest.optional(),pythonSnapshotId:digest.optional(),
  imageIssue:imageIssue.optional(),
  selection:selection.optional(),
  rust:z.union([
    z.strictObject({behavior:z.literal("unverified"),approvalRequired:z.literal(true).optional()}),
    z.strictObject({behavior,approvalSha256:digest,receiptSha256:digest,approvedHead:commitId.optional()}),
  ]).optional(),
  isolation:isolationPin.optional(),
  integration:z.strictObject({behavior,planSha256:digest.optional(),receiptSha256:digest.optional()}).optional(),
  challenge:z.strictObject({status,regression:regressionPin.optional(),limit:positive.max(6).optional(),selectionId:digest.optional(),
    receiptSha256:digest.optional()}).optional(),
});
const metadata=z.strictObject({
  version:z.literal(1),scope:z.literal("handoff"),generatedAt:z.iso.datetime(),
  embeddedPython:z.boolean(),digests:z.strictObject({brief:digest,tests:digest.nullable()}),
  repositories:z.tuple([project]),exitCode:count.max(2),
});
const heads=z.record(projectName,z.strictObject({id:positive,head:commitId}));
const runnerImages=z.strictObject({version:z.literal(1),summarySha256:digest,issue:imageIssue});

function readRunnerImages(root:string,dir:string,raw:unknown,base?:z.infer<typeof imageIssue>) {
  try {
    const file=join(dir,"metadata","runner-images.json");
    if (!lstatSync(file,{throwIfNoEntry:false})) return;
    const {summarySha256,issue}=runnerImages.parse(readExternal(root,file,undefined,1024,true));
    const prior=base?.roles??[];
    if (summarySha256!==createHash("sha256").update(JSON.stringify(raw)+"\n").digest("hex") ||
        (base && base.status!==issue.status) || new Set(issue.roles).size!==issue.roles.length ||
        issue.roles.length<=prior.length || !prior.every(role=>issue.roles.includes(role))) return;
    return issue;
  } catch { /* Optional evidence cannot invalidate the original handoff. */ }
}

export function openHandoff(root:string,directory:string,repository:string,expectedId?:number) {
  const dir=realpathSync(directory);
  const repo=repository.toLowerCase(),name=repo.split("/")[1]+".json";
  for (const folder of ["metadata","agents","selected","rust","challenges","integrations","regressions","isolation"]) {
    if (lstatSync(join(dir,folder),{throwIfNoEntry:false})?.isSymbolicLink()) throw Error("Unexpected handoff link");
  }
  const meta=(file:string)=>readExternal(root,join(dir,"metadata",file),undefined,65536,true);
  const raw=meta("summary.json"),summary=metadata.parse(raw);
  const [entry]=summary.repositories;
  const target=heads.parse(meta("heads.json"));
  const brief=readBrief(root,join(dir,"agents",name),repo,summary.digests.brief);
  const {id,head,selection,challenge,integration,rust}=entry;
  if (entry.imageIssue) {
    const {roles}=entry.imageIssue;
    const allowed={
      contract:entry.behavior==="unverified" && entry.reason==="review",
      selection:selection?.behavior==="unverified" && !selection.receiptSha256 && !selection.inputChanges,
      integration:integration?.behavior==="unverified" && !integration.receiptSha256,
      isolation:integration?.behavior==="passed" && entry.isolation?.status==="unverified" && !("receiptSha256" in entry.isolation),
      rust:rust?.behavior==="unverified" && !("receiptSha256" in rust) && !rust.approvalRequired,
    };
    if (new Set(roles).size!==roles.length || roles.some(role=>!allowed[role==="comparison"?"rust":role]))
      throw Error("Inconsistent image observation");
  }
  const incomplete=rust?.behavior==="unverified" || entry.isolation?.status==="unverified" || entry.reason!==undefined || selection?.behavior==="unverified" ||
    integration?.behavior==="unverified" || challenge?.status==="unverified" || challenge?.regression?.status==="unverified" ||
    (challenge?.regression?.status==="withheld" && challenge.regression.pytestSuite==="unverified");
  const failed=rust?.behavior==="failed" || entry.behavior==="failed" || entry.verdict==="blocked" || selection?.behavior==="failed" ||
    integration?.behavior==="failed" || challenge?.status==="gap";
  const end=Date.parse(summary.generatedAt),age=Date.now()-end;
  if ((expectedId!==undefined && id!==expectedId) ||
      Object.keys(target).length!==1 || target[repo]?.id!==id || target[repo].head!==head ||
      entry.repository!==repo || brief.head!==head || brief.pull || brief.verdict!==entry.verdict ||
      brief.verdict==="incomplete" || brief.warnings?.length || (challenge && !selection) || (entry.isolation && !integration) ||
      age>7200000 || age< -60000 || Date.parse(brief.generatedAt)>end ||
      summary.exitCode!==(incomplete?2:failed?1:0)) throw Error("Mismatched handoff");
  return {brief,entry,end,runnerImages:readRunnerImages(root,dir,raw,entry.imageIssue),
    tests:{root,file:join(dir,name),binding:{entry,end,sha256:summary.digests.tests}},
    rust:join(dir,"rust",name),integration:join(dir,"integrations",name),selected:join(dir,"selected",name),challenge:join(dir,"challenges",name),
    isolation:join(dir,"isolation",name),regression:join(dir,"regressions",name)};
}
type Handoff=ReturnType<typeof openHandoff>;
export type ContractBinding=Handoff["tests"]["binding"];
export type SelectionBinding=Pick<Handoff,"entry"|"end">;

// Require the validated scheduled results, including the independent Rust
// approval. The optional record cannot explain a missing or invalid receipt.
export function observedImages(h:Handoff,emptyIntegration:boolean,rust:z.infer<typeof inboxReport>["rust"]) {
  const base=h.entry.imageIssue,extra=h.runnerImages;
  if (!extra) return base;
  const scheduled=rust?.source==="scheduled" && rust.behavior==="unverified"?rust:undefined;
  const original=scheduled && "original" in scheduled?scheduled.original:scheduled;
  const alternative=scheduled && "alternative" in scheduled?scheduled.alternative:undefined;
  const allowed={
    integration:emptyIntegration,
    rust:original?.reason==="runnerUnavailable",
    comparison:alternative?.reason==="runnerUnavailable",
  };
  return extra.roles.every(role=>base?.roles.includes(role) ||
    ((role==="integration" || role==="rust" || role==="comparison") && allowed[role]))?extra:base;
}

// A Git change can be mode-only. Name a pin mismatch only if the
// independent static comparison of both commits agrees with the handoff.
export function selectionDrift(h:Handoff,review:z.infer<typeof inputReview>) {
  const pin=h.entry.selection;
  const delta=z.strictObject({changed:positive,total:positive.max(512),baselineCommit:commitId}).parse(pin?.inputChanges);
  const groups=[review.fixtures,review.shellSources,review.imageTools];
  if (review.packageFiles) groups.push(review.packageFiles);
  const changed=groups.reduce((n,g)=>n+g.changed+g.missing+g.invalid,0);
  const total=changed+groups.reduce((n,g)=>n+g.matched,0);
  if (pin?.behavior!=="unverified" || pin.receiptSha256 || review.matches ||
      delta.changed!==changed || delta.total!==total || delta.baselineCommit!==review.baseCommit)
    throw Error("Inconsistent selection input changes");
  return delta;
}

const category=z.enum(["boundary","equality","logic","arithmetic","firstOnly"]);
const suggestions={
  firstOnly:"Assert the complete collection with multiple distinct items, including the last item.",
  boundary:"Test the exact boundary and inputs on both sides.",
  equality:"Assert both matching and non-matching inputs.",
  logic:"Exercise each condition independently and in combination.",
  arithmetic:"Assert the complete result using distinct nonzero operands.",
};
export const witnesses=z.array(z.strictObject({requirement:positive.max(32),case:positive.max(32)})).max(32);
const trial=z.strictObject({
  id:digest,file:z.string().regex(/^[a-zA-Z0-9._/ -]{1,297}\.py$/),
  line:positive,column:positive,kind:category,status,witnesses:witnesses.nullable(),
  testAttemptsPerFile:z.union([z.literal(0),z.literal(2)]),
});
const counts=z.strictObject({available:positive,sampled:positive.max(6),gaps:count,detected:count,unverified:count});
const receipt=z.strictObject({
  version:z.literal(1),repository:projectName,id:positive,head:commitId,contractAt:z.iso.datetime(),selectionSha256:digest,
  report:z.strictObject({
    version:z.literal(1),headCommit:commitId,image:z.string().regex(/^sha256:[a-f0-9]{64}$/),
    reportSha256:digest,specSha256:digest,selectionId:digest,snapshotId:digest,
    baseline:z.strictObject({attempts:z.literal(2),collected:positive,testFiles:positive.max(64),contractCases:positive.max(32)}),
    summary:counts,trials:z.array(trial).min(1).max(6),behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
  }),
});
export const challengeSummary=counts.extend({
  status,contractCases:positive.max(32),regression:regressionSummary.optional(),
  trials:z.array(trial.extend({suggestion:z.string().optional()})).max(6),
});

export function readChallenge(root:string,h:Handoff,inbox:z.infer<typeof inboxReport>,
  approved?:Selected,selected?:z.infer<typeof scheduledSelection>) {
  const {entry}=h, pin=entry.challenge, contract=inbox.scheduled;
  if (!pin?.receiptSha256 || !pin.limit || !contract || contract.behavior!=="passed" ||
      !selected || selected.behavior!=="passed" || selected.changedTests.length ||
      !approved || approved.status!=="passed" || approved.headCommit!==entry.head ||
      approved.selectionId!==pin.selectionId || selected.results.testReplay?.baseCommit!==entry.head ||
      inbox.warnings.includes("stale") || inbox.warnings.includes("clock-skew")) throw Error("Missing challenge controls");
  const c=receipt.parse(readExternal(root,h.challenge,pin.receiptSha256,131072,true));
  const r=c.report,{summary,baseline,trials}=r;
  if (c.repository!==entry.repository || c.id!==entry.id || c.head!==entry.head || c.contractAt!==contract.generatedAt ||
      c.selectionSha256!==entry.selection?.receiptSha256 || r.reportSha256!==entry.selection.approvalSha256 ||
      r.specSha256!==contract.contractSha256 || r.image!==approved.image || r.headCommit!==entry.head ||
      r.selectionId!==approved.selectionId || r.snapshotId!==approved.snapshotId ||
      baseline.collected!==selected.results.collected || baseline.testFiles!==approved.tests.length ||
      (trials.some(t=>t.kind==="firstOnly") && (pin.limit!==1 || summary.available!==1)) ||
      summary.sampled!==trials.length || summary.sampled!==Math.min(pin.limit,summary.available) ||
      new Set(trials.map(t=>t.id)).size!==trials.length ||
      summary.gaps!==trials.filter(t=>t.status==="gap").length ||
      summary.detected!==trials.filter(t=>t.status==="detected").length ||
      summary.unverified!==trials.filter(t=>t.status==="unverified").length ||
      pin.status!==(summary.unverified?"unverified":summary.gaps?"gap":"detected"))
    throw Error("Inconsistent challenge");
  const checked=trials.map(t=>{
    if (t.file.split("/").some(part=>!part || part.startsWith(".") || part.trim()!==part) ||
        t.testAttemptsPerFile!==(t.witnesses?.length?2:0) || (t.status!=="unverified" && !t.witnesses?.length))
      throw Error("Invalid trial");
    const cases=t.witnesses??[];
    if (cases.length>baseline.contractCases) throw Error("Too many witnesses");
    let previous=0;
    for (const {requirement,case:n} of cases) {
      const position=requirement*32+n;
      if (position<=previous || requirement+n-1>baseline.contractCases)
        throw Error("Invalid witness");
      previous=position;
    }
    return t.status==="gap"?{...t,suggestion:suggestions[t.kind]}:t;
  });
  const result=challengeSummary.parse({...summary,status:pin.status,contractCases:baseline.contractCases,trials:checked});
  const regression=pin.regression;
  if (regression?.status==="unverified" && summary.gaps) inbox.warnings.push("regression-unverified");
  else if (regression) {
    try {
      if (regression.status==="unverified") throw Error("Missing test gap");
      const data=readExternal(root,h.regression,regression.receiptSha256,8192,true);
      if (regression.pytestDiscovery && approved.framework!=="pytest") throw Error("Different test framework");
      result.regression=checkRegression(data,r,regression.diffId,approved.tests,regression.pytestDiscovery,regression.pytestSuite).summary;
    } catch { inbox.warnings.push("regression-unavailable"); }
  }
  return result;
}
