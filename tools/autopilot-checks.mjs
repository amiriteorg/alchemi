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

// Resolve the requested PR from one completed scan. Derive every path from
// operator input and check the private export against both static reports.
function pullRevision(dir,summary,owner,name,id,number,reviewedAt) {
  const projects=summary.pulls.projects.filter(p=>p.id===id || p.name.toLowerCase()===name);
  const project=projects[0];
  requireValid(projects.length===1 && project.id===id && project.name.toLowerCase()===name && !project.error);
  const requests=project.requests.filter(r=>r.number===number);
  const row=requests[0];
  requireValid(requests.length===1 && !row.error && Number.isSafeInteger(row.id) && row.id>0 &&
    project.requests.filter(r=>r.id===row.id).length===1 && typeof row.draft==="boolean" &&
    [row.head,row.base,row.target].every(v=>typeof v==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(v)) &&
    row.head!==row.target && row.head!==row.base && row.inbox==="pulls/inbox/"+name+"/pr-"+number+".json");
  const folder=join(dir,"pulls","repo-"+id,"pr-"+number,"repo-"+id);
  function checked(path,record,base) {
    requireValid(record.behavior==="unverified" && ["review","blocked","no-new-findings"].includes(record.verdict));
    const r=evidence(path,row.head,record.verdict==="no-new-findings"?0:1,undefined,base);
    requireValid(r.verdict===record.verdict && r.findings.length===record.findings &&
      r.verdict===(record.blockers?"blocked":record.findings?"review":"no-new-findings") &&
      r.findings.filter(f=>f.priority==="blocker").length===record.blockers &&
      typeof r.snapshotId==="string" && /^[a-f0-9]{64}$/.test(r.snapshotId));
    return r.snapshotId;
  }
  requireValid(checked(folder,row)===checked(join(folder,"changes"),row.changes,row.base));
  const brief=JSON.parse(read(join(dir,row.inbox),65536));
  const pull={number,id:row.id,repositoryId:id,draft:row.draft,target:row.target,newBlockers:row.changes.blockers};
  const briefAt=brief.generatedAt;
  requireValid(brief.version===1 && brief.repository.toLowerCase()===owner+"/"+name &&
    brief.head===row.head && brief.base===row.base && brief.behavior==="unverified" && brief.verifiedPatch===false &&
    brief.verdict===row.verdict && brief.findings===row.findings && brief.blockers===row.blockers &&
    brief.comparison===row.changes.verdict && brief.newFindings===row.changes.findings &&
    isDeepStrictEqual(brief.pull,pull) && new Date(briefAt).toISOString()===briefAt &&
    Date.parse(briefAt)<=Date.parse(reviewedAt) && Date.now()-Date.parse(briefAt)<=7200000);
  return {head:row.head,base:row.base,pull,briefAt,reviewedAt};
}

// Report metadata can select only a commit within the operator's pinned project.
function revision(root,owner,name,id,{template,pr,selection,integration}={}) {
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
    !row.error && typeof row.head==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(row.head));
  if (row.verdict==="incomplete" && template) {
    // A named template may contain a placeholder. Require its exact static
    // bundle and keep the original incomplete verdict in the job summary.
    const report=evidence(join(dir,"repo-"+id),row.head,2);
    const blockers=report.findings.filter(f=>f.priority==="blocker");
    requireValid(row.blockers===1 && blockers.length===1 && blockers[0].rule==="syntax.parse" &&
      blockers[0].file===template && isDeepStrictEqual(report.unparsed,[template]));
    return {head:row.head,reviewedAt:status.finishedAt,staticIncomplete:true};
  }
  requireValid(["review","blocked","no-new-findings"].includes(row.verdict));
  if (pr) {
    requireValid([0,1,2].includes(status.pulls) && status.pulls===summary.pulls.exitCode &&
      new Date(status.finishedAt).toISOString()===status.finishedAt);
    return pullRevision(dir,summary,owner,name,id,pr,status.finishedAt);
  }
  if (selection || integration) {
    const brief=JSON.parse(read(join(dir,"agents",name+".json"),65536));
    if (integration) requireValid(!brief.warnings?.length);
    requireValid(brief.version===1 && brief.repository.toLowerCase()===owner+"/"+name &&
      brief.head===row.head && brief.verdict===row.verdict && !brief.pull && brief.verifiedPatch===false &&
      brief.behavior==="unverified" && new Date(brief.generatedAt).toISOString()===brief.generatedAt &&
      Date.parse(brief.generatedAt)<=Date.parse(status.finishedAt) && Date.now()-Date.parse(brief.generatedAt)<=7200000);
    return {head:row.head,briefAt:brief.generatedAt,reviewedAt:status.finishedAt};
  }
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

// The trusted renderer computes the verdict. Verify its binding to this job
// before publishing the private report, keeping all browser prose out of logs.
function renderResult(bytes,code,head,render,plan,digest) {
  const r=JSON.parse(bytes);
  const behavior=code===0?"passed":"failed";
  requireValid(r.version===1 && r.commit===head && r.planSha256===digest &&
    r.pythonImage===render.python && r.browserImage===render.browser &&
    r.inputs===plan.files.length && r.status===behavior && /^[a-f0-9]{64}$/.test(r.pageSha256) &&
    Number.isInteger(r.pageBytes) && r.pageBytes>0 && r.pageBytes<=8*1024*1024 &&
    Array.isArray(r.attempts) && r.attempts.length===2);
  const attempts=r.attempts.map(visits=>{
    requireValid(Array.isArray(visits) && visits.length===plan.journeys.length && visits.length>=1 && visits.length<=8);
    return visits.map(({result:v,issues},i)=>{
      const j=plan.journeys[i];
      requireValid(v.page==="index.html" && v.viewport===j.viewport && v.blockedRequests===0 &&
        v.assertions===j.expect.length && Number.isInteger(v.completedSteps) && v.completedSteps>=0 &&
        v.completedSteps<=(j.steps?.length??0) && Array.isArray(v.mismatches) && Array.isArray(v.accessibility) &&
        Array.isArray(issues) && v.status===(issues.some(e=>e.priority==="blocker")?"failed":"passed"));
      if (v.status==="passed") requireValid(!v.mismatches.length && v.overflowPx===0 && v.pageErrors===0 &&
        v.completedSteps===(j.steps?.length??0) && !v.accessibility.some(x=>["serious","critical"].includes(x.impact)));
      return [v.status,v.completedSteps,v.mismatches,v.selectors,v.reloadChecks,v.transition?.checks,
        v.pageErrors,v.accessibility,issues.map(e=>[e.rule,e.priority])];
    });
  });
  const failed=attempts[0].filter(([status])=>status==="failed").length;
  requireValid(isDeepStrictEqual(...attempts) && (failed>0)===(code===1));
  return {behavior,failed,total:attempts[0].length,reportSha256:createHash("sha256").update(bytes).digest("hex")};
}

export async function checkProject(args,home=homedir(),analyze=inspect) {
  const s={type:"string"};
  const parsed=parseArgs({args,tokens:true,options:{
    "integration-plan":s,"generated-helpers":{type:"boolean"},"package-files":{type:"boolean"},
    repo:s,id:s,pr:s,selection:s,"replay-original":{type:"boolean"},"compare-cases":{type:"boolean"},contract:s,sha256:s,workspace:s,"workspace-sha256":s,"sandbox-image":s,"docker-socket":s,
    "command-plan":s,"command-spec":s,"command-base":s,
    "rust-follow-inputs":{type:"boolean"},"rust-report":s,"rust-compare-image":s,plan:s,template:s,"python-image":s,"browser-image":s,
  }});
  const v=parsed.values;
  const repository=v.repo.toLowerCase();
  requireValid(/^[a-z0-9][a-z0-9-]{0,38}\/(?!\.+$)[a-z0-9_.-]{1,100}$/.test(repository));
  const [owner,name]=repository.split("/");
  const share=join(home,".local/share");
  const root=join(share,"alchemi",owner);
  const integration=v["integration-plan"]!==undefined;
  requireValid(integration || (!v["generated-helpers"] && !v["package-files"]));
  requireValid(!integration || Object.keys(v).every(key=>["repo","id","integration-plan","sha256",
    "sandbox-image","docker-socket","generated-helpers","package-files"].includes(key)));
  const rendering=v.plan!==undefined,selection=v.selection!==undefined;
  const rust=v["rust-report"]!==undefined,command=v["command-plan"]!==undefined;
  requireValid(command ? !rust && !selection && !rendering && v.contract===undefined :
    v["command-spec"]===undefined && v["command-base"]===undefined);
  const follow=!!v["rust-follow-inputs"];
  requireValid(!follow || rust && v.pr===undefined);
  requireValid(rust || v["rust-compare-image"]===undefined);
  requireValid(!rust || (!selection && !rendering && v.contract===undefined));
  const originals=v["compare-cases"]?"cases":v["replay-original"]===true;
  requireValid(!originals || selection);
  requireValid(!selection || (!rendering && v.contract===undefined));
  const pr=v.pr===undefined?undefined:Number(v.pr);
  if (pr!==undefined) requireValid(!rendering && Number.isSafeInteger(pr) && pr>0 && String(pr)===v.pr &&
    parsed.tokens.filter(t=>t.name==="pr").length===1);
  const store=join(share,integration?"alchemi-integration":command?"alchemi-command":rust?"alchemi-rust":selection?"alchemi-selected":rendering?"alchemi-render":"alchemi-tests");
  const out=join(store,owner);
  for (const dir of [store,out]) {
    mkdirSync(dir,{recursive:true,mode:0o700});
    directory(dir);
  }
  const receipt=join(out,"status",name+".json");
  if (rendering) {
    mkdirSync(join(out,"status"),{recursive:true,mode:0o700});
    directory(join(out,"status"));
  }
  let file=join(out,name+".json");
  if (pr) {
    let dir=out;
    for (const part of ["pulls","tests",name]) {
      dir=join(dir,part);
      mkdirSync(dir,{recursive:true,mode:0o700});
      directory(dir);
    }
    file=join(dir,"pr-"+pr+".json");
  }
  const lock=file+".lock";
  mkdirSync(lock,{mode:0o700});
  const replace=(target,data)=>{
    const temp=target+"."+randomUUID();
    writeFileSync(temp,data,{flag:"wx",mode:0o600});
    renameSync(temp,target);
  };
  const publish=(fields,bytes)=>{
    const result={version:1,kind:integration?"integration":command?"command":rust?"rust":selection?"selection":rendering?"render":"contract",repository,generatedAt:new Date().toISOString(),...fields};
    const metadata=JSON.stringify(result)+"\n";
    if (command) requireValid(Buffer.byteLength(metadata)<=65536);
    if (integration || selection || rust) requireValid(Buffer.byteLength(metadata)<=2*1024*1024);
    // Invalidate before replacing the report. Publish its digest last so
    // interrupted and overlapping reads cannot combine different runs.
    if (rendering && !bytes) replace(receipt,metadata);
    replace(file,bytes??metadata);
    if (rendering && bytes) replace(receipt,metadata);
    return result;
  };
  const incomplete=(stage,workspaceDrift)=>publish({behavior:"unverified",stage,head:null,
    ...(pr && {pr}),...(workspaceDrift && {workspaceDrift})});
  let work,stage="configuration";
  try {
    incomplete("running");
    const id=Number(v.id),image=v["sandbox-image"],socket=v["docker-socket"];
    const pinned=value=>/^sha256:[a-f0-9]{64}$/.test(value);
    const count=Object.keys(v).length;
    requireValid(parsed.tokens.length===count && (process.env.ALCHEMI_PAUSED??"false")==="false" &&
      Number.isSafeInteger(id) && id>0 && String(id)===v.id && isAbsolute(socket) && /^[a-f0-9]{64}$/.test(v.sha256));
    if (integration) {
      stage="integration-plan";
      const file=v["integration-plan"];
      requireValid(isAbsolute(file) && pinned(image));
      const {approveIntegration,runIntegration,validateIntegration}=await import("./scheduled-integration.mjs");
      const approval=()=>{
        const stat=lstatSync(file);
        requireValid(stat.uid===process.getuid() && (stat.mode & 0o777)===0o600);
        return approveIntegration(read(file,256*1024),v.sha256,repository,id,image,
          !!v["generated-helpers"],!!v["package-files"]);
      };
      const plan=approval();
      stage="inventory";
      const current=()=>revision(root,owner,name,id,{integration:true});
      const pin=current();
      stage="revision";
      requireValid(pin.head===plan.headCommit);
      stage="tests";
      const runs=await analyze({repository,head:pin.head,base:pin.head,env:{PATH:process.env.PATH},
        selected:context=>runIntegration(context,plan,socket)});
      stage="evidence";
      const validated=validateIntegration(plan,v.sha256,runs);
      requireValid(isDeepStrictEqual(pin,current()) && isDeepStrictEqual(plan,approval()));
      const result=publish({...pin,id,planSha256:v.sha256,plan,runs,behavior:validated.status});
      const {plan:privatePlan,runs:privateRuns,...summary}=result;
      const {reportFiles,observedFiles,collected,passed,failed,skipped,collectionChanges}=validated;
      return {...summary,reportFiles,observedFiles,collected,passed,failed,skipped,changedCollections:collectionChanges.length};
    }
    if (command) {
      const base=v["command-base"];
      requireValid(count===7+(pr?1:0)+(base===undefined?0:1) && pinned(image) &&
        isAbsolute(v["command-plan"]) && isAbsolute(v["command-spec"]) &&
        (base===undefined || /^(?!0{40}$)[a-f0-9]{40}$/.test(base)));
      stage="approval";
      const {approveCommand,runCommand,validateCommand}=await import("./scheduled-command.mjs");
      const approved=approveCommand(read(v["command-plan"],65536),v.sha256,image);
      stage="inventory";
      const current=()=>revision(root,owner,name,id,{selection:true,pr});
      const pin=current();
      if (pin.head!==approved.headCommit) return incomplete("approval-required");
      stage="contract";
      work=mkdtempSync(join(tmpdir(),"alchemi-command-"));
      const spec=join(work,"examples.json");
      writeFileSync(spec,read(v["command-spec"],2*1024*1024),{flag:"wx",mode:0o600});
      stage="tests";
      const trial=await analyze({repository,head:pin.head,base:base??pin.head,env:{PATH:process.env.PATH},
        selected:context=>runCommand(context,approved,spec,socket)});
      stage="evidence";
      const record=validateCommand(trial,approved);
      requireValid(isDeepStrictEqual(pin,current()));
      const {report,code,...summary}=publish({...pin,id,approvalSha256:v.sha256,...record});
      return {...summary,total:report.cases.length,failed:report.cases.filter(c=>c.behavior==="failed").length,
        unverified:report.cases.filter(c=>c.behavior==="unverified").length};
    }
    if (rust) {
      const other=v["rust-compare-image"];
      requireValid(count===6+(pr?1:0)+(other!==undefined?1:0)+(follow?1:0) && pinned(image) && isAbsolute(v["rust-report"]) &&
        (other===undefined || pinned(other) && other!==image));
      stage="approval";
      const {approveRust,runRust,validateRust,rustJobSummary}=await import("./scheduled-rust.mjs");
      const approval=()=>approveRust(read(v["rust-report"],(other?2:1)*1024*1024),v.sha256,image,other);
      const approved=approval();
      const primary=approved.original??approved;
      requireValid(!follow || primary.reason==="notRun");
      stage="inventory";
      const current=()=>revision(root,owner,name,id,{selection:true,pr});
      const pin=current();
      const followHead=pin.head!==primary.headCommit?pin.head:undefined;
      if (followHead && !follow) return incomplete("approval-required");
      stage="tests";
      const trial=await analyze({repository,head:pin.head,base:primary.headCommit,env:{PATH:process.env.PATH},
        selected:context=>runRust(context,approved,socket,followHead)});
      if (followHead && trial.approvalRequired) return incomplete("approval-required");
      stage="evidence";
      const record=validateRust(trial,approved,followHead);
      requireValid(isDeepStrictEqual(approval(),approved));
      requireValid(isDeepStrictEqual(pin,current()));
      const {report,code,...summary}=publish({...pin,id,approvalSha256:v.sha256,...record});
      return {...summary,...rustJobSummary(report)};
    }
    if (selection) {
      requireValid(count===6+(pr?1:0)+(v["replay-original"]?1:0)+(v["compare-cases"]?1:0) && pinned(image) && isAbsolute(v.selection));
      stage="selection";
      const {approve,runSelection,validateRun}=await import("./scheduled-selection.mjs");
      const approved=approve(read(v.selection,1024*1024),v.sha256,image);
      stage="inventory";
      const current=()=>revision(root,owner,name,id,{selection,pr});
      const pin=current();
      stage="tests";
      const trial=await analyze({repository,head:pin.head,base:approved.headCommit,env:{PATH:process.env.PATH},
        selected:context=>runSelection(context,approved,pin.head,socket,originals)});
      stage="evidence";
      const record=validateRun(trial,approved,pin.head,v.sha256,originals);
      requireValid(isDeepStrictEqual(pin,current()));
      const {report,changedTests,code,...summary}=publish({...pin,id,approvalSha256:v.sha256,...record});
      // Console logs contain counts and identifiers only. Keep paths in the private file.
      return {...summary,files:report.tests.length,changedTestFiles:changedTests.length};
    }
    if (rendering) {
      const python=v["python-image"],browser=v["browser-image"];
      requireValid(count===(v.template===undefined?7:8) && pinned(python) && pinned(browser) && isAbsolute(v.plan));
      stage="plan";
      const bytes=read(v.plan,2*1024*1024);
      requireValid(createHash("sha256").update(bytes).digest("hex")===v.sha256);
      const plan=JSON.parse(bytes);
      requireValid(plan.version===1 && typeof plan.commit==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(plan.commit) &&
        Array.isArray(plan.files) && (v.template===undefined || (/\.(m?js|html)$/.test(v.template) && plan.files.includes(v.template))));
      stage="inventory";
      const current=()=>revision(root,owner,name,id,{template:v.template});
      const pin=current();
      requireValid(pin.head===plan.commit || (Array.isArray(plan.followFiles) && plan.followFiles.length>0));
      work=mkdtempSync(join(tmpdir(),"alchemi-render-"));
      const render={plan:join(work,"plan.json"),python,browser,socket};
      const output=join(work,"report.json");
      writeFileSync(render.plan,bytes,{flag:"wx",mode:0o600});
      stage="render";
      const {code}=await analyze({repository,head:pin.head,base:plan.commit,output,render,env:{PATH:process.env.PATH}});
      requireValid(code===0 || code===1);
      stage="evidence";
      const report=read(output,65536);
      const summary=renderResult(report,code,pin.head,render,plan,v.sha256);
      requireValid(isDeepStrictEqual(pin,current()));
      return publish({...pin,id,planSha256:v.sha256,...summary},report);
    }
    const workspace=v.workspace!==undefined;
    requireValid(count===(workspace?8:6)+(pr?1:0) && workspace===(v["workspace-sha256"]!==undefined) &&
      pinned(image) && isAbsolute(v.contract));
    stage="contract";
    const bytes=read(v.contract,1024*1024);
    requireValid(createHash("sha256").update(bytes).digest("hex")===v.sha256);
    stage="inventory";
    const current=()=>revision(root,owner,name,id,{pr});
    const pin=current();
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
      runtime.diagnostics=join(work,"diagnostics.json");
      writeFileSync(runtime.workspace,plan,{flag:"wx",mode:0o600});
    }
    stage="review";
    const {code}=await analyze({repository,head:pin.head,output,runtime,env:{PATH:process.env.PATH}});
    if (workspace && code===2) {
      // Only a typed rejection from the trusted reviewer can explain a failed run.
      const result=JSON.parse(read(runtime.diagnostics,256));
      const {changed,total}=result.workspaceDrift;
      const plan=read(runtime.workspace,2*1024*1024);
      requireValid(isDeepStrictEqual(result,{workspaceDrift:{changed,total}}) &&
        Number.isInteger(changed) && Number.isInteger(total) && changed>0 && changed<=total && total<=1000 &&
        createHash("sha256").update(plan).digest("hex")===v["workspace-sha256"] &&
        total>=2 && total===JSON.parse(plan).files.length &&
        new Date(pin.reviewedAt).toISOString()===pin.reviewedAt &&
        isDeepStrictEqual(pin,current()));
      const {head:attemptedHead,...scope}=pin;
      return incomplete(stage,{changed,total,attemptedHead,...scope,workspaceSha256:v["workspace-sha256"]});
    }
    requireValid(code===0 || code===1);
    stage="evidence";
    const report=evidence(output,pin.head,code,runtime);
    requireValid(report.workspaceSha256===v["workspace-sha256"]);
    if (workspace) requireValid(["build","typecheck","test"].some(key=>Object.hasOwn(report.comparison.current.checks,key)));
    const summary=outcomes(report);
    requireValid(isDeepStrictEqual(pin,current()));
    return publish({...pin,id,image,contractSha256:v.sha256,...(workspace && {workspaceSha256:report.workspaceSha256}),...summary});
  } catch {
    return incomplete(stage);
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
