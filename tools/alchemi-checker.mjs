#!/usr/bin/env node
// Run from a trusted cron job. The scan has no issue or pull request write capability.
import {createHash} from "node:crypto";
import {readFileSync,writeFileSync} from "node:fs";
import {join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";
import {organization} from "./github-org.mjs";
import {item} from "./agent-brief.mjs";

// A small set of test checks with concrete negative controls. Never forward
// security matches, snippets, diagnostic prose or arbitrary project rules.
const rules=new Set(["testing.zero-fallback","testing.unchecked-snapshot",
  "testing.early-success","alchemi.quality.focused-test"]);

export function proposals(row,report) {
  if (row.verdict==="incomplete") return [];
  if (!Number.isSafeInteger(row.id) || row.id<=0 || !/^[a-f0-9]{40}$/.test(row.head) ||
      !["blocked","review","no-new-findings"].includes(row.verdict) ||
      report.version!==1 || report.headCommit!==row.head || report.baseCommit!==row.head ||
      report.verdict!==row.verdict || report.behavior!=="unverified" ||
      report.comparison || report.unparsed.length) throw Error("Incomplete or mismatched inventory");
  const work=new Map();
  for (const f of report.findings) {
    if (!rules.has(f.rule)) continue;
    const {file,line,rule,suggestion,verify}=item(f,"inventory");
    if (!file || !line || /(^|\/)(?:fixtures?|vendor|node_modules|generated|dist|target|third_party|examples?)(\/|$)/i.test(file)) continue;
    // Keep an issue discoverable after a line shift or an unrelated commit.
    const key=createHash("sha256").update(JSON.stringify(["alchemi-checker/v1",row.id,rule,file])).digest("hex");
    if (!work.has(key)) work.set(key,{key,file,line,rule,suggestion,verify});
    if (work.size===12) break;
  }
  return [...work.values()];
}

export async function check(args,env,request,analyze) {
  const string={type:"string"};
  const {values:v}=parseArgs({args,options:{org:string,output:string,repo:{...string,multiple:true,default:[]}}});
  if (!v.org || !v.output) throw Error("Missing org or output");
  const selection=v.repo.length?v.repo.flatMap(name=>["--repo",name]):["--all"];
  const {code}=await organization(["--org",v.org,"--output",v.output,...selection],env,request,analyze);
  return writeQueue(v.org,v.output,code);
}

export function writeQueue(org,output,code) {
  const read=file=>JSON.parse(readFileSync(join(output,file),"utf8"));
  const summary=read("summary.json");
  const repositories=summary.repositories.map(row=>{
    const {id,name,head,verdict,findings,blockers,error}=row;
    const candidates=verdict==="incomplete"?[]:proposals(row,read("repo-"+id+"/review.json"));
    return {id,name,head,verdict,findings,blockers,error,candidates};
  });
  const queue={version:1,org,generatedAt:new Date().toISOString(),exitCode:code,repositories};
  writeFileSync(join(output,"queue.json"),JSON.stringify(queue,null,2)+"\n",{flag:"wx",mode:0o600});
  const pending=repositories.reduce((n,r)=>n+r.candidates.length,0);
  const gaps=repositories.filter(r=>r.verdict==="incomplete").length;
  return {code,text:`Alchemi checked ${repositories.length} repositories. ${gaps} incomplete. ${pending} test findings to reproduce. See private queue.json and digest.md.`};
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    process.umask(0o077);
    const {code,text}=await check(process.argv.slice(2),process.env);
    console.log(text);
    process.exitCode=code;
  } catch {
    console.error("Checker incomplete. Verify GitHub access, --org and a fresh --output directory.");
    process.exitCode=2;
  }
}
