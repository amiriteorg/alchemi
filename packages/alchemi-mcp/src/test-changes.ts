// Compare operator observations at one committed snapshot. Never infer
// individual case transitions from aggregate counts or runner settings.
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {evidenceSummary,evidenceTotals,settings,type readTestSet} from "./evidence.js";
import {fingerprint} from "./fingerprint.js";
import {path} from "./trace.js";

type Selection=Awaited<ReturnType<typeof readTestSet>>;
type Entry=Selection["entries"][number];
type Item={entry:Entry,file:Entry["r"]["tests"][number]};
const count=z.int().nonnegative();
const digest=evidenceSummary.shape.snapshotId;
const totals=evidenceTotals.extend({bundleSha256:digest});
const cases=z.strictObject({passed:count,failed:count,skipped:count});
const detail=evidenceSummary.shape.reports.element.shape.files.element;
const side=detail.pick({state:true,status:true}).extend({
  reportSha256:digest,collected:count.nullable(),failed:count.nullable(),skipped:count.nullable(),
});
const priority=["nowFailing","moreFailures","differentFailures","baselineOnly","collectionChanged",
  "incomplete","unverified","currentOnly","fewerFailures","nowPassing","sameOutcome"] as const;
const change=z.enum(priority);
const row=z.strictObject({
  test:path,change,baseline:side.nullable(),current:side.nullable(),
  differentSettings:z.array(z.enum(settings)).nullable(),
});
const size=20;
export const changesReport=evidenceSummary.pick({headCommit:true,snapshotId:true,scope:true,verifiedPatch:true}).extend({
  baseline:totals,current:totals,totalFiles:count,counts:z.record(change,count),
  matched:z.strictObject({files:count,collected:count,baseline:cases,current:cases}),
  files:z.array(row).max(size),nextCursor:z.string().optional(),
});

function index(set:Selection) {
  const files=new Map<string,Item>();
  for (const entry of set.entries)
    for (const file of entry.r.tests) files.set(file.test,{entry,file});
  return files;
}

function describe(item?:Item) {
  if (!item) return null;
  const {entry,file}=item;
  const {state}=file.diagnostics;
  const t=state==="repeated"?file.first:null;
  return {reportSha256:entry.digest,status:file.status,state,
    collected:t?.collected??null,failed:t?.failed??null,skipped:t?.skipped??null};
}

function summary(set:Selection,bundleSha256:string) {
  const {status,observedFiles,collected,passed,failed,skipped,reportFiles}=set.result;
  return {bundleSha256,status,observedFiles,collected,passed,failed,skipped,reportFiles};
}

export function testChanges(before:Selection,after:Selection,baselineSha:string,currentSha:string,
  cursor?:string,generation="") {
  const {headCommit,snapshotId,scope,verifiedPatch}=after.result;
  if (before.result.headCommit!==headCommit || before.result.snapshotId!==snapshotId)
    throw Error("Different snapshots");
  const baseline=index(before),current=index(after);
  const empty=()=>({passed:0,failed:0,skipped:0});
  const matched={files:0,collected:0,baseline:empty(),current:empty()};
  const counts=z.record(change,count).parse(Object.fromEntries(priority.map(k=>[k,0])));
  function classify(a?:Item,b?:Item):z.infer<typeof change> {
    if (!a) return "currentOnly";
    if (!b) return "baselineOnly";
    const x=a.file.first,y=b.file.first;
    if (!x || !y || a.file.diagnostics.state!=="repeated" || b.file.diagnostics.state!=="repeated")
      return "incomplete";
    if (a.entry.r.framework!==b.entry.r.framework || x.suiteId!==y.suiteId || x.collected!==y.collected)
      return "collectionChanged";
    if (x.failureId===y.failureId && x.failed!==y.failed)
      throw Error("Contradictory failure set");
    matched.files++;
    matched.collected+=x.collected;
    for (const [sum,t] of [[matched.baseline,x],[matched.current,y]] as const) {
      sum.failed+=t.failed;
      sum.skipped+=t.skipped;
      sum.passed+=t.collected-t.failed-t.skipped;
    }
    if (a.file.status==="unverified" || b.file.status==="unverified") return "unverified";
    if (x.failed!==y.failed) {
      if (!x.failed) return "nowFailing";
      if (!y.failed) return "nowPassing";
      return x.failed<y.failed?"moreFailures":"fewerFailures";
    }
    return x.failureId===y.failureId?"sameOutcome":"differentFailures";
  }
  const files=[...new Set([...baseline.keys(),...current.keys()])].map(test=>{
    const a=baseline.get(test),b=current.get(test);
    const change=classify(a,b);
    counts[change]++;
    return {test,change,baseline:describe(a),current:describe(b),
      differentSettings:a && b?settings.filter(k=>!isDeepStrictEqual(a.entry.r[k],b.entry.r[k])):null};
  }).sort((a,b)=>priority.indexOf(a.change)-priority.indexOf(b.change));
  const binding=fingerprint("test-changes/v1",generation,baselineSha,currentSha);
  const token=(n:number)=>n+":"+fingerprint(binding,String(n));
  const offset=cursor?Number(cursor.split(":")[0]):0;
  if (cursor && (offset%size || offset>=files.length || cursor!==token(offset))) throw Error("Expired cursor");
  const end=offset+size;
  return changesReport.parse({headCommit,snapshotId,scope,verifiedPatch,matched,counts,totalFiles:files.length,
    baseline:summary(before,baselineSha),current:summary(after,currentSha),
    files:files.slice(offset,end),nextCursor:end<files.length?token(end):undefined});
}
