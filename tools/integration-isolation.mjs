// Operator-only diagnostic controls. Derive every variant from the approved
// plan, never from a previous run or from data produced by the project.
import {createHash} from "node:crypto";
import {lstatSync,readFileSync} from "node:fs";
import {validatePrior} from "../packages/alchemi-mcp/dist/isolation.js";
import {approveIntegration,runIntegration,runPriorInput,validateIntegration} from "./scheduled-integration.mjs";

const hash=data=>createHash("sha256").update(data).digest("hex");
const encode=data=>Buffer.from(JSON.stringify(data)+"\n");
const requireScope=ok=>{if (!ok) throw Error("Inconsistent isolation scope");};

function readPlan(job,repository,id) {
  const stat=lstatSync(job.plan);
  requireScope(stat.isFile() && stat.uid===process.getuid() && !(stat.mode&0o077) && stat.size<=256*1024);
  return approveIntegration(readFileSync(job.plan),job.sha256,repository,id,job.image,job.generatedHelpers,job.packageFiles);
}

function variants(plan,options) {
  const target=options.test?plan.tests.find(t=>t.test===options.test):plan.tests.length===1 && plan.tests[0];
  requireScope(target);
  const variants=[];
  function change(factor,edit) {
    const p=structuredClone({...plan,tests:[target]});
    edit(p);
    const bytes=encode(p),planSha256=hash(bytes);
    approveIntegration(bytes,planSha256,p.repository,p.id,p.image,p.generatedHelpers,!!p.manifest.packageFiles);
    variants.push({p,settings:{factor,planSha256,image:p.image,generatedHelpers:p.generatedHelpers,
      packageFileCount:Object.keys(p.manifest.packageFiles??{}).length}});
  }
  if (options.image) change("image",p=>p.image=options.image);
  if (options.withoutHelpers) change("generatedHelpers",p=>p.generatedHelpers=false);
  if (options.withoutPackages) change("packageFiles",p=>delete p.manifest.packageFiles);
  options.omitFixtures?.forEach((file,i)=>{
    requireScope(Object.hasOwn(plan.manifest.fixtures,file));
    change("fixture"+(i+1),p=>delete p.manifest.fixtures[file]);
  });
  return {variants,target};
}

function observe(context,p,pin,socket) {
  const runs=runIntegration(context,p,socket);
  const summary=validateIntegration(p,pin,runs);
  if (summary.collectionChanges.length || summary.observedFiles!==1) return null;
  const {reportSha256,selectionId}=summary.reports[0];
  const {test,status,first,second,diagnostics:{state,failures,lines}}=runs[0].report.tests[0];
  return {test,status,first,second,diagnostics:{state,failures,lines},selectionId,reportSha256};
}

// Fetch the second commit only for this comparison. Losing the source
// commit cannot erase an independent trial on the current revision.
async function previous(plan,prior,target,file,socket,analyze) {
  const {manifest,repository,headCommit:head}=plan;
  const shell=Object.hasOwn(manifest.shellSources??{},prior.path);
  const pins=shell?manifest.shellSources:manifest.fixtures;
  requireScope(Object.hasOwn(pins,prior.path) && pins[prior.path]!==prior.sha256 && prior.commit!==head);
  const p={...plan,tests:[target]};
  const settings={factor:shell?"priorShell":"priorFixture",sourceCommit:prior.commit,
    planSha256:hash(encode({plan:p,prior})),image:p.image,generatedHelpers:p.generatedHelpers,
    packageFileCount:Object.keys(manifest.packageFiles??{}).length};
  try {
    const run=await analyze({repository,head,base:prior.commit,env:{PATH:process.env.PATH},
      selected:context=>runPriorInput(context,p,socket,prior)});
    const result=validatePrior(run,file,head,p.snapshotId,prior.commit,shell);
    return {...settings,result:{...result,reportSha256:hash(encode(run.report))}};
  } catch {
    return {...settings,result:null};
  }
}

export async function isolate(p,config,analyze,integration) {
  const job=p.integration,repository=config.owner+"/"+p.name;
  const plan=readPlan(job,repository,p.id);
  const {receipt:base,pin}=integration,head=plan.headCommit;
  requireScope(head===base.head && base.behavior==="passed" && base.planSha256===job.sha256);
  const {variants:jobs,target}=variants(plan,p.isolation);
  const file=base.files.find(f=>f.test===target.test);
  requireScope(file?.status==="passed" && file.first.suiteId===target.suiteId && file.first.collected===target.collected);
  const trials=jobs.length?await analyze({repository,head,base:head,env:{PATH:process.env.PATH},selected:context=>
    jobs.map(({p,settings})=>{
      let result=null;
      try { result=observe(context,p,settings.planSha256,config.socket); }
      catch { /* A missing trial must not erase the other comparisons. */ }
      return {...settings,result};
    })}):[];
  requireScope(Array.isArray(trials) && trials.length===jobs.length);
  const prior=p.isolation.priorInput;
  if (prior) trials.push(await previous(plan,prior,target,file,config.socket,analyze));
  readPlan(job,repository,p.id);
  const receipt={version:1,integrationSha256:pin.receiptSha256,referenceId:file.selectionId,trials};
  const bytes=encode(receipt);
  requireScope(bytes.length<=65536);
  return {receipt,pin:{status:trials.some(t=>!t.result)?"unverified":"observed",
    ...(prior && {sourceCommit:prior.commit}),factors:trials.map(t=>t.factor),receiptSha256:hash(bytes)}};
}
