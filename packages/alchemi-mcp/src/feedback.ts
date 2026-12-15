// Local decisions affect only the order of inventory advice in alchemi_next.
import {posix} from "node:path";
import {z} from "zod";
import {item} from "../../../tools/agent-brief.mjs";
import {projectName,readExternal,type Brief} from "./inbox.js";

const rule=z.enum(["quality.empty-catch","quality.stub","testing.no-import","testing.skipped"]);
const site=z.strictObject({
  rule,file:z.string().min(1).max(300),line:z.number().int().positive(),
  decision:z.enum(["unreviewed","confirmed","false-positive","intentional","covered-elsewhere"]),
});
type Site=z.infer<typeof site>;
type Task=Brief["tasks"][number];
const labels=z.strictObject({
  version:z.literal(1),repository:projectName,head:z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/),
  sites:z.array(site).max(12),
});
const count=z.number().int().min(0).max(12);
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
    const parsed=rule.safeParse(t.rule);
    if (!parsed.success || !line || !file || file.split("/").some(part=>!part || part===".")) continue;
    sites.push({rule:parsed.data,file,line,decision:"unreviewed"});
  }
  if (new Set(sites.map(siteKey)).size!==sites.length) throw Error("Ambiguous locations");
  return {version:1,repository:b.repository,head:b.head,sites};
}

// Only other unreviewed sites of the same rule in the same directory
// can move down after four matching dismissals. A confirmation vetoes it.
function lower(s:Site,group:Site[]) {
  const peers=group.filter(p=>posix.dirname(p.file)===posix.dirname(s.file));
  if (peers.some(p=>p.decision==="confirmed")) return false;
  return peers.some(p=>p.decision!=="unreviewed" &&
    peers.filter(other=>other.decision===p.decision).length>=4);
}

export function readFeedback(root:string,file:string,b:Brief):Feedback {
  const ranks:Feedback["ranks"]=new Map();
  try {
    const data=labels.parse(readExternal(root,file,undefined,65536,"pretty"));
    if (b.pull || data.repository!==b.repository) throw Error();
    if (data.head!==b.head) return {summary:{status:"outdated"},ranks};
    const expected=new Set(feedbackTemplate(b).sites.map(siteKey));
    for (const s of data.sites) if (!expected.delete(siteKey(s))) throw Error();
    if (expected.size) throw Error();

    const rules=[];
    for (const id of rule.options) {
      const group=data.sites.filter(s=>s.rule===id);
      if (!group.length) continue;
      let confirmed=0,dismissed=0,falsePositives=0,unreviewed=0,lowered=0;
      for (const s of group) {
        const key=siteKey(s);
        if (s.decision==="confirmed") {
          confirmed++;
          ranks.set(key,"confirmed");
        } else if (s.decision==="unreviewed") {
          unreviewed++;
          if (lower(s,group)) {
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
    return {summary:{status:"applied",rules},ranks};
  } catch {
    return {summary:{status:"unavailable"},ranks:new Map()};
  }
}
