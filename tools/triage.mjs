#!/usr/bin/env node
// Trusted operator entry point. No GitHub, project checkout or execution required.
import {lstatSync,mkdirSync,readFileSync,writeFileSync} from "node:fs";
import {join,resolve} from "node:path";
import {parseArgs} from "node:util";
import {fileURLToPath} from "node:url";
import {evidence} from "./github-org.mjs";
import {item} from "./agent-brief.mjs";
import {render} from "./triage-view.mjs";

const codes=new Map([["no-new-findings",0],["review",1],["blocked",1],["incomplete",2]]);
const policies=["blocker","security","any","new-blocker","new-security","new-any"];
const sha=value=>typeof value==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(value);
const validName=name=>typeof name==="string" && /^[a-z0-9_.-]{1,100}$/i.test(name) && !/^\.+$/.test(name);
function requireValid(value) {
  if (!value) throw Error("Invalid static triage evidence");
}

function readFile(path) {
  const stat=lstatSync(path);
  requireValid(stat.isFile() && stat.size>0 && stat.size<=16*1024*1024);
  return JSON.parse(readFileSync(path,"utf8"));
}

const read=(root,name)=>readFile(join(root,name));

// Reopen the original inventories. The limited issue queue is never a denominator.
export function readRun(root) {
  const q=read(root,"queue.json"), s=read(root,"summary.json");
  requireValid(q.version===1 && s.version===1 && q.org===s.org &&
    Array.isArray(s.repositories) && s.repositories.length<=50 &&
    q.repositories.length===s.repositories.length && q.exitCode===s.exitCode &&
    s.exitCode===Math.max(...s.repositories.map(row=>codes.get(row.verdict))));
  const repositories=s.repositories.map((row,i)=>{
    const entry=q.repositories[i];
    for (const key of ["name","id","head","verdict","findings","blockers"]) {
      requireValid(row[key]===entry[key]);
    }
    const {name,id,head,verdict}=row;
    const project={name,id,head,verdict};
    if (verdict==="incomplete" && row.findings===undefined) return project;
    requireValid(Number.isSafeInteger(id) && id>0 && row.behavior==="unverified");
    const dir=join(root,"repo-"+id);
    requireValid(lstatSync(dir).isDirectory());
    const report=evidence(dir,head,codes.get(verdict));
    requireValid(report.verdict===verdict && row.findings===report.findings.length &&
      row.blockers===report.findings.filter(f=>f.priority==="blocker").length);
    return {...project,report};
  });
  return {org:q.org,generatedAt:q.generatedAt,repositories};
}

function project(row) {
  const {name,id,head,verdict,report}=row;
  requireValid(validName(name) &&
    codes.has(verdict) && (id===undefined || Number.isSafeInteger(id) && id>0) &&
    (head===undefined || sha(head)));
  const result={name,id,head,verdict,groups:[],findings:null};
  if (!report) {
    requireValid(verdict==="incomplete");
    return result;
  }
  requireValid(id && sha(head) && report.version===1 && report.headCommit===head &&
    report.baseCommit===head && report.verdict===verdict && report.behavior==="unverified" &&
    !report.comparison && Array.isArray(report.findings) && Array.isArray(report.unparsed) &&
    (verdict==="incomplete" || report.unparsed.length===0));
  const groups=new Map();
  for (const f of report.findings) {
    requireValid(["blocker","review"].includes(f.priority) && typeof f.rule==="string" &&
      /^[a-z0-9._-]{1,128}$/i.test(f.rule));
    const {rule,file,line,priority,suggestion,verify}=item(f,"inventory");
    const key=JSON.stringify([rule,file,priority]);
    if (!groups.has(key)) groups.set(key,{rule,file,priority,suggestion,verify,
      security:rule.startsWith("alchemi.security."),lines:[]});
    groups.get(key).lines.push(line);
  }
  result.groups=[...groups.values()];
  result.findings=report.findings.length;
  const blocked=result.groups.some(g=>g.priority==="blocker");
  requireValid(verdict==="incomplete" || verdict===(blocked?"blocked":result.findings?"review":"no-new-findings"));
  return result;
}

function normalize(run) {
  const {org,generatedAt,repositories}=run;
  requireValid(typeof org==="string" && /^[a-z0-9][a-z0-9-]{0,38}$/i.test(org) &&
    new Date(generatedAt).toISOString()===generatedAt &&
    Array.isArray(repositories) && repositories.length>0 && repositories.length<=50);
  const projects=repositories.map(project);
  const ids=projects.filter(p=>p.id).map(p=>p.id);
  requireValid(new Set(ids).size===ids.length &&
    new Set(projects.map(p=>p.name.toLowerCase())).size===projects.length);
  return {org,generatedAt,projects};
}

// The operator chooses the denominator independently of both runs. Names are
// display labels only. A replacement at the same name must not satisfy an ID.
export function validateScope(expected,org) {
  const {version,org:owner,maxAgeHours,repositories}=expected;
  requireValid(version===1 && Object.keys(expected).length===4 &&
    typeof owner==="string" && owner.toLowerCase()===org.toLowerCase() &&
    Number.isSafeInteger(maxAgeHours) && maxAgeHours>=1 && maxAgeHours<=24*365 &&
    Array.isArray(repositories) && repositories.length>0 && repositories.length<=50);
  const names=new Set(),ids=new Set();
  for (const entry of repositories) {
    const {id,name,head}=entry;
    requireValid(Object.keys(entry).length===(head===undefined?2:3) &&
      (head===undefined || sha(head)) && Number.isSafeInteger(id) && id>0 &&
      validName(name) && !ids.has(id) && !names.has(name.toLowerCase()));
    names.add(name.toLowerCase());
    ids.add(id);
  }
  return [...ids];
}

function checkCoverage(expected,org,generatedAt,projects,missing) {
  const requiredIds=validateScope(expected,org);
  const {repositories,maxAgeHours}=expected;
  const headMismatches=[];
  let complete=0;
  for (const {id,name,head} of repositories) {
    const found=projects.find(p=>p.id===id);
    if (found) {
      if (head && found.head && head!==found.head) headMismatches.push({id,expectedHead:head});
      else if (found.verdict!=="incomplete") complete++;
    } else if (!missing.some(p=>p.id===id)) {
      missing.push({id,name});
    }
  }
  const now=new Date();
  const age=now.getTime()-Date.parse(generatedAt);
  const freshness=age<0?"future":age>maxAgeHours*3600000?"stale":"fresh";
  return {requiredIds,complete,headMismatches,checkedAt:now.toISOString(),maxAgeHours,freshness};
}

export function triage(current,previous,policy="blocker",expected) {
  const {org,generatedAt,projects}=normalize(current);
  const before=previous && normalize(previous);
  const changesOnly=policy.startsWith("new-");
  requireValid(policies.includes(policy) && (!changesOnly || before));
  if (before) requireValid(before.org.toLowerCase()===org.toLowerCase() && before.generatedAt<generatedAt);
  const prior=new Map(before?.projects.filter(p=>p.id).map(p=>[p.id,p]));
  const missing=before?.projects.filter(old=>!old.id || !projects.some(p=>p.id===old.id))
    .map(({name,id})=>({name,id}))??[];
  const coverage=expected===undefined?undefined:checkCoverage(expected,org,generatedAt,projects,missing);
  const moved=new Set(coverage?.headMismatches.map(m=>m.id));
  const totals={findings:0,blockers:0,security:0,added:0,decreased:0,gaps:0,matched:0};
  const key=g=>JSON.stringify([g.rule,g.file,g.priority]);
  const filter=policy.replace(/^new-/,"");
  for (const p of projects) {
    const old=prior.get(p.id);
    const complete=p.verdict!=="incomplete";
    const comparable=complete && old && old.verdict!=="incomplete";
    const limited=comparable && (p.groups.some(g=>!g.file) || old.groups.some(g=>!g.file));
    p.baseline=!before?"none":!complete?"incomplete":!old?"unmatched":!comparable?"incomplete":"compared";
    if (limited) p.baseline="limited";
    if (!complete || moved.has(p.id) || (changesOnly && (!comparable || limited))) totals.gaps++;
    if (comparable) p.previousHead=old.head;
    const groups=new Map(comparable && !limited?old.groups.map(g=>[key(g),g]):[]);
    for (const g of p.groups) {
      const n=g.lines.length;
      totals.findings+=n;
      if (g.priority==="blocker") totals.blockers+=n;
      if (g.security) totals.security+=n;
      if (comparable && !limited) {
        g.delta=n-(groups.get(key(g))?.lines.length??0);
        groups.delete(key(g));
        totals.added+=Math.max(0,g.delta);
        totals.decreased+=Math.max(0,-g.delta);
      }
      const selected=filter==="any" || (filter==="security"?g.security:g.priority==="blocker");
      g.matched=selected?(changesOnly?Math.max(0,g.delta??0):n):0;
      totals.matched+=g.matched;
    }
    p.absent=[];
    for (const g of groups.values()) {
      p.absent.push({rule:g.rule,file:g.file,priority:g.priority,count:g.lines.length});
      totals.decreased+=g.lines.length;
    }
  }
  if (coverage && coverage.freshness!=="fresh") totals.gaps++;
  totals.gaps+=missing.length;
  const exitCode=totals.gaps?2:totals.matched?1:0;
  return {version:1,org,generatedAt,previousAt:before?.generatedAt,behavior:"unverified",
    policy,exitCode,totals,missing,projects,...(coverage && {coverage})};
}

export function writeTriage(output,report) {
  const html=render(report);
  mkdirSync(output,{mode:0o700});
  const opts={mode:0o600,flag:"wx"};
  writeFileSync(join(output,"index.html"),html,opts);
  writeFileSync(join(output,"triage.json"),JSON.stringify(report)+"\n",opts);
  const {findings,matched,gaps}=report.totals;
  return {code:report.exitCode,text:`Alchemi triage · ${findings} findings · ${matched} policy matches · ${gaps} gaps · behavior unverified`};
}

export function runTriage(args) {
  const string={type:"string"};
  const {values:v}=parseArgs({args,options:{run:string,previous:string,output:string,"fail-on":string,expect:string}});
  requireValid(v.run && v.output && v.previous!=="");
  const expected=v.expect===undefined?undefined:readFile(v.expect);
  return writeTriage(v.output,triage(readRun(v.run),v.previous && readRun(v.previous),v["fail-on"],expected));
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const result=runTriage(process.argv.slice(2));
    console.log(result.text);
    process.exitCode=result.code;
  } catch {
    console.error("Triage unavailable. Check checker bundles, expected scope, policy, timestamps and fresh output directory.");
    process.exitCode=2;
  }
}
