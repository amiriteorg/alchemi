// A filename inventory can expose gaps in a selection. It cannot prove discovery.
import {z} from "zod";
import {commitId} from "./bisect.js";
import type {TestEvidence} from "./evidence.js";
import {fingerprint} from "./fingerprint.js";
import type {Integration} from "./integration.js";
import type {scheduledSelection} from "./scheduled.js";
import {path} from "./trace.js";

const count=z.int().min(0).max(20000);
const source=z.enum(["operator","integration","scheduled"]);
const status=z.enum(["passed","failed","unverified"]);
const digest=z.string().regex(/^[a-f0-9]{64}$/);
const token=z.string().regex(/^[1-9][0-9]{0,4}:[a-f0-9]{64}$/);
const visible=path.refine(p=>p.split("/").every(part=>!part.startsWith(".") &&
  !["node_modules","target","dist","coverage"].includes(part)));
export const testInventoryInput=z.strictObject({
  source:source.optional(),directory:visible.optional(),cursor:token.optional(),
});
const inventory=z.strictObject({
  version:z.literal(1),kind:z.literal("pythonTestInventory"),headCommit:commitId,snapshotId:digest,
  directory:visible.nullable(),behavior:z.literal("unverified"),total:count,tests:z.array(visible).max(20000),
});
const states=["failed","incomplete","unverified","missing","passed"] as const;
type State=typeof states[number];
const pageSize=20;
export const testInventoryReport=inventory.omit({tests:true}).extend({
  source,selectionStatus:status,verifiedPatch:z.literal(false),
  missing:count,incomplete:count,failed:count,unverified:count,passed:count,
  outsideInventory:count,files:z.array(z.strictObject({test:path,state:z.enum(states)})).max(pageSize),
  nextCursor:token.optional(),next:z.string(),
});

type Evidence=TestEvidence|Integration|z.infer<typeof scheduledSelection>;
type Query=z.infer<typeof testInventoryInput>;
const compare=(a:string,b:string)=>Buffer.compare(Buffer.from(a),Buffer.from(b));
function matches(test:string,directory:string|null) {
  const name=test.split("/").at(-1)!;
  return (!directory || test.startsWith(directory+"/")) && name.endsWith(".py") &&
    (name.startsWith("test") || name.endsWith("_test.py"));
}

export function inventoryPage(raw:unknown,query:Query,evidence:Evidence,generation="") {
  const {tests,...scope}=inventory.parse(raw);
  const {directory,total,headCommit,snapshotId}=scope;
  const scheduled="results" in evidence;
  const selection=scheduled?evidence.results:evidence;
  const kind=scheduled?"scheduled":"collectionChanges" in evidence?"integration":"operator";
  if (kind!==(query.source??"operator") || selection.headCommit!==headCommit ||
      selection.snapshotId!==snapshotId || directory!==(query.directory??null) ||
      tests.length!==total || tests.reduce((n,t)=>n+Buffer.byteLength(t),0)>512*1024 ||
      tests.some((t,i)=>!matches(t,directory) || i>0 && compare(tests[i-1]!,t)>=0))
    throw Error("Inconsistent test inventory");

  const changed=new Set(scheduled?evidence.changedTests:
    "collectionChanges" in evidence?evidence.collectionChanges:[]);
  const reported=new Map<string,State>();
  if (scheduled) {
    for (const f of evidence.results.files) {
      // Preserve failures of the original assertions and withhold credit
      // when the changed test no longer represents the approved suite.
      const uncertain=changed.has(f.test) || f.change==="collectionChanged" || f.change==="unverified";
      reported.set(f.test,f.original?.status==="failed"?"failed":!f.observation?"incomplete":
        f.status==="failed"?"failed":uncertain?"unverified":f.status);
    }
  } else {
    for (const r of evidence.reports) for (const f of r.files)
      reported.set(f.test,!f.observation?"incomplete":changed.has(f.test)?"unverified":f.status);
  }
  const known=new Set(tests);
  for (const test of reported.keys()) {
    if (matches(test,directory) && !known.has(test)) throw Error("Missing reported test");
  }
  const totals={missing:0,incomplete:0,failed:0,unverified:0,passed:0};
  const rows=tests.map(test=>{
    const state=reported.get(test)??"missing";
    totals[state]++;
    return {test,state};
  });
  // Stable sort retains the CLI's UTF-8 order within each state.
  rows.sort((a,b)=>states.indexOf(a.state)-states.indexOf(b.state));
  const start=query.cursor?Number(query.cursor.split(":")[0]):0;
  const binding=fingerprint("test-inventory/v1",kind,generation,JSON.stringify(scope),JSON.stringify(tests),JSON.stringify(evidence));
  const cursor=(n:number)=>n+":"+fingerprint(binding,String(n));
  if (query.cursor && (start%pageSize || start>=total || cursor(start)!==query.cursor))
    throw Error("Expired inventory cursor");
  const end=start+pageSize;
  const next=total===0?"No conventional test filenames found. Check the directory and project discovery settings.":
    totals.failed?"Inspect the repeated failures first. Keep them visible when reviewing additional files.":
    totals.incomplete?"Check guest prerequisites and repeat incomplete files in isolation.":
    totals.unverified?"Check the expected collection, skips and approved test inputs before relying on these files.":
    totals.missing?"Review missing files with the operator before running them in isolation.":
    "Review the selection verdict and check custom discovery separately. Filenames cannot establish full coverage.";
  return testInventoryReport.parse({...scope,...totals,source:kind,verifiedPatch:false,
    selectionStatus:scheduled?evidence.behavior:evidence.status,outsideInventory:reported.size-(total-totals.missing),
    files:rows.slice(start,end),nextCursor:end<total?cursor(end):undefined,next});
}
