// One read-only worker per GitHub owner. Never accept execution or publication flags here.
import {lstatSync, readFileSync, readdirSync, readlinkSync, renameSync, rmSync, symlinkSync, writeFileSync} from "node:fs";
import {join,resolve} from "node:path";
import {randomUUID} from "node:crypto";
import {parseArgs} from "node:util";
import {fileURLToPath} from "node:url";
import {validPullScope} from "./github-pulls.mjs";
import {organization} from "./github-org.mjs";

const runName=/^scan-\d{13}-[0-9a-f-]{36}$/;
const read=file=>JSON.parse(readFileSync(file,"utf8"));
function pointer(root,key) {
  const path=join(root,key);
  if (!lstatSync(path,{throwIfNoEntry:false})) return;
  const value=readlinkSync(path);
  if (!runName.test(value) || !lstatSync(join(root,value)).isDirectory()) throw Error("Invalid report pointer");
  return value;
}
function point(root,key,value) {
  const temp=join(root,".pointer-"+randomUUID());
  symlinkSync(value,temp);
  renameSync(temp,join(root,key));
}
function status(root,value,log) {
  const temp=join(root,".status-"+randomUUID());
  writeFileSync(temp,JSON.stringify(value)+"\n",{flag:"wx",mode:0o600});
  renameSync(temp,join(root,"status.json"));
  log(JSON.stringify(value));
}

// Carry forward the last usable pin for each project independently. A missing
// project or a reused name/ID requires the operator to review the scope.
function savePins(root,name,report,previous) {
  const prior=previous ? read(join(root,previous,"pins.json")).repositories : [];
  const pins=new Map(prior.map(p=>[p.name.toLowerCase(),p]));
  let updated=false;
  for (const row of report.repositories) {
    if (!row.head || row.verdict==="incomplete" ||
        (row.changes?.verdict==="incomplete" && row.changes.error!=="no-matching-pin")) continue;
    const key=row.name.toLowerCase();
    const old=pins.get(key);
    if (old ? old.id!==row.id : pins.size>=50 || prior.some(p=>p.id===row.id)) continue;
    pins.set(key,{name:row.name,id:row.id,head:row.head});
    updated=true;
  }
  if (!updated) return;
  const {version,org,user,selection}=report;
  const record={version,org,user,selection,repositories:[...pins.values()]};
  writeFileSync(join(root,name,"pins.json"),JSON.stringify(record)+"\n",{flag:"wx",mode:0o600});
  point(root,"baseline",name);
}

export function settings(args) {
  const string={type:"string"};
  const v=parseArgs({args,options:{
    "pull-repo":{...string,multiple:true,default:[]},
    org:string,user:string,repo:{...string,multiple:true,default:[]},token:{type:"boolean"},
  }}).values;
  if ((v.org===undefined)===(v.user===undefined) || !/^[a-zA-Z0-9][a-zA-Z0-9-]{0,38}$/.test(v.org??v.user) ||
      !validPullScope(v["pull-repo"],v.repo) || v.repo.length>50 || v.repo.some(n=>!/^[a-zA-Z0-9_.-]{1,100}$/.test(n)||/^\.+$/.test(n))) throw Error("Invalid scope");
  return v;
}

export async function cycle(root,v,scan=organization,log=console.log) {
  const name="scan-"+Date.now()+"-"+randomUUID();
  const output=join(root,name);
  const startedAt=new Date().toISOString();
  status(root,{state:"running",startedAt},log);
  try {
    const env={PATH:process.env.PATH};
    if (v.token) env.ALCHEMI_GITHUB_TOKEN=readFileSync("/run/alchemi-token","utf8").trim();
    const args=v.org?["--org",v.org]:["--user",v.user];
    args.push(...(v.repo.length?v.repo.flatMap(n=>["--repo",n]):["--all"]),"--output",output);
    for (const project of v["pull-repo"]??[]) args.push("--pull-repo",project);
    const previous=pointer(root,"baseline");
    if (previous) args.push("--since",join(root,previous,"pins.json"));
    const {code}=await scan(args,env);
    const report=read(join(output,"summary.json"));
    if (report.exitCode!==code || ![0,1,2].includes(code) || !report.repositories.length) throw Error("Incomplete summary");
    if (v["pull-repo"]?.length && (!Array.isArray(report.pulls?.projects) ||
        report.pulls.projects.length!==v["pull-repo"].length || ![0,1,2].includes(report.pulls.exitCode) ||
        code<report.pulls.exitCode)) throw Error("Incomplete PR summary");
    point(root,"latest",name);
    savePins(root,name,report,previous);
    const keep=pointer(root,"baseline");
    for (const old of readdirSync(root).filter(n=>runName.test(n)).sort().reverse().slice(24)) {
      if (old!==keep && old!==name) rmSync(join(root,old),{recursive:true,force:true});
    }
    const result={state:["clean","attention","incomplete"][code],startedAt,finishedAt:new Date().toISOString(),
      report:name,repositories:report.repositories.length,exitCode:code,changes:report.changes?.exitCode,pulls:report.pulls?.exitCode};
    status(root,result,log);
    return result;
  } catch {
    // The last usable report stays available. A failed attempt can never look clean.
    const result={state:"failed",startedAt,finishedAt:new Date().toISOString(),exitCode:2};
    status(root,result,log);
    return result;
  }
}

async function serve(v) {
  let timer,active=false;
  async function run() {
    if (active) return;
    active=true;
    clearTimeout(timer);
    try { await cycle("/reports",v); }
    finally {
      active=false;
      timer=setTimeout(run,3600000);
    }
  }
  process.on("SIGUSR2",run);
  await run();
}
if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  process.umask(0o077);
  await serve(settings(process.argv.slice(2)));
}
