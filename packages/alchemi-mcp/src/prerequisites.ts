// Group repeatable missing-file observations without disclosing input
// paths. Only the operator can resolve the indices in the original reports.
import {z} from "zod";
import {evidenceSummary,type readTestSet} from "./evidence.js";
import {fingerprint} from "./fingerprint.js";
import {inputActions,selectedFile} from "./selected.js";
import {path} from "./trace.js";

const diagnostic=selectedFile.shape.diagnostics.shape.missingInputs.unwrap().element;
const count=z.int().nonnegative();
const example=z.strictObject({
  test:path,reportSha256:evidenceSummary.shape.reports.element.shape.reportSha256,
  inputIndex:z.int().min(0).max(15),cases:count.positive(),
});
const group=z.strictObject({
  kind:diagnostic.shape.kind,affectedFiles:count.positive(),cases:count.positive(),
  examples:z.array(example).min(1).max(3),suggestion:z.string(),
});
const size=5;
export const prerequisitesReport=evidenceSummary.omit({reports:true}).extend({
  diagnosedFiles:count,missingFileFailures:count,matchedFailures:count,
  totalGroups:count,groups:z.array(group).max(size),nextCursor:z.string().optional(),
});

export function prerequisites({result,entries}:Awaited<ReturnType<typeof readTestSet>>,
  cursor?:string,generation="") {
  const {reports,...summary}=result;
  const groups=new Map<string,z.infer<typeof group>>();
  let diagnosedFiles=0,missingFileFailures=0,matchedFailures=0;
  for (const {r,digest} of entries) for (const {test,diagnostics:d} of r.tests) {
    if (d.state!=="repeated") continue;
    missingFileFailures+=d.failures.missingFile??0;
    if (!d.missingInputs) continue;
    diagnosedFiles++;
    for (const [inputIndex,m] of d.missingInputs.entries()) {
      // Paths are unique within each validated file. Different classifications
      // of the same path require different follow-up.
      const key=JSON.stringify([m.kind,m.path]);
      let item=groups.get(key);
      if (!item) {
        item={kind:m.kind,affectedFiles:0,cases:0,examples:[],suggestion:inputActions[m.kind]};
        groups.set(key,item);
      }
      item.affectedFiles++;
      item.cases+=m.count;
      matchedFailures+=m.count;
      if (item.examples.length<3)
        item.examples.push({test,reportSha256:digest,inputIndex,cases:m.count});
    }
  }
  const ranked=[...groups.values()].sort((a,b)=>b.affectedFiles-a.affectedFiles || b.cases-a.cases);
  const binding=fingerprint("test-prerequisites/v1",generation,JSON.stringify(summary),...reports.map(r=>r.reportSha256));
  const token=(n:number)=>n+":"+fingerprint(binding,String(n));
  const offset=cursor?Number(cursor.split(":")[0]):0;
  if (cursor && (offset%size || offset>=ranked.length || cursor!==token(offset))) throw Error("Expired cursor");
  const end=offset+size;
  return prerequisitesReport.parse({...summary,diagnosedFiles,missingFileFailures,matchedFailures,
    totalGroups:ranked.length,groups:ranked.slice(offset,end),nextCursor:end<ranked.length?token(end):undefined});
}
