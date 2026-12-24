// Local decisions affect only the order of inventory advice in alchemi_next.
import type {committedInventory} from "./inventory.js";
import {posix} from "node:path";
import {z} from "zod";
import {item} from "../../../tools/agent-brief.mjs";
import {projectName,readExternal,type Brief} from "./inbox.js";

const sampledRule=z.enum(["quality.empty-catch","quality.stub","testing.no-import","testing.skipped"]);
const rule=z.enum([...sampledRule.options,"testing.early-success","testing.zero-fallback","testing.unchecked-snapshot",
  "cargo.undeclared-feature","cargo.ungated-dependency","cargo.missing-feature","quality.panic-on-error",
  "quality.dropped-error","quality.unexplained-unsafe","quality.unsafe-contract"]);
const site=z.strictObject({
  rule,file:z.string().min(1).max(300),line:z.number().int().positive(),
  decision:z.enum(["unreviewed","confirmed","false-positive","intentional","covered-elsewhere"]),
});
type Site=z.infer<typeof site>;
type Task=Brief["tasks"][number];
const sample=z.strictObject({
  version:z.literal(1),repository:projectName,head:z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/),
  sites:z.array(site.extend({rule:sampledRule})).max(12),
});
const full=sample.extend({
  version:z.literal(2),snapshotId:z.string().regex(/^[0-9a-f]{64}$/),
  inventorySha256:z.string().regex(/^[0-9a-f]{64}$/),sites:z.array(site).max(10_000),
});
const labels=z.discriminatedUnion("version",[sample,full]);
type Inventory=ReturnType<typeof committedInventory>;
const count=z.number().int().min(0).max(10_000);
const stats=z.strictObject({
  rule,confirmed:count,dismissed:count,unreviewed:count,lowered:count,
  falsePositives:count,precision:z.number().min(0).max(1).nullable(),
});
export const feedbackSummary=z.union([
  z.strictObject({status:z.literal("applied"),rules:z.array(stats).max(rule.options.length)}),
  z.strictObject({status:z.enum(["outdated","unavailable"])}),
]);
export type Feedback={
  summary:z.infer<typeof feedbackSummary>;
  additional?:Task[];
  ranks:Map<string,"confirmed"|"dismissed"|"lowered">;
};

export function siteKey(t:Pick<Task,"rule"|"file"|"line">) {
  return JSON.stringify([t.rule,t.file,t.line]);
}

export function feedbackTemplate(b:Brief) {
  if (b.pull) throw Error("Branch only");
  const sites:Site[]=[];
  for (const t of b.tasks) {
    if (t.scope!=="inventory" || t.priority!=="review" || t.side!=="head") continue;
    const {file,line}=item(t,t.scope);
    const parsed=sampledRule.safeParse(t.rule);
    if (!parsed.success || !line || !file || file.split("/").some(part=>!part || part===".")) continue;
    sites.push({rule:parsed.data,file,line,decision:"unreviewed"});
  }
  if (new Set(sites.map(siteKey)).size!==sites.length) throw Error("Ambiguous locations");
  return {version:1,repository:b.repository,head:b.head,sites};
}

// Keep the original brief first for stable ties. A repeated location
// cannot take a decision, even if the brief collapsed it into one task.
export function fullFeedback(b:Brief,inventory:Inventory) {
  const changes=b.tasks.filter(t=>t.scope==="new");
  if (b.pull || changes.length!==(b.newFindings??0)) throw Error("Incomplete comparison sample");
  const changed=new Set(changes.map(siteKey));
  const seen=new Set(b.tasks.map(siteKey));
  const repeated=new Set<string>(),locations=new Set<string>();
  for (const t of inventory.tasks) {
    const key=siteKey(t);
    if (locations.has(key)) repeated.add(key);
    locations.add(key);
  }
  const sites:Site[]=[],additional:Task[]=[];
  for (const t of inventory.tasks) {
    const key=siteKey(t);
    if (!t.file || !t.line || t.file.split("/").some(part=>!part || part===".")) continue;
    if (!seen.has(key)) {
      additional.push(t);
      seen.add(key);
    }
    const parsed=rule.safeParse(t.rule);
    if (!parsed.success || t.priority!=="review" || t.side!=="head" || repeated.has(key) || changed.has(key)) continue;
    sites.push({rule:parsed.data,file:t.file,line:t.line,decision:"unreviewed"});
  }
  const template={version:2 as const,repository:b.repository,head:b.head,snapshotId:inventory.snapshotId,
    inventorySha256:inventory.digest,sites};
  return {template,additional};
}

// Precompute the reason counts once per rule and direct parent directory.
// A confirmed peer vetoes generalization for the entire directory.
function loweredDirectories(group:Site[]) {
  const buckets=new Map<string,Map<Site["decision"],number>>();
  for (const s of group) {
    if (s.decision==="unreviewed") continue;
    const dir=posix.dirname(s.file);
    const counts=buckets.get(dir)??new Map<Site["decision"],number>();
    counts.set(s.decision,(counts.get(s.decision)??0)+1);
    buckets.set(dir,counts);
  }
  return new Set([...buckets].filter(([,counts])=>!counts.has("confirmed") &&
    [...counts.values()].some(n=>n>=4)).map(([dir])=>dir));
}

const fullLimit=5*1024*1024;
// This only decides whether to spend a CLI replay. Read and validate the
// actual decisions again after the comparison, including on rotation.
export function needsInventory(root:string,file:string,b:Brief) {
  try {
    const data=readExternal(root,file,undefined,fullLimit,"pretty");
    const hint=full.pick({version:true,repository:true,head:true}).strip().parse(data);
    return hint.head===b.head && hint.repository===b.repository;
  } catch { return false; }
}

export function readFeedback(root:string,file:string,b:Brief,allowFull:boolean,inventory?:Inventory):Feedback {
  const ranks:Feedback["ranks"]=new Map();
  try {
    const data=labels.parse(readExternal(root,file,undefined,allowFull?fullLimit:65536,"pretty"));
    if (b.pull || data.repository!==b.repository || (data.version===2 && !allowFull)) throw Error();
    if (data.head!==b.head) return {summary:{status:"outdated"},ranks};
    let additional:Task[]|undefined;
    let sites:Site[];
    if (data.version===2) {
      if (!inventory) throw Error();
      if (data.snapshotId!==inventory.snapshotId || data.inventorySha256!==inventory.digest)
        return {summary:{status:"outdated"},ranks};
      const current=fullFeedback(b,inventory);
      sites=current.template.sites;
      additional=current.additional;
    } else sites=feedbackTemplate(b).sites;
    const expected=new Set(sites.map(siteKey));
    for (const s of data.sites) if (!expected.delete(siteKey(s))) throw Error();
    if (expected.size) throw Error();

    const rules=[];
    for (const id of rule.options) {
      const group=data.sites.filter(s=>s.rule===id);
      if (!group.length) continue;
      const loweredDirs=loweredDirectories(group);
      let confirmed=0,dismissed=0,falsePositives=0,unreviewed=0,lowered=0;
      for (const s of group) {
        const key=siteKey(s);
        if (s.decision==="confirmed") {
          confirmed++;
          ranks.set(key,"confirmed");
        } else if (s.decision==="unreviewed") {
          unreviewed++;
          if (loweredDirs.has(posix.dirname(s.file))) {
            lowered++;
            ranks.set(key,"lowered");
          }
        } else {
          dismissed++;
          if (s.decision==="false-positive") falsePositives++;
          ranks.set(key,"dismissed");
        }
      }
      const assessed=confirmed+falsePositives;
      rules.push({rule:id,confirmed,dismissed,falsePositives,unreviewed,lowered,
        precision:assessed?confirmed/assessed:null});
    }
    return {summary:{status:"applied",rules},ranks,additional};
  } catch {
    return {summary:{status:"unavailable"},ranks:new Map()};
  }
}
