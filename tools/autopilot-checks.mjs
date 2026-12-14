// Trusted host job. The static worker never receives a Docker socket.
import {createHash,randomUUID} from "node:crypto";
import {lstatSync,mkdirSync,mkdtempSync,readFileSync,readlinkSync,renameSync,rmdirSync,rmSync,writeFileSync} from "node:fs";
import {homedir,tmpdir} from "node:os";
import {isAbsolute,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {inspect} from "../crates/alchemi-cli/github-snapshot.mjs";
import {evidence} from "./github-org.mjs";

function requireValid(value) {
  if (!value) throw Error("Incomplete contract evidence");
}
function read(file,max=16*1024*1024) {
  const stat=lstatSync(file);
  requireValid(stat.isFile() && stat.size>0 && stat.size<=max);
  return readFileSync(file);
}
function directory(path) {
  const stat=lstatSync(path);
  requireValid(stat.isDirectory() && stat.uid===process.getuid() && !(stat.mode & 0o077));
}

// Report metadata can select only a commit within the operator's pinned project.
function revision(root,owner,name,id) {
  directory(root);
  const status=JSON.parse(read(join(root,"status.json"),4096));
  const age=Date.now()-Date.parse(status.finishedAt);
  requireValid(["clean","attention","incomplete"].includes(status.state) && age>=-60000 && age<=7200000 &&
    /^scan-\d{13}-[a-f0-9-]{36}$/.test(status.report) && readlinkSync(join(root,"latest"))===status.report);
  const dir=join(root,status.report);
  directory(dir);
  const summary=JSON.parse(read(join(dir,"summary.json")));
  requireValid(summary.version===1 && (summary.org??summary.user).toLowerCase()===owner);
  const matches=summary.repositories.filter(r=>r.id===id || r.name.toLowerCase()===name);
  const row=matches[0];
  requireValid(matches.length===1 && row.id===id && row.name.toLowerCase()===name &&
    ["review","blocked","no-new-findings"].includes(row.verdict) && /^(?!0{40}$)[a-f0-9]{40}$/.test(row.head));
  return {head:row.head,reviewedAt:status.finishedAt};
}

export function outcomes(report) {
  const {baseline:a,current:b,suiteChanged}=report.comparison;
  requireValid(suiteChanged===false && a.suiteId===b.suiteId && !a.skippedTests && !b.skippedTests &&
    /^[a-f0-9]{64}$/.test(report.snapshotId) && report.baselineId===report.snapshotId &&
    a.snapshotId===report.snapshotId && b.snapshotId===report.snapshotId &&
    isDeepStrictEqual(a.outcomes,b.outcomes) && isDeepStrictEqual(a.checks,b.checks) &&
    !Array.isArray(b.outcomes) && !Array.isArray(b.checks) && Object.keys(b.outcomes).length);
  const items=[...Object.entries(b.outcomes),...Object.entries(b.checks).map(([k,v])=>["project "+k,v])];
  requireValid(items.every(([,v])=>v==="passed" || v==="failed"));
  const failed=items.filter(([,v])=>v==="failed");
  const behavior=failed.length?"failed":"passed";
  requireValid(behavior===report.behavior);
  const {missingTools}=report;
  if (missingTools!==undefined) {
    requireValid(missingTools && typeof missingTools==="object" && !Array.isArray(missingTools) &&
      Object.keys(missingTools).length>0 && Object.entries(missingTools).every(([stage,tool])=>
        ["build","typecheck","test"].includes(stage) && b.checks[stage]==="failed" &&
        ["bun","eslint","jest","pnpm","tsc","tsx","vite","vitest"].includes(tool)));
    // Keep the associated stage visible even if more than twelve checks failed.
    failed.sort(([a],[b])=>Number(b.startsWith("project "))-Number(a.startsWith("project ")));
  }
  const labels=entries=>entries.slice(0,12).map(([k])=>/^[A-Za-z0-9_. -]{1,128}$/.test(k)?k:"other");
  return {behavior,total:items.length,failed:failed.length,failures:labels(failed),...(missingTools && {missingTools}),
    passed:labels(items.filter(([,v])=>v==="passed"))};
}

export async function checkProject(args,home=homedir(),analyze=inspect) {
  const s={type:"string"};
  const parsed=parseArgs({args,tokens:true,options:{
    repo:s,id:s,contract:s,sha256:s,workspace:s,"workspace-sha256":s,"sandbox-image":s,"docker-socket":s,
  }});
  const v=parsed.values;
  const repository=v.repo.toLowerCase();
  requireValid(/^[a-z0-9][a-z0-9-]{0,38}\/(?!\.+$)[a-z0-9_.-]{1,100}$/.test(repository));
  const [owner,name]=repository.split("/");
  const share=join(home,".local/share");
  const root=join(share,"alchemi",owner);
  const out=join(share,"alchemi-tests",owner);
  for (const dir of [join(share,"alchemi-tests"),out]) {
    mkdirSync(dir,{recursive:true,mode:0o700});
    directory(dir);
  }
  const file=join(out,name+".json");
  const lock=file+".lock";
  mkdirSync(lock,{mode:0o700});
  const publish=fields=>{
    const temp=file+"."+randomUUID();
    const result={version:1,kind:"contract",repository,generatedAt:new Date().toISOString(),...fields};
    writeFileSync(temp,JSON.stringify(result)+"\n",{flag:"wx",mode:0o600});
    renameSync(temp,file);
    return result;
  };
  let work,stage="configuration";
  try {
    publish({behavior:"unverified",stage:"running",head:null});
    const id=Number(v.id),image=v["sandbox-image"],socket=v["docker-socket"];
    const workspace=v.workspace!==undefined;
    const count=workspace?8:6;
    requireValid(parsed.tokens.length===count && Object.keys(v).length===count &&
      workspace===(v["workspace-sha256"]!==undefined) &&
      (process.env.ALCHEMI_PAUSED??"false")==="false" && Number.isSafeInteger(id) && id>0 && String(id)===v.id &&
      /^sha256:[a-f0-9]{64}$/.test(image) && isAbsolute(socket) && isAbsolute(v.contract));
    stage="contract";
    const bytes=read(v.contract,1024*1024);
    requireValid(createHash("sha256").update(bytes).digest("hex")===v.sha256);
    stage="inventory";
    const pin=revision(root,owner,name,id);
    work=mkdtempSync(join(tmpdir(),"alchemi-checks-"));
    const spec=join(work,"contract.json"),output=join(work,"review");
    writeFileSync(spec,bytes,{flag:"wx",mode:0o600});
    const runtime={spec,image,socket};
    if (workspace) {
      stage="workspace";
      requireValid(isAbsolute(v.workspace));
      const plan=read(v.workspace,2*1024*1024);
      requireValid(createHash("sha256").update(plan).digest("hex")===v["workspace-sha256"]);
      runtime.workspace=join(work,"workspace.json");
      writeFileSync(runtime.workspace,plan,{flag:"wx",mode:0o600});
    }
    stage="review";
    const {code}=await analyze({repository,head:pin.head,output,runtime,env:{PATH:process.env.PATH}});
    requireValid(code===0 || code===1);
    stage="evidence";
    const report=evidence(output,pin.head,code,runtime);
    requireValid(report.workspaceSha256===v["workspace-sha256"]);
    if (workspace) requireValid(["build","typecheck","test"].some(key=>Object.hasOwn(report.comparison.current.checks,key)));
    const summary=outcomes(report);
    requireValid(isDeepStrictEqual(pin,revision(root,owner,name,id)));
    return publish({...pin,id,image,contractSha256:v.sha256,...(workspace && {workspaceSha256:report.workspaceSha256}),...summary});
  } catch {
    return publish({behavior:"unverified",stage,head:null});
  } finally {
    try { if (work) rmSync(work,{force:true,recursive:true}); }
    finally { rmdirSync(lock); }
  }
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  process.umask(0o077);
  try {
    const result=await checkProject(process.argv.slice(2));
    console.log(JSON.stringify(result));
    process.exitCode={passed:0,failed:1,unverified:2}[result.behavior];
  } catch {
    console.error("Could not start checks. Verify arguments, directory ownership and job lock.");
    process.exitCode=2;
  }
}
