// Recompute one scoped PR. The caller never supplies refs, credentials or commands.
import {createHash} from "node:crypto";
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {item,selectTasks} from "../../../tools/agent-brief.mjs";
import {inboxReport,pull,type Brief} from "./inbox.js";
import {snapshot,measure} from "./inventory.js";
import {consistentPlan,path,planReport,traceReport} from "./trace.js";

const sha=inboxReport.shape.reviewedCommit;
const count=z.number().int().nonnegative();
const bytes=count.max(2*1024*1024);
const detailLimit=20;
const fileLimit=100;
const cursor=z.string().regex(/^[1-9][0-9]{0,4}:[a-f0-9]{64}$/);
const section=z.enum(["findings","growth","tests","changed","dependents"]);
export const prInput=z.strictObject({section:section.optional(),cursor:cursor.optional()});
const change=z.strictObject({file:path,sourceBytes:bytes,unreachedBytes:bytes,
  lostTestPath:z.boolean(),reachedByTest:z.boolean().nullable()});
const embedded=traceReport.shape.embeddedPython.unwrap();
const inspection=z.strictObject({test:path,pathLine:bytes.positive(),parseLine:bytes.positive()});
const references=z.strictObject({file:path,embedded,inspectionCount:count.max(500000),
  inspections:z.array(inspection).max(50)});
const files=z.array(path).max(40000);
const source=snapshot.extend({
  version:z.literal(1),headCommit:sha,
  comparison:snapshot.extend({baseCommit:sha,targetCommit:sha,
    impact:z.strictObject({changed:files,tests:files,dependents:files}),
    growth:z.strictObject({changes:z.array(change).max(20000),hasReach:z.boolean(),
      references:z.array(references).max(10000).nullable()}),
  }),
});
const finding=z.strictObject({file:path.nullable(),line:count.positive().nullable(),
  rule:z.string(),priority:z.enum(["blocker","review"]),side:z.enum(["base","head"]),
  suggestion:z.string(),verify:z.string()});
const lead=z.strictObject({embeddedCount:count,inspectionCount:count,
  embedded:embedded.shape.sites.element.optional(),inspection:inspection.optional()});
const growth=change.extend({file:path.nullable(),references:lead.optional(),suggestion:z.string()});
export const prReport=inboxReport.pick({
  repository:true,reviewedCommit:true,generatedAt:true,verifiedPatch:true,
}).extend({pull,baseCommit:sha,snapshotId:snapshot.shape.snapshotId,
  verdict:snapshot.shape.verdict,behavior:z.literal("unverified"),newBlockers:count,
  totals:z.strictObject({findings:count,growth:count,tests:count,changed:count,dependents:count,
    sourceBytes:count,unreachedBytes:count.nullable(),referencesAvailable:z.boolean()}),
  section,offset:count,nextCursor:cursor.optional(),
  findings:z.array(finding).max(detailLimit),growth:z.array(growth).max(detailLimit),files:z.array(path.nullable()).max(fileLimit),
});

// Use the same path policy as hourly briefs, including for test locations.
function safe(file:string) {
  const name=item({file,rule:"",priority:"review",line:1},"new").file;
  return path.safeParse(name).success?name:null;
}

function checkGrowth(g:z.infer<typeof source>["comparison"]["growth"]) {
  const seen=new Set<string>();
  let sourceBytes=0,unreached=0;
  const hints=new Map<string,z.infer<typeof references>>();
  let index=0;
  for (const c of g.changes) {
    if (seen.has(c.file) || !(c.sourceBytes || c.unreachedBytes) ||
        (!g.hasReach && c.reachedByTest!==null) || (c.unreachedBytes && c.reachedByTest!==false) ||
        (c.lostTestPath && !c.unreachedBytes)) throw Error("Invalid growth");
    seen.add(c.file);
    sourceBytes+=c.sourceBytes;
    unreached+=c.unreachedBytes;
    if (!g.references || !c.unreachedBytes || !c.file.endsWith(".py")) continue;
    const r=g.references[index++];
    if (!r || r.file!==c.file || r.embedded.truncated!==(r.embedded.total>50) ||
        r.embedded.sites.length!==Math.min(r.embedded.total,50) ||
        r.inspections.length!==Math.min(r.inspectionCount,50) ||
        r.inspections.some(s=>s.test===c.file || !s.test.endsWith(".py") || s.parseLine<s.pathLine) ||
        r.embedded.sites.some(s=>s.test===c.file || !s.test.endsWith(".py") || s.importLine<=s.callLine ||
          Math.max(s.callLine,s.importLine,s.launchLine)>2097152))
      throw Error("Invalid references");
    hints.set(c.file,r);
  }
  if (index!==(g.references?.length??0) || sourceBytes>67108864 || unreached>67108864)
    throw Error("Incomplete growth");
  return {sourceBytes,unreachedBytes:g.hasReach?unreached:null,hints};
}

function growthItem(c:z.infer<typeof change>,r?:z.infer<typeof references>) {
  const file=safe(c.file);
  const references=r && file?{embeddedCount:r.embedded.total,inspectionCount:r.inspectionCount,
    embedded:r.embedded.sites.find(s=>safe(s.test)),inspection:r.inspections.find(s=>safe(s.test))}:undefined;
  const suggestion=c.lostTestPath?"Trace the removed import and check that the original assertions still run.":
    c.reachedByTest===null?"Test import analysis is unavailable for this path. Check native tests and run the relevant suite in isolation.":
    r && (r.inspectionCount || r.embedded.total)?"Inspect the indirect test assertions and check the changed behavior in isolation.":
    c.unreachedBytes?"Look for indirect tests before adding a regression case for the changed behavior.":
    "Check for duplicated or generated code and measure the cost of the change.";
  return {...c,file,references,suggestion};
}

export function prPage(b:Brief,query:z.infer<typeof prInput>,raw:unknown,code:number) {
  const report=source.parse(raw),d=report.comparison;
  const full=measure(report),delta=measure(d);
  if (!b.pull || b.behavior!=="unverified" || report.headCommit!==b.head ||
      d.targetCommit!==b.pull.target || d.baseCommit!==b.base || d.baseCommit===b.head ||
      code!==Number(delta.total>0) || b.comparison!==delta.verdict || b.newFindings!==delta.total ||
      b.pull.newBlockers!==delta.blockers || b.verdict!==full.verdict || b.findings!==full.total ||
      b.blockers!==full.blockers || !isDeepStrictEqual(selectTasks(report,d),b.tasks.map(t=>{
        const {suggestion,verify}=item(t,t.scope);
        return {...t,suggestion,verify};
      })))
    throw Error("PR review changed");
  const {hints,...sizes}=checkGrowth(d.growth);
  const section=query.section??"findings";
  const limit=section==="findings" || section==="growth"?detailLimit:fileLimit;
  const totals={findings:delta.total,growth:d.growth.changes.length,tests:d.impact.tests.length,
    changed:d.impact.changed.length,dependents:d.impact.dependents.length,
    ...sizes,referencesAvailable:d.growth.references!==null};
  const offset=query.cursor?Number(query.cursor.split(":")[0]):0;
  const token=(start:number)=>start+":"+createHash("sha256").update(JSON.stringify([
    "pr/v1",b.repository,b.pull,b.generatedAt,report,section,start,
  ])).digest("hex");
  if (query.cursor && (offset%limit || offset>=totals[section] || token(offset)!==query.cursor))
    throw Error("Expired page");
  const end=offset+limit;
  return prReport.parse({
    repository:b.repository,reviewedCommit:b.head,baseCommit:b.base,generatedAt:b.generatedAt,
    verifiedPatch:false,pull:b.pull,snapshotId:d.snapshotId,verdict:delta.verdict,
    behavior:d.behavior,newBlockers:delta.blockers,totals,section,offset,
    ...(end<totals[section] && {nextCursor:token(end)}),
    findings:section==="findings"?d.findings.slice(offset,end).map(f=>{
      const {scope,...task}=item(f,"new");
      const file=safe(f.file);
      return {...task,file,line:file?task.line:null};
    }):[],
    growth:section==="growth"?d.growth.changes.slice(offset,end).map(c=>growthItem(c,hints.get(c.file))):[],
    files:section==="findings" || section==="growth"?[]:d.impact[section].slice(offset,end).map(safe),
  });
}

// Keep test planning separate. A missing graph must never hide the PR review.
const committed = planReport.extend({headCommit:sha});
const comparison = z.strictObject({
  version:z.literal(1),kind:z.literal("changedTestPlan"),behavior:z.literal("unverified"),
  headCommit:sha,targetCommit:sha,baseCommit:sha,
  changes:z.array(z.strictObject({file:path,kind:z.enum(["added","modified","removed"]),
    traceable:z.boolean()})).max(256),
  before:committed,after:committed,
});
export const prPlanReport=comparison.extend({
  repository:prReport.shape.repository,pull,generatedAt:prReport.shape.generatedAt,verifiedPatch:z.literal(false),
});

export function prPlan(b:Brief,raw:unknown) {
  const r=comparison.parse(raw);
  if (!b.pull || r.headCommit!==b.head || r.targetCommit!==b.pull.target || r.baseCommit!==b.base ||
      r.baseCommit===r.headCommit || r.before.headCommit!==r.baseCommit || r.after.headCommit!==r.headCommit)
    throw Error("Different PR revisions");
  let previous="",size=0;
  const before:string[]=[],after:string[]=[];
  for (const {file,kind,traceable} of r.changes) {
    size+=Buffer.byteLength(file);
    if (!safe(file) || file<=previous || size>65536) throw Error("Invalid change list");
    previous=file;
    if (!traceable) continue;
    if (kind!=="added") before.push(file);
    if (kind!=="removed") after.push(file);
  }
  for (const [plan,paths] of [[r.before,before],[r.after,after]] as const) {
    if (!consistentPlan(plan,{paths}) || plan.tests.some(t=>!safe(t.test) ||
        t.paths.some(p=>p.steps.some(s=>!safe(s.file) || !safe(s.target)))))
      throw Error("Invalid committed test plan");
  }
  return prPlanReport.parse({...r,repository:b.repository,pull:b.pull,generatedAt:b.generatedAt,verifiedPatch:false});
}
