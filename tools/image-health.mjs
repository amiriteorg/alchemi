// Operator-side only. No pulls, tags or candidate commands. List local
// image IDs once per sample using the runner's socket and clean environment.
import {spawnSync} from "node:child_process";

export function inventory(socket,home,run=spawnSync) {
  const result=run("docker",["--host","unix://"+socket,"image","ls","--all","--quiet","--no-trunc"],{
    cwd:home,env:{PATH:process.env.PATH,HOME:home},encoding:"utf8",stdio:["ignore","pipe","ignore"],
    timeout:10000,killSignal:"SIGKILL",maxBuffer:4*1024*1024,
  });
  if (result.status!==0 || result.error || typeof result.stdout!=="string") return null;
  const ids=result.stdout.split("\n");
  if (ids.at(-1)==="") ids.pop();
  return ids.every(id=>/^sha256:[0-9a-f]{64}$/.test(id))?new Set(ids):null;
}

function pins(p) {
  return {contract:p.image,selection:p.selection?.image,integration:p.integration?.image,
    isolation:p.isolation?.image,rust:p.rust?.image,comparison:p.rust?.compareImage};
}

// Only this explicit operator command prints the requested image IDs.
export function imageReport(config,ids) {
  const projects=config.projects.map(p=>({repository:config.owner+"/"+p.name,id:p.id,
    images:Object.entries(pins(p)).filter(([,image])=>image).map(([role,image])=>({
      role,image,status:ids===null?"unavailable":ids.has(image)?"listed":"unlisted",
    }))}));
  const exitCode=projects.every(p=>p.images.every(i=>i.status==="listed"))?0:2;
  return {version:1,kind:"images",projects,exitCode};
}

// Report an observation alongside incomplete evidence, never a diagnosis
// of why a project failed. Leave independent results and approvals intact.
export function imageIssue(p,row,ids) {
  if (!row.verdict) return;
  const missing=job=>job?.behavior==="unverified" && !job.receiptSha256 && !job.approvalRequired && !job.inputChanges;
  const pending={contract:row.behavior==="unverified" && row.reason==="review",
    selection:missing(row.selection),integration:missing(row.integration),
    isolation:row.integration?.behavior==="passed" && row.isolation?.status==="unverified" && !row.isolation.receiptSha256,
    rust:missing(row.rust),comparison:missing(row.rust)};
  const roles=Object.entries(pins(p)).filter(([role,image])=>image && pending[role] && !ids?.has(image))
    .map(([role])=>role);
  if (roles.length) return {status:ids===null?"unavailable":"unlisted",roles};
}

export function recovered(p,issue,ids) {
  if (!issue || !ids) return false;
  const images=pins(p);
  return issue.status==="unavailable" || issue.roles.some(role=>ids.has(images[role]));
}
