import {z} from "zod";
import {isDeepStrictEqual} from "node:util";
import {testImage,deliveredTest,validDeliveredTest} from "./selected.js";
import {readExternal} from "./inbox.js";
import type {Integration} from "./integration.js";
import type {openHandoff} from "./handoff.js";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const factor=z.enum(["image","generatedHelpers","packageFiles","fixture1","fixture2","fixture3","fixture4"]);
const status=z.enum(["observed","unverified"]);
const count=z.number().int().nonnegative();
export const isolationPin=z.strictObject({
  status,factors:z.array(factor).min(1).max(7),receiptSha256:digest,
}).or(z.strictObject({status:z.literal("unverified")}));
const settings=z.strictObject({
  factor,image:testImage,generatedHelpers:z.boolean(),packageFileCount:count.max(32),planSha256:digest,
});
const record=z.strictObject({
  version:z.literal(1),integrationSha256:digest,referenceId:digest,
  trials:z.array(settings.extend({
    result:deliveredTest.extend({selectionId:digest,reportSha256:digest}).nullable(),
  })).min(1).max(7),
});
const lines=deliveredTest.shape.diagnostics.shape.lines.unwrap();
export const isolationSummary=z.strictObject({
  status,test:deliveredTest.shape.test,collected:count.positive(),
  trials:z.array(z.strictObject({factor,failed:count,skipped:count,lines})).max(7),
  unavailable:z.array(factor).max(7),
});
export type Isolation=z.infer<typeof isolationSummary>;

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
  let fixture=0;
  for (const t of r.trials) {
    const {factor:k,result:f}=t;
    const helpers=k==="generatedHelpers",packages=k==="packageFiles";
    if (k.startsWith("fixture")) {
      fixture++;
      if (k!=="fixture"+fixture) throw Error("Invalid fixture position");
    }
    if (plans.has(t.planSha256) || (k==="image")!==(t.image!==reference.image) ||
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
    trials.push({factor:k,failed:a.failed,skipped:a.skipped,lines:f.diagnostics.lines!});
  }
  if (pin.status!==(unavailable.length?"unverified":"observed")) throw Error("Incomplete comparison");
  return isolationSummary.parse({status:pin.status,test:control.test,collected:base.collected,trials,unavailable});
}

export function isolationAdvice(result:Isolation) {
  const labels:Partial<Record<z.infer<typeof factor>,string>>={
    image:"The alternate image",generatedHelpers:"Disabling temporary commands",packageFiles:"Removing package files",
  };
  return result.trials.filter(t=>t.failed || t.skipped).map(t=>{
    const label=labels[t.factor]??"Removing fixture "+t.factor.slice(-1);
    const failures=t.failed+" failure"+(t.failed===1?"":"s");
    const skips=t.skipped+" skip"+(t.skipped===1?"":"s");
    return label+" produced "+[t.failed && failures,t.skipped && skips].filter(Boolean).join(" and ")+".";
  }).join(" ");
}
