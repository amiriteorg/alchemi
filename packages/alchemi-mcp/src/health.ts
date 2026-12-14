// Aggregate bounded operator exports. No project code, Git or remote calls.
import {isDeepStrictEqual} from "node:util";
import {z} from "zod";
import {item} from "../../../tools/agent-brief.mjs";
import {projectName,readBrief,readExternal} from "./inbox.js";

const sha=z.string().regex(/^(?!0{40}$)[a-f0-9]{40}$/);
const count=z.number().int().nonnegative();
const rule=z.string().regex(/^[a-zA-Z0-9._-]{1,128}$/);
const counts=z.strictObject({
  findings:count.max(10_000_000),blockers:count.max(10_000_000),
  rules:z.array(z.tuple([rule,count.positive(),count])).max(256),
}).refine(r=>r.rules.every(([key,n,b],i)=>b<=n && (!i || key>r.rules[i-1]![0])) &&
  r.rules.reduce((sum,[,n])=>sum+n,0)===r.findings &&
  r.rules.reduce((sum,[,,n])=>sum+n,0)===r.blockers);
const at=count.min(1_000_000_000_000).max(9_999_999_999_999);
const scan=counts.safeExtend({at,head:sha,inputs:count.positive().max(10_000_000),
  base:sha.optional(),delta:counts.optional()}).refine(s=>!!s.delta===(!!s.base && s.base!==s.head));
type Scan=z.infer<typeof scan>;
const identity={version:z.literal(1),repository:projectName,id:count.positive()};
const history=z.strictObject({...identity,briefAt:z.iso.datetime(),
  scans:z.array(z.union([scan,z.strictObject({at,gap:z.literal(true)})])).min(1).max(24)});
const labels=z.strictObject({...identity,defects:z.array(z.strictObject({
  key:z.string().regex(/^[a-f0-9]{64}$/),head:sha,escaped:z.boolean(),
  origin:z.enum(["human","ai","unknown"]),rule:rule.nullable(),
})).max(1000)});
const fraction=z.number().min(0).max(1).nullable();
const days=count.min(1).max(30);
export const healthInput=z.strictObject({windowDays:days.optional()});
export const healthReport=z.strictObject({
  repository:projectName,id:count,reviewedCommit:sha,generatedAt:z.iso.datetime(),windowDays:days,
  firstScanAt:z.iso.datetime(),scans:count,gaps:count,distinctCommits:count,
  changedMeasurements:count,comparedCommits:count,unlinkedComparisons:count,
  timeline:z.array(z.strictObject({head:sha,at:z.iso.datetime(),findings:count,blockers:count,
    inputs:count,newFindings:count.nullable()})).max(24),
  rescans:z.array(z.strictObject({head:sha,at:z.iso.datetime(),previousFindings:count,findings:count,
    previousBlockers:count,blockers:count,previousInputs:count,inputs:count,
    changedRules:count,largestChange:z.strictObject({rule,previous:count,current:count}).nullable()})).max(23),
  rules:z.array(z.strictObject({rule,current:count,commits:count,introducedOn:count,
    newFindings:count,suggestion:z.string(),verify:z.string()})).max(12),omittedRules:count,
  outcomes:z.strictObject({confirmed:count,escaped:count,covered:count,escapeRate:fraction,ruleCoverage:fraction,
    aiAuthored:count,recurringAI:z.array(z.strictObject({rule,commits:count})).max(12)}).nullable(),
  behavior:z.literal("unverified"),verifiedPatch:z.literal(false),
});

function requireValid(value:unknown):asserts value {
  if (!value) throw Error("Inconsistent health evidence");
}
const verdict=(r:z.infer<typeof counts>)=>r.blockers?"blocked":r.findings?"review":"no-new-findings";

// An operator confirms defects independently. A matching rule must have actually
// fired on that commit. Every defect consumes a separate finding.
function outcomes(root:string,path:string,repo:string,id:number,commits:Map<string,Scan>) {
  const data=labels.parse(readExternal(root,path,undefined,512*1024));
  requireValid(data.repository===repo && data.id===id);
  const keys=new Set<string>(),used=new Map<string,number>(),ai=new Map<string,Set<string>>();
  let confirmed=0,escaped=0,covered=0,aiAuthored=0;
  for (const defect of data.defects) {
    requireValid(!keys.has(defect.key));
    keys.add(defect.key);
    const s=commits.get(defect.head);
    if (!s) continue;
    confirmed++;
    if (defect.escaped) escaped++;
    if (defect.origin==="ai") aiAuthored++;
    if (!defect.rule) continue;
    const available=s.rules.find(([key])=>key===defect.rule)?.[1]??0;
    const key=s.head+"/"+defect.rule,n=(used.get(key)??0)+1;
    requireValid(n<=available);
    used.set(key,n);
    covered++;
    if (defect.origin==="ai") {
      const heads=ai.get(defect.rule)??new Set<string>();
      heads.add(s.head);
      ai.set(defect.rule,heads);
    }
  }
  const recurringAI=[...ai].map(([rule,set])=>({rule,commits:set.size})).filter(x=>x.commits>1)
    .sort((a,b)=>b.commits-a.commits || a.rule.localeCompare(b.rule)).slice(0,12);
  return {confirmed,escaped,covered,escapeRate:confirmed?escaped/confirmed:null,
    ruleCoverage:confirmed?covered/confirmed:null,aiAuthored,recurringAI};
}

export function repoHealth(root:string,inbox:string,repo:string,file:string,id:number,
  labelFile?:string,windowDays=1) {
  const b=readBrief(root,inbox,repo);
  const h=history.parse(readExternal(root,file,undefined,1024*1024,true));
  const last=h.scans.at(-1)!;
  const now=Date.now(),end=Date.parse(h.briefAt);
  requireValid(!b.pull && !b.warnings?.length && b.behavior==="unverified" &&
    h.repository===repo.toLowerCase() && h.id===id && h.briefAt===b.generatedAt &&
    now-end<=7200000 && end-now<=60000 && "head" in last &&
    last.head===b.head && (last.base??null)===b.base && last.findings===b.findings &&
    last.blockers===b.blockers && verdict(last)===b.verdict &&
    (last.delta?verdict(last.delta):last.base?"unchanged":undefined)===b.comparison &&
    last.delta?.findings===b.newFindings);
  // Even a truncated brief must be a possible subset of the latest counts.
  const remaining=new Map<string,number>();
  for (const [scope,source] of [["inventory",last],["new",last.delta]] as const) {
    for (const [key,n,blocked] of source?.rules??[]) {
      remaining.set(scope+"/blocker/"+key,blocked);
      remaining.set(scope+"/review/"+key,n-blocked);
    }
  }
  for (const t of b.tasks) {
    const key=t.scope+"/"+t.priority+"/"+t.rule;
    const available=remaining.get(key)??0;
    requireValid(available>0);
    remaining.set(key,available-1);
  }
  requireValid(h.scans.every((s,i)=>s.at<=end && (!i || s.at>h.scans[i-1]!.at)));
  const samples=h.scans.filter(s=>s.at>=now-windowDays*86400000);
  requireValid(samples.length);
  const commits=new Map<string,Scan>(),changes=new Map<string,NonNullable<Scan["delta"]>>();
  const rescans:z.infer<typeof healthReport>["rescans"]=[];
  let previous:Scan|undefined,gaps=0,unlinkedComparisons=0;
  for (const s of samples) {
    if ("gap" in s) {
      gaps++;
      previous=undefined;
      continue;
    }
    const prior=commits.get(s.head);
    if (prior && (prior.inputs!==s.inputs || !isDeepStrictEqual(prior.rules,s.rules))) {
      const before=new Map(prior.rules.map(r=>[r[0],r]));
      const after=new Map(s.rules.map(r=>[r[0],r]));
      const changed=[...new Set([...before.keys(),...after.keys()])]
        .filter(key=>!isDeepStrictEqual(before.get(key),after.get(key)))
        .map(rule=>({rule,previous:before.get(rule)?.[1]??0,current:after.get(rule)?.[1]??0}))
        .sort((a,b)=>Math.abs(b.current-b.previous)-Math.abs(a.current-a.previous));
      rescans.push({head:s.head,at:new Date(s.at).toISOString(),
        changedRules:changed.length,largestChange:changed[0]??null,
        previousFindings:prior.findings,findings:s.findings,previousBlockers:prior.blockers,
        blockers:s.blockers,previousInputs:prior.inputs,inputs:s.inputs});
    }
    if (s.delta) {
      if (!prior && previous?.head===s.base) changes.set(s.head,s.delta);
      else unlinkedComparisons++;
    }
    // A rescan replaces its inventory, never adds a new introduction.
    commits.delete(s.head);
    commits.set(s.head,s);
    previous=s;
  }
  const byRule=new Map<string,{rule:string,current:number,commits:number,introducedOn:number,newFindings:number}>();
  function row(rule:string) {
    if (!byRule.has(rule)) byRule.set(rule,{rule,current:0,commits:0,introducedOn:0,newFindings:0});
    return byRule.get(rule)!;
  }
  const timeline=[...commits.values()].map(s=>{
    for (const [key,n] of s.rules) {
      const r=row(key);
      r.commits++;
      if (s===last) r.current=n;
    }
    const delta=changes.get(s.head);
    for (const [key,n] of delta?.rules??[]) {
      const r=row(key);
      r.introducedOn++;
      r.newFindings+=n;
    }
    return {head:s.head,at:new Date(s.at).toISOString(),inputs:s.inputs,findings:s.findings,
      blockers:s.blockers,newFindings:delta?.findings??null};
  });
  const rules=[...byRule.values()].sort((a,b)=>b.introducedOn-a.introducedOn ||
    b.current-a.current || b.commits-a.commits || a.rule.localeCompare(b.rule)).slice(0,12).map(r=>{
    const {suggestion,verify}=item({rule:r.rule,file:null,line:null,priority:"review"},"inventory");
    return {...r,suggestion,verify};
  });
  return healthReport.parse({repository:h.repository,id,reviewedCommit:last.head,generatedAt:h.briefAt,windowDays,
    firstScanAt:new Date(samples[0]!.at).toISOString(),scans:samples.length,gaps,distinctCommits:commits.size,
    changedMeasurements:rescans.length,rescans,comparedCommits:changes.size,unlinkedComparisons,
    timeline,rules,omittedRules:byRule.size-rules.length,
    outcomes:labelFile?outcomes(root,labelFile,h.repository,id,commits):null,behavior:"unverified",verifiedPatch:false});
}
