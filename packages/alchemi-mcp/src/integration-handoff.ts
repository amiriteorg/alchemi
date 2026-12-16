// The operator validates all private job inputs. Recheck the exported
// evidence independently, using local Git and locally defined advice.
import {z} from "zod";
import {commitId} from "./bisect.js";
import {projectName,readExternal} from "./inbox.js";
import {integrationSummary} from "./integration.js";
import {actions,deliveredTest,testImage,validDeliveredTest} from "./selected.js";
import {planInput} from "./trace.js";
import type {openHandoff} from "./handoff.js";

const digest=z.string().regex(/^[a-f0-9]{64}$/);
const behavior=integrationSummary.shape.status;
const record=z.strictObject({
  version:z.literal(1),kind:z.literal("integration"),repository:projectName,id:z.number().int().positive(),
  head:commitId,planSha256:digest,behavior,briefAt:z.iso.datetime(),reviewedAt:z.iso.datetime(),generatedAt:z.iso.datetime(),
  snapshotId:digest,image:testImage,framework:z.enum(["unittest","pytest"]),generatedHelpers:z.boolean(),
  packageFileCount:z.number().int().min(0).max(32),
  files:z.array(deliveredTest.extend({
    minTests:z.number().int().min(1).max(1_000_000),suiteId:digest,selectionId:digest,reportSha256:digest,
  })).min(1).max(4),
});

export async function readIntegrationHandoff(root:string,h:ReturnType<typeof openHandoff>,
  snapshot:(paths:string[],head:string)=>Promise<string>) {
  const pin=h.entry.integration;
  if (!pin?.receiptSha256) throw Error("Integration unavailable");
  const r=record.parse(readExternal(root,h.integration,pin.receiptSha256,131072,true));
  const {files,head,snapshotId,planSha256,framework,image,generatedHelpers,packageFileCount}=r;
  const times=[r.briefAt,r.reviewedAt,r.generatedAt].map(t=>Date.parse(t));
  const now=Date.now();
  if (r.id!==h.entry.id || r.repository!==h.entry.repository || head!==h.entry.head ||
      planSha256!==pin.planSha256 || r.behavior!==pin.behavior || r.briefAt!==h.brief.generatedAt ||
      times.some((t,i)=>now-t>7200000 || t>h.end || (i>0 && t<times[i-1]!)) ||
      new Set(files.map(f=>f.selectionId)).size!==files.length ||
      new Set(files.map(f=>f.reportSha256)).size!==files.length)
    throw Error("Inconsistent integration scope");
  const {paths}=planInput.parse({paths:files.map(f=>f.test)});
  let observedFiles=0,collected=0,failed=0,skipped=0;
  const collectionChanges:string[]=[];
  const reports=files.map(f=>{
    const {test,minTests,selectionId,reportSha256,status,diagnostics:{state,failures,lines}}=f;
    if (!validDeliveredTest(f,minTests)) throw Error("Invalid integration trial");
    const observation=state==="repeated"?f.first:null;
    const next:string[]=[];
    if (observation) {
      observedFiles++;
      collected+=observation.collected;
      failed+=observation.failed;
      skipped+=observation.skipped;
      if (observation.suiteId!==f.suiteId || observation.collected!==minTests) collectionChanges.push(test);
      if (observation.skipped) next.push("Review skip conditions and guest prerequisites.");
      for (const kind of Object.keys(failures) as (keyof typeof actions)[]) next.push(actions[kind]);
    } else next.push("Recheck collection and guest availability in fresh isolated runs.");
    return {minTests,selectionId,reportSha256,status,framework,image,backend:"docker",packageFileCount,
      ...(generatedHelpers && {generatedHelpers}),files:[{test,status,state,observation,failures,next,
        ...(lines && {locations:{commit:head,lines}})}]};
  });
  const status=collectionChanges.length || files.some(f=>f.status==="unverified")?"unverified":failed?"failed":"passed";
  if (status!==r.behavior || await snapshot(paths,head)!==snapshotId) throw Error("Mismatched integration result");
  const integration=integrationSummary.parse({headCommit:head,snapshotId,planSha256,scope:"selected-python",verifiedPatch:false,
    status,observedFiles,collected,passed:collected-failed-skipped,failed,skipped,reportFiles:files.length,reports,collectionChanges});
  return {integration,emptyIntegration:files.every(f=>f.first===null && f.second===null)};
}
