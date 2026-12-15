import {z} from "zod";
import {isDeepStrictEqual} from "node:util";
import {testImage,deliveredTest,validDeliveredTest} from "./selected.js";
import {readExternal} from "./inbox.js";
import type {Integration} from "./integration.js";
import type {openHandoff} from "./handoff.js";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const commit=z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const factor=z.enum(["image","generatedHelpers","packageFiles","fixture1","fixture2","fixture3","fixture4",
  "priorShell","priorFixture"]);
const status=z.enum(["observed","unverified"]);
const count=z.number().int().nonnegative();
export const isolationPin=z.strictObject({
  status,factors:z.array(factor).min(1).max(8),receiptSha256:digest,sourceCommit:commit.optional(),
}).or(z.strictObject({status:z.literal("unverified")}));
const settings=z.strictObject({
  factor,sourceCommit:commit.optional(),image:testImage,generatedHelpers:z.boolean(),packageFileCount:count.max(32),planSha256:digest,
});
const record=z.strictObject({
  version:z.literal(1),integrationSha256:digest,referenceId:digest,
  trials:z.array(settings.extend({
    result:deliveredTest.extend({selectionId:digest,reportSha256:digest}).nullable(),
  })).min(1).max(8),
});
const lines=deliveredTest.shape.diagnostics.shape.lines.unwrap();
export const isolationSummary=z.strictObject({
  status,test:deliveredTest.shape.test,collected:count.positive(),
  trials:z.array(z.strictObject({factor,sourceCommit:commit.optional(),failed:count,skipped:count,lines})).max(8),
  unavailable:z.array(factor).max(8),
});
export type Isolation=z.infer<typeof isolationSummary>;

const priorRun=z.strictObject({
  version:z.literal(1),kind:z.literal("inputControl"),headCommit:commit,sourceCommit:commit,
  snapshotId:digest,referenceId:digest,inputRole:z.enum(["shell","fixture"]),
  behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
  result:deliveredTest.extend({selectionId:digest}),
});

// The operator checks both the repeated current selection and the isolated
// result against the already passing integration before making a handoff.
export function validatePrior(raw:unknown,file:{selectionId:string,test:string,suiteId:string,minTests:number},
  head:string,snapshot:string,source:string,shell:boolean) {
  const {code,report:r}=z.strictObject({code:count.max(2),report:priorRun}).parse(raw);
  const f=r.result;
  if (head===source || r.headCommit!==head || r.sourceCommit!==source || r.snapshotId!==snapshot ||
      r.referenceId!==file.selectionId || r.inputRole!==(shell?"shell":"fixture") ||
      f.selectionId===r.referenceId || f.test!==file.test || !validDeliveredTest(f,file.minTests) ||
      f.diagnostics.state!=="repeated" || f.first?.suiteId!==file.suiteId || f.first.collected!==file.minTests ||
      code!==({passed:0,failed:1,unverified:2})[f.status]) throw Error("Inconsistent prior input comparison");
  return f;
}

// The primary receipt already binds the project, generation, snapshot and
// expected collection. A counterfactual never replaces the primary verdict.
export function readIsolation(root:string,h:ReturnType<typeof openHandoff>,integration:Integration) {
  const pin=h.entry.isolation;
  if (!pin || !("receiptSha256" in pin) || integration.status!=="passed") throw Error("Missing control");
  const r=record.parse(readExternal(root,h.isolation,pin.receiptSha256,65536,true));
  const reference=integration.reports.find(f=>f.selectionId===r.referenceId);
  const control=reference?.files[0],base=control?.observation;
  if (!reference || !control || !base || r.integrationSha256!==h.entry.integration?.receiptSha256 ||
      new Set(pin.factors).size!==pin.factors.length || !isDeepStrictEqual(pin.factors,r.trials.map(t=>t.factor)))
    throw Error("Mismatched isolation scope");
  const plans=new Set([integration.planSha256]),ids=new Set(integration.reports.map(f=>f.selectionId));
  const reports=new Set(integration.reports.map(f=>f.reportSha256));
  const trials:Isolation["trials"]=[],unavailable:Isolation["unavailable"]=[];
  const prior=r.trials.filter(t=>t.factor.startsWith("prior"));
  if (prior.length>1 || !!pin.sourceCommit!==!!prior.length || pin.sourceCommit===h.entry.head ||
      prior[0]?.sourceCommit!==pin.sourceCommit) throw Error("Invalid input source");
  let fixture=0;
  for (const t of r.trials) {
    const {factor:k,result:f}=t;
    const helpers=k==="generatedHelpers",packages=k==="packageFiles";
    if (k.startsWith("fixture")) {
      fixture++;
      if (k!=="fixture"+fixture) throw Error("Invalid fixture position");
    }
    if ((!k.startsWith("prior") && t.sourceCommit!==undefined) || plans.has(t.planSha256) || (k==="image")!==(t.image!==reference.image) ||
        (helpers && !reference.generatedHelpers) || (packages && !reference.packageFileCount) ||
        t.generatedHelpers!==(!helpers && !!reference.generatedHelpers) ||
        t.packageFileCount!==(packages?0:reference.packageFileCount)) throw Error("Invalid intervention");
    plans.add(t.planSha256);
    if (!f) { unavailable.push(k); continue; }
    const a=f.first;
    if (ids.has(f.selectionId) || reports.has(f.reportSha256) || f.test!==control.test ||
        !validDeliveredTest(f,reference.minTests) || f.diagnostics.state!=="repeated" ||
        !a || a.suiteId!==base.suiteId || a.collected!==base.collected) throw Error("Incomparable tests");
    ids.add(f.selectionId);
    reports.add(f.reportSha256);
    trials.push({factor:k,...(t.sourceCommit && {sourceCommit:t.sourceCommit}),failed:a.failed,skipped:a.skipped,lines:f.diagnostics.lines!});
  }
  if (pin.status!==(unavailable.length?"unverified":"observed")) throw Error("Incomplete comparison");
  return isolationSummary.parse({status:pin.status,test:control.test,collected:base.collected,trials,unavailable});
}

export function isolationAdvice(result:Isolation) {
  const labels:Partial<Record<z.infer<typeof factor>,string>>={
    image:"The alternate image",generatedHelpers:"Disabling temporary commands",packageFiles:"Removing package files",
  };
  return result.trials.filter(t=>t.failed || t.skipped).map(t=>{
    const label=t.sourceCommit
      ? "Using the "+(t.factor==="priorShell"?"shell helper":"fixture")+" from "+t.sourceCommit.slice(0,12)
      : labels[t.factor]??"Removing fixture "+t.factor.slice(-1);
    const failures=t.failed+" failure"+(t.failed===1?"":"s");
    const skips=t.skipped+" skip"+(t.skipped===1?"":"s");
    return label+" produced "+[t.failed && failures,t.skipped && skips].filter(Boolean).join(" and ")+".";
  }).join(" ");
}
