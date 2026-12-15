// Recompute the complete static inventory from the reviewed local commit.
// A continuation is valid for just one generation, result and set of filters.
import {createHash} from "node:crypto";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {item,selectTasks} from "../../../tools/agent-brief.mjs";
import {inboxReport,type Brief} from "./inbox.js";
import {path} from "./trace.js";

const pageSize=20;
const executable=process.platform==="win32"?"alchemi.exe":"alchemi";
export const defaultBinary=fileURLToPath(new URL("../../../target/release/"+executable,import.meta.url));
export function inventoryInvocation(root:string,commit:string,working=false) {
  return {args:["inventory",root,"--head",commit,...(working?["--working"]:[])],timeout:60_000,allowReport:true};
}
const count=z.number().int().min(0).max(10_000);
const priority=z.enum(["blocker","review"]);
const rule=z.string().regex(/^[A-Za-z0-9._-]{1,128}$/);
const cursor=z.string().regex(/^[1-9][0-9]{0,3}:[a-f0-9]{64}$/);
export const inventoryInput=z.strictObject({
  working:z.boolean().optional(),file:path.optional(),rule:rule.optional(),priority:priority.optional(),cursor:cursor.optional(),
});
const location=z.strictObject({
  rule:z.string().min(1),file:z.string().min(1),line:z.number().int().positive(),priority,
});
export const snapshot=z.strictObject({
  snapshotId:inboxReport.shape.working.shape.snapshotId,
  verdict:z.enum(["blocked","review","no-new-findings"]),behavior:z.literal("unverified"),
  findings:z.array(location).max(10_000),
});
const source=snapshot.extend({
  version:z.literal(1),headCommit:inboxReport.shape.reviewedCommit,
  working:snapshot.extend({removedFiles:z.array(z.string().min(1)).max(10_000)}).optional(),
});
const comparison=z.strictObject({
  reviewedSnapshotId:snapshot.shape.snapshotId,reviewedVerdict:snapshot.shape.verdict,
  reviewedTotal:count,reviewedBlockers:count,reviewedMatched:count,
  fewer:count,more:count,removedFileFindings:count,
});
export const inventoryReport=inboxReport.pick({
  repository:true,reviewedCommit:true,generatedAt:true,pull:true,verifiedPatch:true,
}).extend({
  ...source.pick({snapshotId:true,verdict:true,behavior:true}).shape,
  total:count,blockers:count,unlocated:count,matched:count,
  rules:z.array(z.strictObject({rule,findings:count.positive(),blockers:count})).max(12),
  omittedRules:count,
  findings:z.array(z.strictObject({
    ordinal:count.positive(),rule,priority,file:path.nullable(),line:z.number().int().positive().nullable(),
    suggestion:z.string(),verify:z.string(),
  })).max(pageSize),
  comparison:comparison.optional(),nextCursor:cursor.optional(),
});

type Query=z.infer<typeof inventoryInput>;
type Location=z.infer<typeof location>;
export function measure(report:z.infer<typeof snapshot>) {
  const total=report.findings.length;
  const blockers=report.findings.filter(f=>f.priority==="blocker").length;
  const verdict=blockers?"blocked":total?"review":"no-new-findings";
  if (report.verdict!==verdict) throw Error("Inconsistent verdict");
  return {total,blockers,verdict};
}

function display(f:Location,{file,rule,priority}:Query) {
  const t=item(f,"inventory");
  const name=path.safeParse(t.file).success?t.file:null;
  return {t,name,matches:(!file || file===name) && (!rule || rule===t.rule) && (!priority || priority===t.priority)};
}

// Compare multiplicities, never identities. Line shifts do not resolve a
// finding. Redacted paths remain distinct inside the comparison.
function compare(report:z.infer<typeof source>,query:Query,b:Brief) {
  const current=report.working;
  if (!current) return;
  if (current.snapshotId===report.snapshotId &&
      (current.removedFiles.length || !isDeepStrictEqual(current.findings,report.findings)))
    throw Error("Inconsistent replay");
  const removed=new Set(current.removedFiles);
  const known=new Set(report.findings.map(f=>f.file));
  if (removed.size!==current.removedFiles.length || [...removed].some(f=>!known.has(f)) ||
      current.findings.some(f=>removed.has(f.file))) throw Error("Inconsistent removals");
  const groups=new Map<string,number>();
  let reviewedMatched=0,removedFileFindings=0,fewer=0,more=0;
  for (const [rows,sign] of [[report.findings,-1],[current.findings,1]] as const) {
    for (const f of rows) {
      if (!display(f,query).matches) continue;
      if (sign<0) reviewedMatched++;
      if (removed.has(f.file)) { removedFileFindings++; continue; }
      const key=JSON.stringify([f.file,f.rule,f.priority]);
      groups.set(key,(groups.get(key)??0)+sign);
    }
  }
  for (const delta of groups.values()) {
    if (delta<0) fewer-=delta;
    else more+=delta;
  }
  return {reviewedSnapshotId:report.snapshotId,reviewedVerdict:report.verdict,
    reviewedTotal:b.findings,reviewedBlockers:b.blockers,reviewedMatched,fewer,more,removedFileFindings};
}

function checkedInventory(b:Brief,working:boolean,raw:unknown,code:number) {
  const report=source.parse(raw);
  const reviewed=measure(report);
  const selected=report.working??report;
  const {total,blockers,verdict}=report.working?measure(selected):reviewed;
  if (working!==!!report.working || report.headCommit!==b.head || code!==Number(total>0) ||
      b.findings!==reviewed.total || b.blockers!==reviewed.blockers ||
      b.verdict!==reviewed.verdict || b.behavior!=="unverified") throw Error("Different inventory");
  // The worker samples the inventory after giving new tasks precedence.
  // Never interpret that delta as an independent full-tree finding.
  const delta=b.tasks.filter(t=>t.scope==="new");
  const sampled=selectTasks(report,{findings:delta});
  const expected=b.tasks.map(t=>item(t,t.scope));
  if (!isDeepStrictEqual(sampled,expected)) throw Error("Different sample");
  return {report,selected,total,blockers,verdict};
}

export function committedInventory(b:Brief,raw:unknown,code:number) {
  const {report}=checkedInventory(b,false,raw,code);
  const digest=createHash("sha256").update(JSON.stringify(report)).digest("hex");
  return {digest,snapshotId:report.snapshotId,tasks:report.findings.map(f=>item(f,"inventory"))};
}

export function inventoryPage(b:Brief,query:Query,raw:unknown,code:number) {
  const {report,selected,total,blockers,verdict}=checkedInventory(b,!!query.working,raw,code);
  const {file,rule,priority,cursor}=query;
  const digest=createHash("sha256").update(JSON.stringify([
    "inventory/v1",b.repository,b.generatedAt,b.base,b.pull,report,file,rule,priority,
  ])).digest("hex");
  const token=(offset:number)=>offset+":"+createHash("sha256").update(digest+":"+offset).digest("hex");
  const start=cursor?Number(cursor.split(":")[0]):0;
  if (cursor && (start%pageSize!==0 || token(start)!==cursor)) throw Error("Expired cursor");

  const counts=new Map<string,{rule:string;findings:number;blockers:number}>();
  let unlocated=0,matched=0;
  const findings=[];
  for (const [index,f] of selected.findings.entries()) {
    const {t,name,matches}=display(f,query);
    if (!name) unlocated++;
    const row=counts.get(t.rule)??{rule:t.rule,findings:0,blockers:0};
    row.findings++;
    if (t.priority==="blocker") row.blockers++;
    counts.set(t.rule,row);
    if (!matches) continue;
    if (matched++<start || findings.length===pageSize) continue;
    findings.push({ordinal:index+1,rule:t.rule,priority:t.priority,file:name,line:name?t.line:null,
      suggestion:t.suggestion,verify:t.verify});
  }
  if (cursor && start>=matched) throw Error("Invalid page");
  const rules=[...counts.values()].sort((a,b)=>b.blockers-a.blockers || b.findings-a.findings);
  return inventoryReport.parse({
    repository:b.repository,reviewedCommit:b.head,pull:b.pull,generatedAt:b.generatedAt,
    snapshotId:selected.snapshotId,verdict,behavior:selected.behavior,verifiedPatch:false,
    ...(report.working && {comparison:compare(report,query,b)}),
    total,blockers,unlocated,matched,rules:rules.slice(0,12),omittedRules:Math.max(0,rules.length-12),
    findings,...(matched>start+pageSize && {nextCursor:token(start+pageSize)}),
  });
}
