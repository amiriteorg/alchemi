// A separately authored execution plan. Never derive it from a test result.
import {createHash} from "node:crypto";
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {evidenceSummary,summarizeEvidence} from "./evidence.js";
import {isolationSummary} from "./isolation.js";
import {projectName,readExternal,type Brief} from "./inbox.js";
import {inputManifest,parseSelected,testImage} from "./selected.js";
import {path,planInput} from "./trace.js";

const digest=z.string().regex(/^[0-9a-f]{64}$/);
const commit=z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const positive=z.number().int().positive();
const planSchema=z.strictObject({
  version:z.literal(1),repository:projectName,id:positive,headCommit:commit,snapshotId:digest,image:testImage,
  framework:z.enum(["unittest","pytest"]),pythonRoot:path.optional(),generatedHelpers:z.boolean(),
  manifest:inputManifest,tests:z.array(z.strictObject({
    test:path.refine(p=>p.endsWith(".py")),suiteId:digest,collected:positive.max(1_000_000),
  })).min(1).max(4),
});
export type IntegrationPlan=z.infer<typeof planSchema>;
const sha=(data:string)=>createHash("sha256").update(data).digest("hex");
const encode=(value:unknown)=>JSON.stringify(value)+"\n";
const requireMatch=(ok:boolean)=>{if (!ok) throw Error("Inconsistent integration scope");};

export function integrationPlan(raw:unknown,pin:string) {
  const bytes=encode(raw);
  requireMatch(Buffer.byteLength(bytes)<=256*1024 && sha(bytes)===pin);
  const p=planSchema.parse(raw);
  requireMatch(isDeepStrictEqual(raw,p) && p.repository===p.repository.toLowerCase());
  planInput.parse({paths:p.tests.map(t=>t.test)});
  // The runner sorts paths, and omits empty optional groups in its report.
  const paths=p.manifest.pythonPaths;
  requireMatch(new Set(paths).size===paths.length && isDeepStrictEqual(paths,
    paths.toSorted((a,b)=>Buffer.compare(Buffer.from(a),Buffer.from(b)))));
  const {imageTools,shellSources,packageFiles,fixtures}=p.manifest;
  const all=[fixtures,imageTools,shellSources,packageFiles].flatMap(g=>Object.keys(g??{}));
  const within=(group:Record<string,string>|undefined,max:number)=>
    !group || (Object.keys(group).length>0 && Object.keys(group).length<=max);
  requireMatch(all.length<=512 && new Set(all).size===all.length &&
    within(imageTools,8) && within(shellSources,32) && within(packageFiles,32));
  return p;
}

const trial=z.strictObject({code:z.number().int().min(0).max(2),report:z.unknown()});
const runs=z.array(trial).min(1).max(4);
export const integrationSummary=evidenceSummary.extend({
  isolation:isolationSummary.optional(),planSha256:digest,collectionChanges:z.array(path).max(4),
});
export type Integration=z.infer<typeof integrationSummary>;

export function validateIntegration(rawPlan:unknown,pin:string,rawRuns:unknown) {
  const p=integrationPlan(rawPlan,pin);
  const results=runs.parse(rawRuns);
  requireMatch(results.length===p.tests.length);
  const collectionChanges:string[]=[];
  const entries=results.map(({code,report},i)=>{
    const expected=p.tests[i]!;
    const r=parseSelected(report);
    const {pythonPaths,fixtures,shellSources,imageTools,packageFiles}=r;
    const manifest={version:1,pythonPaths,fixtures,shellSources,imageTools,packageFiles};
    requireMatch(r.headCommit===p.headCommit && r.snapshotId===p.snapshotId && r.image===p.image &&
      r.backend==="docker" && r.framework===p.framework && r.pythonRoot===p.pythonRoot &&
      !!r.generatedHelpers===p.generatedHelpers && !r.pytestAsyncio && !!r.diagnoseInputs && !!r.failureLines &&
      !r.testReplay && !r.fixtureProbe && r.tests.length===1 && r.tests[0]!.test===expected.test &&
      r.minTests===expected.collected && isDeepStrictEqual(JSON.parse(encode(manifest)),p.manifest) &&
      code===({passed:0,failed:1,unverified:2})[r.status]);
    const file=r.tests[0]!;
    if (file.diagnostics.state==="repeated" &&
        (file.first!.suiteId!==expected.suiteId || file.first!.collected!==expected.collected))
      collectionChanges.push(expected.test);
    return {r,digest:sha(encode(report))};
  });
  const result=summarizeEvidence(entries,p.headCommit);
  return integrationSummary.parse({...result,planSha256:pin,collectionChanges,
    status:collectionChanges.length?"unverified":result.status});
}

const receipt=z.strictObject({
  version:z.literal(1),kind:z.literal("integration"),repository:projectName,id:positive,head:commit,
  generatedAt:z.iso.datetime(),briefAt:z.iso.datetime(),reviewedAt:z.iso.datetime(),
  planSha256:digest,plan:z.unknown(),runs,behavior:integrationSummary.shape.status,
});

export async function readIntegration(root:string,file:string,pin:string,b:Brief,
  plan:(paths:string[],head:string)=>Promise<string>) {
  const record=receipt.parse(readExternal(root,file,undefined,2*1024*1024,true));
  const p=integrationPlan(record.plan,pin);
  const times=[record.briefAt,record.reviewedAt,record.generatedAt].map(t=>Date.parse(t));
  const now=Date.now();
  requireMatch(!b.pull && !b.warnings?.length && b.verdict!=="incomplete" && b.behavior==="unverified" &&
    record.repository===b.repository.toLowerCase() && record.repository===p.repository && record.id===p.id &&
    record.head===b.head && p.headCommit===b.head && record.planSha256===pin && record.briefAt===b.generatedAt &&
    times.every((t,i)=>now-t<=7200000 && t-now<=60000 && (!i || t>=times[i-1]!)));
  const result=validateIntegration(record.plan,pin,record.runs);
  requireMatch(record.behavior===result.status && await plan(p.tests.map(t=>t.test),b.head)===p.snapshotId);
  return result;
}

// Construct a new record from allowed fields. Never forward the private
// approval, input paths, missing input hints or diagnostic prose.
export function exportIntegration(raw:unknown,pin:string) {
  const record=receipt.parse(raw);
  const {plan,runs,repository,id,head,planSha256,behavior,briefAt,reviewedAt,generatedAt}=record;
  const p=integrationPlan(plan,pin);
  const result=validateIntegration(plan,pin,runs);
  requireMatch(repository===p.repository && id===p.id && head===p.headCommit &&
    planSha256===pin && behavior===result.status);
  const files=runs.map(({report},i)=>{
    const {selectionId,minTests,reportSha256}=result.reports[i]!;
    const {test,status,first,second,diagnostics:{state,failures,lines}}=parseSelected(report).tests[0]!;
    return {test,status,first,second,diagnostics:{state,failures,...(lines && {lines})},
      minTests,suiteId:p.tests[i]!.suiteId,selectionId,reportSha256};
  });
  return {version:1,kind:"integration",repository,id,head,planSha256,behavior,briefAt,reviewedAt,generatedAt,
    snapshotId:p.snapshotId,image:p.image,framework:p.framework,generatedHelpers:p.generatedHelpers,
    packageFileCount:Object.keys(p.manifest.packageFiles??{}).length,files};
}
