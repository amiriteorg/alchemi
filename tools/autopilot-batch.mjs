// Operator-only, one-shot public project checks. Never ship this job or
// give access to its plans or Docker socket in the static worker.
import {execFileSync,spawnSync} from "node:child_process";
import {createHash,randomUUID} from "node:crypto";
import {lstatSync,mkdirSync,mkdtempSync,readFileSync,readlinkSync,rmSync,rmdirSync,symlinkSync,unlinkSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {isAbsolute,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {cycle,settings} from "./autopilot.mjs";
import {checkProject} from "./autopilot-checks.mjs";
import {evidence,organization} from "./github-org.mjs";
import {inspect} from "../crates/alchemi-cli/github-snapshot.mjs";
import {item} from "./agent-brief.mjs";
import {imageIssue} from "./image-health.mjs";
import {startDelivery} from "./agent-delivery.mjs";
import {recheckMoved} from "./batch-recheck.mjs";

const digest=value=>typeof value==="string" && /^[a-f0-9]{64}$/.test(value);
const privateFile=path=>{
  const stat=lstatSync(path);
  if (stat.uid===process.getuid() && !(stat.mode & 0o077)) return stat;
};
function requirePlan(ok) {
  if (!ok) throw Error("Invalid batch plan or arguments");
}
function fields(value,names) {
  return value && Object.keys(value).length===names.length && names.every(k=>Object.hasOwn(value,k));
}

export function configuration(args) {
  const s={type:"string"};
  const {tokens,values:v}=parseArgs({args,tokens:true,options:{plan:s,sha256:s,directory:s,
    "docker-socket":s,"agent-directory":s,"file-review":{type:"boolean"},"embedded-python":{type:"boolean"},
    handoffs:{type:"boolean"},"recheck-moved":{type:"boolean"},"py-suites":{type:"boolean"},"compare-cases":{type:"boolean"},
    "py-integrations":{type:"boolean"},"py-isolation":{type:"boolean"},"py-prior-input":{type:"boolean"},"generated-helpers":{type:"boolean"},
    "rust-suites":{type:"boolean"},"rust-comparisons":{type:"boolean"},"rust-follow-inputs":{type:"boolean"},"package-files":{type:"boolean"},"py-challenges":{type:"boolean"},"py-regressions":{type:"boolean"},
    "py-proposal-discovery":{type:"boolean"},"py-proposal-suite":{type:"boolean"}}});
  const agentDirectory=v["agent-directory"];
  requirePlan(agentDirectory===undefined || v.handoffs && isAbsolute(agentDirectory) &&
    resolve(agentDirectory)===agentDirectory && agentDirectory!=="/");
  const embedded=v["embedded-python"];
  const files=v["file-review"] || v.handoffs;
  requirePlan(!embedded || files);
  const suites=!!v["py-suites"];
  const rust=!!v["rust-suites"],comparisons=!!v["rust-comparisons"],follow=!!v["rust-follow-inputs"];
  const compareCases=!!v["compare-cases"];
  const challenges=!!v["py-challenges"],regressions=!!v["py-regressions"];
  const discovery=!!v["py-proposal-discovery"],proposalSuite=!!v["py-proposal-suite"];
  requirePlan(suites || !(compareCases || challenges));
  const isolation=!!v["py-isolation"];
  const integrations=!!v["py-integrations"],helpers=!!v["generated-helpers"],packages=!!v["package-files"];
  const recheck=!!v["recheck-moved"];
  const count=4+[recheck,agentDirectory,embedded,v["file-review"],v.handoffs,suites,compareCases,challenges,regressions,discovery,proposalSuite,
    isolation,v["py-prior-input"],integrations,helpers,packages,rust,comparisons,follow].filter(Boolean).length;
  requirePlan(tokens.length===count && Object.keys(v).length===count && isAbsolute(v.plan) &&
    isAbsolute(v.directory) && isAbsolute(v["docker-socket"]) && digest(v.sha256));
  const file=privateFile(v.plan);
  requirePlan(file && file.isFile() && file.size>0 && file.size<=65536);
  const bytes=readFileSync(v.plan);
  requirePlan(createHash("sha256").update(bytes).digest("hex")===v.sha256);
  const plan=JSON.parse(bytes);
  const kind=Object.hasOwn(plan,"org")?"org":"user";
  requirePlan(fields(plan,["version",kind,"projects"]) && plan.version===1 &&
    typeof plan[kind]==="string" && Array.isArray(plan.projects) && plan.projects.length>=1 && plan.projects.length<=20);
  const owner=plan[kind].toLowerCase(),ownerArgs=["--"+kind,owner];
  const ids=new Map(),seen=new Set();
  for (const p of plan.projects) {
    const keys=["name","id","contract","sha256","image"];
    if (p?.integration!==undefined) {
      const job=p.integration;
      requirePlan(integrations && fields(job,["plan","sha256","image","generatedHelpers","packageFiles"]) &&
        typeof job.plan==="string" && isAbsolute(job.plan) && digest(job.sha256) &&
        typeof job.image==="string" && /^sha256:[a-f0-9]{64}$/.test(job.image) &&
        typeof job.generatedHelpers==="boolean" && typeof job.packageFiles==="boolean");
      keys.push("integration");
    }
    if (p?.isolation!==undefined) {
      const probe=p.isolation,job=p.integration;
      const path=x=>typeof x==="string" && x.length<=4096 && !/[\\:\x00-\x1f]/.test(x) &&
        x.split("/").every(part=>part && !part.startsWith("."));
      const prior=probe?.priorInput;
      if (prior!==undefined) requirePlan(v["py-prior-input"] && fields(prior,["commit","path","sha256"]) &&
        typeof prior.commit==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(prior.commit) &&
        path(prior.path) && Buffer.byteLength(prior.path)<=512 && digest(prior.sha256));
      requirePlan(isolation && job && probe && Object.keys(probe).every(k=>
        ["test","image","withoutHelpers","withoutPackages","omitFixtures","priorInput"].includes(k)) &&
        (probe.image || probe.withoutHelpers || probe.withoutPackages || probe.omitFixtures || prior) &&
        (probe.test===undefined || path(probe.test) && probe.test.endsWith(".py")) &&
        (probe.image===undefined || typeof probe.image==="string" && /^sha256:[a-f0-9]{64}$/.test(probe.image) &&
          probe.image!==job.image) &&
        (probe.withoutHelpers===undefined || probe.withoutHelpers===true && job.generatedHelpers) &&
        (probe.withoutPackages===undefined || probe.withoutPackages===true && job.packageFiles) &&
        (probe.omitFixtures===undefined || Array.isArray(probe.omitFixtures) && probe.omitFixtures.length>=1 &&
          probe.omitFixtures.length<=4 && probe.omitFixtures.every(path) &&
          new Set(probe.omitFixtures).size===probe.omitFixtures.length));
      keys.push("isolation");
    }
    for (const key of ["selection","rust"]) {
      const a=p?.[key];
      if (a===undefined) continue;
      const follows=key==="rust" && a?.followInputs===true;
      const compare=key==="rust" && a?.compareImage!==undefined;
      if (compare) requirePlan(comparisons && typeof a.compareImage==="string" &&
        /^sha256:[a-f0-9]{64}$/.test(a.compareImage) && a.compareImage!==a.image);
      requirePlan((key==="rust"?rust:suites) && fields(a,["report","sha256","image",...(compare?["compareImage"]:[]),...(follows?["followInputs"]:[])]) &&
        typeof a.report==="string" && isAbsolute(a.report) && digest(a.sha256) &&
        typeof a.image==="string" && /^sha256:[a-f0-9]{64}$/.test(a.image));
      keys.push(key);
    }
    if (p?.regression!==undefined) {
      const dest=p.regression;
      const discover=dest?.pytestDiscovery===true,full=dest?.pytestSuite===true;
      const nested=dest?.directory!==undefined;
      const options=[...(nested?["directory"]:[]),...(discover?["pytestDiscovery"]:[]),...(full?["pytestSuite"]:[])];
      requirePlan(regressions && p.challenge && (dest===true ||
        options.length>0 && fields(dest,options) && (!discover || discovery) && (!full || discover && proposalSuite) &&
        (!nested || typeof dest.directory==="string" &&
        /^[A-Za-z0-9_][A-Za-z0-9_-]{0,31}(?:\/[A-Za-z0-9_][A-Za-z0-9_-]{0,31}){0,7}$/.test(dest.directory))));
      keys.push("regression");
    }
    if (p?.challenge!==undefined) {
      const c=p.challenge;
      requirePlan(challenges && p.selection && !p.workspace &&
        Number.isSafeInteger(c?.limit) && c.limit>=1 && c.limit<=6 &&
        (fields(c,["limit"]) || ((fields(c,["limit","at"]) ||
          (c.firstAppendOnly===true && c.limit===1 && fields(c,["limit","at","firstAppendOnly"]))) &&
          typeof c.at==="string" &&
          /^[a-zA-Z0-9._/ -]{1,297}\.py:[1-9][0-9]{0,8}$/.test(c.at) &&
          c.at.split("/").every(part=>part && !part.startsWith(".") && part.trim()===part))));
      keys.push("challenge");
    }
    if (p?.workspace!==undefined) {
      requirePlan(typeof p.workspace==="string" && isAbsolute(p.workspace) && digest(p.workspaceSha256));
      keys.push("workspace","workspaceSha256");
    }
    requirePlan(fields(p,keys) && typeof p.name==="string" && /^[a-z0-9_.-]{1,100}$/i.test(p.name) &&
      !/^\.+$/.test(p.name) && Number.isSafeInteger(p.id) && p.id>0 && !seen.has(p.id) &&
      typeof p.contract==="string" && isAbsolute(p.contract) && digest(p.sha256) &&
      typeof p.image==="string" && /^sha256:[a-f0-9]{64}$/.test(p.image));
    p.name=p.name.toLowerCase();
    requirePlan(!ids.has(p.name));
    ids.set(p.name,p.id);
    seen.add(p.id);
  }
  requirePlan(isolation===plan.projects.some(p=>p.isolation));
  requirePlan(!!v["py-prior-input"]===plan.projects.some(p=>p.isolation?.priorInput));
  requirePlan(integrations===plan.projects.some(p=>p.integration) &&
    helpers===plan.projects.some(p=>p.integration?.generatedHelpers) &&
    packages===plan.projects.some(p=>p.integration?.packageFiles));
  requirePlan(suites===plan.projects.some(p=>p.selection));
  requirePlan(rust===plan.projects.some(p=>p.rust));
  requirePlan(follow===plan.projects.some(p=>p.rust?.followInputs));
  requirePlan(comparisons===plan.projects.some(p=>p.rust?.compareImage));
  requirePlan(regressions===plan.projects.some(p=>p.regression));
  requirePlan(proposalSuite===plan.projects.some(p=>p.regression?.pytestSuite===true));
  requirePlan(discovery===plan.projects.some(p=>p.regression?.pytestDiscovery===true));
  requirePlan(challenges===plan.projects.some(p=>p.challenge));
  const scope=settings([...ownerArgs,...plan.projects.flatMap(p=>["--repo",p.name])]);
  return {owner,ownerArgs,scope,ids,recheck,agentDirectory,embedded,suites,rust,compareCases,challenges,regressions,integrations,isolation,projects:plan.projects,dir:v.directory,socket:v["docker-socket"],planSha256:v.sha256,files,handoffs:v.handoffs};
}

function job(p,owner,socket) {
  const args=["--repo",owner+"/"+p.name,"--id",String(p.id),"--contract",p.contract,"--sha256",p.sha256,
    "--sandbox-image",p.image,"--docker-socket",socket];
  if (p.workspace) args.push("--workspace",p.workspace,"--workspace-sha256",p.workspaceSha256);
  return args;
}

const save=(path,data)=>writeFileSync(path,JSON.stringify(data)+"\n",{flag:"wx",mode:0o600});

// Only allow an existing pointer created by this command. During a run (or
// after interruption) no consumer should see the previous run as current.
export function invalidate(latest) {
  const entry=lstatSync(latest,{throwIfNoEntry:false});
  if (!entry) return;
  if (!entry.isSymbolicLink() || !/^batch-[0-9a-f-]{36}$/.test(readlinkSync(latest))) throw Error("Unexpected output");
  unlinkSync(latest);
}

// Use Git for HEAD so the public API budget covers the whole owner.
// Run outside a checkout, without credentials or inherited Git settings.
export function publicHead(repository,cwd,execute=execFileSync) {
  requirePlan(/^[a-z0-9][a-z0-9-]{0,38}\/(?!\.+$)[a-z0-9_.-]{1,100}$/.test(repository));
  const stdout=execute("git",["-c","http.followRedirects=false","-c","credential.helper=",
    "ls-remote","--exit-code","--","https://github.com/"+repository+".git","HEAD"],{
    cwd,encoding:"utf8",stdio:["ignore","pipe","ignore"],maxBuffer:1024,timeout:20000,killSignal:"SIGKILL",
    env:{PATH:process.env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1",
      GIT_TERMINAL_PROMPT:"0",GIT_ALLOW_PROTOCOL:"https",GIT_CEILING_DIRECTORIES:cwd},
  });
  const match=/^([a-f0-9]{40})\tHEAD\n$/.exec(stdout);
  if (!match || match[1]==="0".repeat(40)) throw Error("Invalid Git HEAD");
  return match[1];
}

export async function publicTips(config,request,head) {
  const {owner,ownerArgs,ids}=config;
  const {text}=await organization([...ownerArgs,"--list"],{PATH:process.env.PATH},request);
  const known=new Map(JSON.parse(text).visible.map(r=>[r.name.toLowerCase(),r]));
  const tips=new Map();
  for (const [name,id] of ids) {
    const repo=known.get(name);
    if (!repo || repo.id!==id || repo.private || repo.excluded) {
      tips.set(name,{reason:"identity"});
      continue;
    }
    try { tips.set(name,{head:await head(owner+"/"+name)}); }
    catch { tips.set(name,{reason:"head-unavailable"}); }
  }
  return tips;
}

// Correlate only explicit function examples whose labels survived the
// bounded receipt. Never infer executed lines or count an input check twice.
const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
export function fileReview(brief,tests,report,contract) {
  requirePlan(brief.head && brief.head===report.headCommit && report.scope==="nightly" &&
    report.behavior==="unverified" && brief.behavior==="unverified" &&
    brief.head===tests.head && brief.repository.toLowerCase()===tests.repository &&
    ["passed","failed"].includes(tests.behavior) && hash(contract)===tests.contractSha256 &&
    report.findings.length===brief.findings && report.findings.length<=10000);
  const findings=report.findings.map(f=>{
    const {file,line,rule,priority}=item(f,"inventory");
    return {file,line,rule,priority};
  });
  requirePlan(findings.filter(f=>f.priority==="blocker").length===brief.blockers);
  const examples=[];
  const observed=new Set([...tests.passed,...tests.failures]);
  const spec=JSON.parse(contract);
  requirePlan(spec.version===1);
  for (const requirement of spec.requirements) {
    for (const [i,c] of (requirement.cases??[]).entries()) {
      const label=requirement.id+" case "+(i+1);
      if (!observed.has(label)) continue;
      const {file}=item({file:c.module},"inventory");
      if (file) examples.push({file,label});
    }
  }
  const record={version:1,repository:tests.repository,id:tests.id,head:tests.head,
    briefSha256:hash(JSON.stringify(brief)),testsSha256:hash(JSON.stringify(tests)),findings,examples};
  requirePlan(Buffer.byteLength(JSON.stringify(record))<2*1024*1024);
  return record;
}

// Keep the private sidecar optional and independently verifiable. Missing
// hints must never suppress a failed contract or a usable file review.
export function pythonHints(source,report,files) {
  requirePlan(fields(source,["version","headCommit","snapshotId","behavior","modules"]) &&
    source.version===1 && source.behavior==="unverified" && source.headCommit===report.headCommit &&
    source.headCommit===files.head && digest(source.snapshotId) && source.snapshotId===report.snapshotId);
  const focuses=new Set(files.findings.filter(f=>f.rule==="testing.no-import" && f.file?.endsWith(".py")).map(f=>f.file));
  const modules=source.modules,tests=new Set(report.impact.tests);
  requirePlan(modules && typeof modules==="object" && !Array.isArray(modules) && Object.keys(modules).length===focuses.size);
  let count=0;
  for (const [focus,group] of Object.entries(modules)) {
    requirePlan(focuses.has(focus) && fields(group,["total","truncated","sites"]) &&
      Number.isSafeInteger(group.total) && group.total>=0 && (count+=group.total)<=500000 &&
      Array.isArray(group.sites) && group.sites.length===Math.min(group.total,50) && group.truncated===(group.total>50));
    let last;
    for (const site of group.sites) {
      requirePlan(fields(site,["test","callLine","launchLine","importLine"]) &&
        item({file:site.test},"inventory").file && site.test.endsWith(".py") && tests.has(site.test) && site.test!==focus &&
        [site.callLine,site.launchLine,site.importLine].every(n=>Number.isSafeInteger(n) && n>0) &&
        site.importLine>site.callLine);
      if (last) requirePlan((Buffer.compare(Buffer.from(last.test),Buffer.from(site.test)) ||
        last.callLine-site.callLine || last.launchLine-site.launchLine || last.importLine-site.importLine)<0);
      last=site;
    }
  }
  const record={...source,repository:files.repository,id:files.id,filesSha256:hash(JSON.stringify(files)+"\n")};
  requirePlan(Buffer.byteLength(JSON.stringify(record))<2*1024*1024);
  return record;
}

function details(report,p,result,embedded) {
  const {brief,tests}=result;
  const stat=lstatSync(p.contract);
  requirePlan(stat.isFile() && stat.size<=1024*1024 && tests.id===p.id && tests.contractSha256===p.sha256);
  const dir=join(report,"repo-"+p.id);
  const full=evidence(dir,brief.head,brief.verdict==="no-new-findings"?0:1);
  result.files=fileReview(brief,tests,full,readFileSync(p.contract));
  if (embedded) {
    const path=join(dir,"python-hints.json"),info=lstatSync(path);
    requirePlan(info.isFile() && info.size<=2*1024*1024);
    result.hints=pythonHints(JSON.parse(readFileSync(path,"utf8")),full,result.files);
  }
}

// A failed run can have several causes. Report changed pins independently,
// never infer a cause from stderr or change the approved set of inputs.
function changedInputs({cwd,env},approved,head) {
  const paths=["fixtures","shellSources","imageTools"].flatMap(k=>Object.keys(approved[k]??{}));
  if (!paths.length || approved.headCommit===head) return;
  const diff=execFileSync("git",["diff","--no-ext-diff","--no-textconv","--no-renames","--name-only","-z",
    approved.headCommit,head,"--",...paths.map(p=>":(literal)"+p)],{
    cwd,env,encoding:"utf8",stdio:["ignore","pipe","ignore"],maxBuffer:1024*1024,timeout:20000,killSignal:"SIGKILL",
  });
  const names=new Set(diff.split("\0"));
  const changed=paths.filter(path=>names.has(path)).length;
  if (changed) return {changed,total:paths.length,baselineCommit:approved.headCommit};
}

// Reuse the trusted scheduled runner. Neither a static hint nor a contract
// may select test files, the approval baseline or the Python image.
async function selectedSuite(p,config,home,analyze,brief) {
  const {report,sha256,image}=p.selection;
  const repository=config.owner+"/"+p.name;
  const stat=privateFile(report);
  requirePlan(stat?.isFile() && stat.size<=1024*1024);
  const {approve}=await import("./scheduled-selection.mjs");
  const approved=approve(readFileSync(report),sha256,image);
  requirePlan(!approved.fixtureProbe);
  let drift;
  const inspectSuite=input=>analyze({...input,selected:context=>{
    try { return input.selected(context); }
    catch (error) {
      if (input.head===brief.head && input.base===approved.headCommit)
        drift=changedInputs(context,approved,input.head);
      throw error;
    }
  }});
  const result=await checkProject(["--repo",repository,"--id",String(p.id),"--selection",report,
    "--sha256",sha256,"--sandbox-image",image,"--docker-socket",config.socket,config.compareCases?"--compare-cases":"--replay-original"],home,inspectSuite);
  if (drift && result.stage==="tests") return {summary:{behavior:"unverified",inputChanges:drift}};
  requirePlan(result.repository===repository && result.id===p.id && result.head===brief.head &&
    result.briefAt===brief.generatedAt && result.approvalSha256===sha256 && result.replayOriginal===true &&
    !!result.compareCases===config.compareCases);
  const path=join(home,".local/share/alchemi-selected",config.owner,p.name+".json");
  const receipt=privateFile(path);
  requirePlan(receipt?.isFile() && receipt.size<=2*1024*1024);
  const bytes=readFileSync(path),record=JSON.parse(bytes);
  const {report:run,changedTests,code,...summary}=record;
  requirePlan(bytes.equals(Buffer.from(JSON.stringify(record)+"\n")) && run.image===image &&
    isDeepStrictEqual({...summary,files:run.tests.length,changedTestFiles:changedTests.length},result));
  return {record,approved,summary:{behavior:result.behavior,approvalSha256:sha256,receiptSha256:hash(bytes),
    ...(config.compareCases && {compareCases:true}),files:result.files,changedTestFiles:result.changedTestFiles}};
}

// Only the trusted worker sees the private plan. Keep executable approvals
// out of the directory delivered to the agent.
async function integrationSuite(p,config,home,analyze,brief) {
  const {plan,sha256,image,generatedHelpers,packageFiles}=p.integration;
  const repository=config.owner+"/"+p.name;
  const result=await checkProject(["--repo",repository,"--id",String(p.id),"--integration-plan",plan,
    "--sha256",sha256,"--sandbox-image",image,"--docker-socket",config.socket,
    ...(generatedHelpers?["--generated-helpers"]:[]),...(packageFiles?["--package-files"]:[])],home,analyze);
  requirePlan(result.repository===repository && result.id===p.id && result.head===brief.head &&
    result.briefAt===brief.generatedAt && result.planSha256===sha256);
  const path=join(home,".local/share/alchemi-integration",config.owner,p.name+".json");
  const stat=privateFile(path);
  requirePlan(stat?.isFile() && stat.size<=2*1024*1024);
  const {exportIntegration}=await import("../packages/alchemi-mcp/dist/integration.js");
  const receipt=exportIntegration(JSON.parse(readFileSync(path)),sha256);
  requirePlan(receipt.image===image && receipt.generatedHelpers===generatedHelpers &&
    !!receipt.packageFileCount===packageFiles && receipt.files.length===result.reportFiles &&
    ["repository","id","head","behavior","planSha256","briefAt","reviewedAt","generatedAt"]
      .every(key=>receipt[key]===result[key]));
  const bytes=JSON.stringify(receipt)+"\n";
  requirePlan(Buffer.byteLength(bytes)<=131072);
  return {receipt,pin:{behavior:receipt.behavior,planSha256:sha256,receiptSha256:hash(bytes)}};
}

// Keep challenge execution behind the same private approvals as both
// independent controls. Never generate an approval for a newer branch tip.
async function challengeSuite(p,config,analyze,{brief,tests,selected}) {
  const {approved,record,summary}=selected;
  const {repository,head}=record;
  requirePlan(tests.behavior==="passed" && summary.behavior==="passed" && approved.status==="passed" &&
    head===approved.headCommit && head===brief.head && head===tests.head && tests.id===p.id &&
    tests.contractSha256===p.sha256 && tests.repository===repository && !summary.changedTestFiles);
  const {limit,at}=p.challenge;
  const {report,sha256,image}=p.selection;
  return analyze({repository,head,base:head,env:{PATH:process.env.PATH},selected:async({binary,cwd,env})=>{
    const args=[cwd,"--head",head,"--report",report,"--report-sha256",sha256,
      "--spec",p.contract,"--spec-sha256",p.sha256,"--sandbox-image",image,"--docker-socket",config.socket,
      "--limit",String(limit)];
    if (at) args.push("--at="+at);
    if (p.challenge.firstAppendOnly) args.push("--first-append-only");
    const child=spawnSync(binary,["test-challenge",...args],{cwd,env,timeout:600000,killSignal:"SIGKILL",
      maxBuffer:131072,stdio:["ignore","pipe","ignore"]});
    requirePlan(!child.error && [0,1,2].includes(child.status));
    const result=challengeReceipt(p,selected,tests,JSON.parse(child.stdout),child.status);
    const gap=result.receipt.report.trials.find(t=>t.status==="gap");
    if (p.regression && gap) {
      result.pin.regression={status:"unverified"};
      try {
        result.regression=await generateRegression({binary,cwd,env},args,result.receipt.report,gap.id,approved,p.regression);
        const {proof}=result.regression;
        result.pin.regression={status:proof.verifiedPatch?"proven":"withheld",diffId:proof.diffId,
          ...(proof.pytestDiscovery && {pytestDiscovery:true}),
          ...(proof.pytestSuite && {pytestSuite:proof.pytestSuite.verdict}),receiptSha256:hash(JSON.stringify(proof)+"\n")};
      } catch { /* A missing proposal must not erase the observed gap. */ }
    }
    return result;
  }});
}

// Only this process receives the private examples embedded in the patch.
// Check the Rust fingerprint and the entire add-only envelope before saving.
async function generateRegression({binary,cwd,env},args,challenge,id,approved,{directory,pytestDiscovery=false,pytestSuite=false}) {
  const {checkRegression}=await import("../packages/alchemi-mcp/dist/regression.js");
  const destination=directory?["--test-directory",directory]:[];
  if (pytestDiscovery) {
    requirePlan(approved.framework==="pytest");
    destination.push("--check-proposal-discovery");
    if (pytestSuite) destination.push("--check-proposal-suite");
  }
  const child=spawnSync(binary,["test-strengthen",...args,...destination,"--mutation-id",id,"--format","bundle"],
    {cwd,env,timeout:900000,killSignal:"SIGKILL",maxBuffer:524288,stdio:["ignore","pipe","ignore"]});
  requirePlan(!child.error && (child.status===0 || pytestSuite && [1,2].includes(child.status)));
  const bundle=JSON.parse(child.stdout);
  const verdict=pytestSuite?["passed","failed","unverified"][child.status]:undefined;
  if (child.status!==0) {
    requirePlan(fields(bundle,["proof"]));
    const {proof}=checkRegression(bundle.proof,challenge,bundle.proof.diffId,approved.tests,pytestDiscovery,verdict);
    requirePlan(proof.testFile.slice(0,proof.testFile.lastIndexOf("/")+1)===(directory?directory+"/":""));
    return {proof};
  }
  const {patch}=bundle;
  requirePlan(fields(bundle,["proof","patch"]) && typeof patch==="string" && Buffer.byteLength(patch)<=65536);
  const size=Buffer.alloc(8);
  size.writeBigUInt64BE(BigInt(Buffer.byteLength(patch)));
  const diffId=createHash("sha256").update(size).update(patch).digest("hex");
  const {proof}=checkRegression(bundle.proof,challenge,diffId,approved.tests,pytestDiscovery,verdict);
  const file=proof.testFile,lines=patch.split("\n");
  requirePlan(file.slice(0,file.lastIndexOf("/")+1)===(directory?directory+"/":"") &&
    lines.pop()==="" && lines.length===5+proof.assertionLine &&
    isDeepStrictEqual(lines.slice(0,5),["diff --git a/"+file+" b/"+file,"new file mode 100644",
      "--- /dev/null","+++ b/"+file,"@@ -0,0 +1,"+proof.assertionLine+" @@"]) &&
    lines.slice(5).every(line=>line.startsWith("+")));
  return {proof,patch};
}

function challengeReceipt(p,{approved,record,summary},tests,r,code) {
  const {repository,head}=record;
  const {limit,at}=p.challenge;
  const {sha256,image}=p.selection;
  requirePlan(r.version===1 && r.headCommit===head && r.reportSha256===sha256 && r.specSha256===p.sha256 &&
    r.image===image && r.snapshotId===approved.snapshotId && r.selectionId===approved.selectionId &&
    r.behavior==="unverified" && r.verifiedPatch===false &&
    fields(r.summary,["available","sampled","gaps","detected","unverified"]) &&
    fields(r.baseline,["attempts","collected","testFiles","contractCases"]) && r.baseline.attempts===2 &&
    r.baseline.testFiles===approved.tests.length &&
    r.baseline.collected===approved.tests.reduce((sum,t)=>sum+t.first.collected,0) &&
    Number.isInteger(r.baseline.contractCases) && r.baseline.contractCases>=1 && r.baseline.contractCases<=32);
  const {available,sampled,gaps,detected,unverified}=r.summary;
  const count=status=>r.trials.filter(t=>t.status===status).length;
  requirePlan(Number.isSafeInteger(available) && sampled===Math.min(limit,available) &&
    Array.isArray(r.trials) && sampled>0 && sampled===r.trials.length &&
    new Set(r.trials.map(t=>t.id)).size===sampled && gaps+detected+unverified===sampled &&
    gaps===count("gap") && detected===count("detected") && unverified===count("unverified") &&
    code===(unverified?2:gaps?1:0));
  const trials=r.trials.map(t=>{
    const {id,file,line,column,kind,status,witnesses,testAttemptsPerFile}=t;
    const site=item(t,"inventory");
    requirePlan(digest(id) && site.file && site.line && file.endsWith(".py") &&
      Number.isSafeInteger(column) && column>0 &&
      (p.challenge.firstAppendOnly ? kind==="firstOnly" && available===1 :
        ["boundary","equality","logic","arithmetic"].includes(kind)) &&
      (!at || file+":"+line===at) && (status==="unverified" || witnesses?.length) &&
      testAttemptsPerFile===(witnesses?.length?2:0) &&
      (witnesses===null || (Array.isArray(witnesses) && witnesses.length<=r.baseline.contractCases &&
        witnesses.every(w=>fields(w,["requirement","case"]) &&
          Object.values(w).every(n=>Number.isInteger(n) && n>0 && n<=r.baseline.contractCases)))));
    // The inbox supplies advice from its own operator table.
    return {id,file,line,column,kind,status,witnesses,testAttemptsPerFile};
  });
  const receipt={version:1,repository,id:p.id,head,contractAt:tests.generatedAt,selectionSha256:summary.receiptSha256,
    report:{version:1,headCommit:head,image,specSha256:p.sha256,reportSha256:sha256,selectionId:r.selectionId,
      snapshotId:r.snapshotId,baseline:r.baseline,summary:r.summary,trials,behavior:"unverified",verifiedPatch:false}};
  return {receipt,pin:{status:["detected","gap","unverified"][code],selectionId:approved.selectionId,
    limit,receiptSha256:hash(JSON.stringify(receipt)+"\n")}};
}

async function rustSuite(p,config,home,analyze,brief) {
  const {report,sha256,image,compareImage,followInputs}=p.rust;
  const repository=config.owner+"/"+p.name;
  const {approveRust}=await import("./scheduled-rust.mjs");
  const approval=()=>{
    const stat=privateFile(report);
    requirePlan(stat?.isFile() && stat.size<=(compareImage?2:1)*1024*1024);
    return approveRust(readFileSync(report),sha256,image,compareImage);
  };
  const approved=approval();
  const approvedHead=(approved.original??approved).headCommit;
  const moved=approvedHead!==brief.head;
  if (moved && !followInputs)
    return {pin:{behavior:"unverified",approvalRequired:true}};
  const result=await checkProject(["--repo",repository,"--id",String(p.id),"--rust-report",report,
    "--sha256",sha256,"--sandbox-image",image,"--docker-socket",config.socket,
    ...(followInputs?["--rust-follow-inputs"]:[]),...(compareImage?["--rust-compare-image",compareImage]:[])],home,analyze);
  if (moved && result.stage==="approval-required") return {pin:{behavior:"unverified",approvalRequired:true}};
  requirePlan(result.approvedHead===(moved?approvedHead:undefined));
  requirePlan(result.repository===repository && result.id===p.id && result.head===brief.head &&
    result.briefAt===brief.generatedAt && result.approvalSha256===sha256 && isDeepStrictEqual(approval(),approved));
  const path=join(home,".local/share/alchemi-rust",config.owner,p.name+".json");
  const stat=privateFile(path);
  requirePlan(stat?.isFile() && stat.size<=2*1024*1024);
  const {exportRust}=await import("../packages/alchemi-mcp/dist/scheduled.js");
  const receipt=exportRust(JSON.parse(readFileSync(path)),brief,approved,sha256);
  requirePlan(["repository","id","head","approvedHead","behavior","approvalSha256","briefAt","reviewedAt","generatedAt"]
    .every(key=>receipt[key]===result[key]) && (receipt.report.comparison?.status??receipt.report.reason)===result.reason);
  const bytes=JSON.stringify(receipt)+"\n";
  requirePlan(Buffer.byteLength(bytes)<=65536);
  return {receipt,pin:{behavior:receipt.behavior,approvalSha256:sha256,receiptSha256:hash(bytes),...(moved && {approvedHead})}};
}

async function scanProjects(config,home,request,analyze,head) {
  const {owner,scope,ids,projects,socket}=config;
  const root=join(home,".local/share/alchemi",owner);
  mkdirSync(root,{recursive:true,mode:0o700});
  const inventory=config.embedded ? input=>analyze({...input,embeddedPython:true}) : analyze;
  const scan=await cycle(root,scope,(args,env)=>organization(args,env,request,inventory,{ids,head}),()=>{});
  const results=new Map();
  if (!scan.report) return;
  const report=join(root,scan.report);
  for (const p of projects) {
    try {
      const brief=JSON.parse(readFileSync(join(report,"agents",p.name+".json"),"utf8"));
      // checkProject independently rechecks the ID, scan pointer, input
      // digests and evidence. Do not select any job arguments from a report.
      const tests=await checkProject(job(p,owner,socket),home,analyze);
      const result={brief,tests};
      results.set(p.name,result);
      if (p.rust) {
        try { result.rust=await rustSuite(p,config,home,analyze,brief); }
        catch { /* A missing Rust receipt leaves the independent contract intact. */ }
      }
      if (p.selection) {
        try { result.selected=await selectedSuite(p,config,home,analyze,brief); }
        catch { /* An incomplete suite must not discard the separate contract. */ }
      }
      if (p.integration) {
        try { result.integration=await integrationSuite(p,config,home,analyze,brief); }
        catch { /* Keep contract and selected observations even if the integration is unavailable. */ }
      }
      if (p.isolation && result.integration?.pin.behavior==="passed") {
        try {
          const {isolate}=await import("./integration-isolation.mjs");
          result.isolation=await isolate(p,config,analyze,result.integration);
        } catch { /* Missing comparisons must not suppress the approved run. */ }
      }
      if (p.challenge && result.selected?.record) {
        try { result.challenge=await challengeSuite(p,config,analyze,result); }
        catch { /* Preserve both independent controls if the challenge is unavailable. */ }
      }
      if (config.files && tests.behavior!=="unverified") details(report,p,result,config.embedded);
    } catch { /* Leave this project unavailable and continue the other jobs. */ }
  }
  return results;
}

export async function collect(config,home,request,analyze,head) {
  const initial=await scanProjects(config,home,request,analyze,head);
  const results=initial??new Map();
  const sample=()=>publicTips(config,request,head).catch(()=>new Map());
  const tips=initial ? await sample() : new Map();
  if (!config.recheck) return {results,tips};
  return recheckMoved(config,results,tips,head,(projects,pinned)=>{
    const scope={...config.scope,repo:projects.map(p=>p.name)};
    return scanProjects({...config,scope,projects},join(home,"retry"),request,analyze,pinned);
  },sample);
}

function prepare(output,config) {
  mkdirSync(output,{mode:0o700});
  mkdirSync(join(output,"agents"),{mode:0o700});
  if (config.files) mkdirSync(join(output,"files"),{mode:0o700});
  if (config.embedded) mkdirSync(join(output,"hints"),{mode:0o700});
  if (config.isolation) mkdirSync(join(output,"isolation"),{mode:0o700});
  if (config.integrations) mkdirSync(join(output,"integrations"),{mode:0o700});
  if (config.suites) mkdirSync(join(output,"selected"),{mode:0o700});
  if (config.rust) mkdirSync(join(output,"rust"),{mode:0o700});
  if (config.regressions) mkdirSync(join(output,"regressions"),{mode:0o700});
  if (config.challenges) mkdirSync(join(output,"challenges"),{mode:0o700});
  mkdirSync(join(output,"metadata"),{mode:0o700});
}

export function batchStatus(rows) {
  if (rows.some(r=>r.reason || r.selection?.behavior==="unverified" || r.rust?.behavior==="unverified" ||
      r.isolation?.status==="unverified" || r.integration?.behavior==="unverified" || r.challenge?.status==="unverified" ||
      r.challenge?.regression?.status==="unverified" || r.challenge?.regression?.pytestSuite==="unverified")) return 2;
  return rows.some(r=>r.behavior==="failed" || r.selection?.behavior==="failed" || r.rust?.behavior==="failed" ||
    r.integration?.behavior==="failed" || r.challenge?.status==="gap" || r.verdict==="blocked")?1:0;
}

export function publish(config,{results,tips,rechecks,images},delivery) {
  const {owner,projects,dir,planSha256}=config;
  const name="batch-"+randomUUID(),output=join(dir,name);
  prepare(output,config);
  if (config.regressions) mkdirSync(join(output,"private-patches"),{mode:0o700});
  if (config.handoffs) mkdirSync(join(output,"handoffs"),{mode:0o700});
  const metadata=join(output,"metadata");
  const heads={};
  const handoffs=new Map();
  const now=Date.now();
  const repositories=projects.map(p=>{
    // Mirror only artifacts that pass the existing publication gates. Separate
    // regular files allow an operator to transfer one directory independently.
    const destinations=[output];
    const receipts={brief:null,tests:null};
    if (config.handoffs) {
      const copies=[join(output,"handoffs",String(p.id))];
      if (delivery) copies.push(delivery.generation(p.id));
      for (const copy of copies) prepare(copy,config);
      destinations.push(...copies);
      handoffs.set(p.id,{copies,receipts});
    }
    const deliver=(folder,data)=>{
      for (const root of destinations) save(join(root,folder,p.name+".json"),data);
      if (config.handoffs && (folder==="agents" || !folder))
        receipts[folder?"brief":"tests"]=hash(JSON.stringify(data)+"\n");
    };
    const repository=owner+"/"+p.name;
    const tip=tips.get(p.name),result=results.get(p.name);
    const row={repository,id:p.id,head:tip?.head??null,behavior:"unverified"};
    if (p.isolation) row.isolation={status:"unverified"};
    if (p.integration) row.integration={behavior:"unverified"};
    if (p.selection) row.selection={behavior:"unverified"};
    if (p.rust) row.rust={behavior:"unverified"};
    if (p.challenge) row.challenge={status:"unverified"};
    const incomplete=reason=>({...row,reason});
    if (!tip?.head) {
      heads[repository]={id:p.id,unavailable:true};
      return incomplete(tip?.reason??"head-unavailable");
    }
    heads[repository]={id:p.id,head:tip.head};
    if (!result?.brief.head || result.brief.verdict==="incomplete") return incomplete(tip.reason??"inventory");
    const {brief,tests}=result;
    if (brief.head!==tip.head) return incomplete("head-changed");
    const age=now-Date.parse(brief.generatedAt);
    if (!(age>=-60000 && age<=7200000)) return incomplete("stale");
    row.verdict=brief.verdict;
    deliver("agents",brief);
    if (result.rust) {
      if (result.rust.receipt) deliver("rust",result.rust.receipt);
      row.rust=result.rust.pin;
    }
    if (result.integration) {
      deliver("integrations",result.integration.receipt);
      row.integration=result.integration.pin;
      if (result.isolation) {
        deliver("isolation",result.isolation.receipt);
        row.isolation=result.isolation.pin;
      }
    }
    if (result.selected) {
      if (result.selected.record) deliver("selected",result.selected.record);
      row.selection=result.selected.summary;
    }
    if (tests.behavior!=="unverified" && (tests.head!==tip.head || tests.id!==p.id)) return incomplete("evidence");
    deliver("",tests);
    if (tests.behavior==="unverified") return incomplete(tests.workspaceDrift?"workspace-drift":tests.stage);
    if (result.challenge) {
      deliver("challenges",result.challenge.receipt);
      row.challenge=result.challenge.pin;
      if (result.challenge.regression && row.challenge.regression.status!=="unverified") {
        const {proof,patch}=result.challenge.regression;
        deliver("regressions",proof);
        if (row.challenge.regression.status==="proven") writeFileSync(join(output,"private-patches",p.name+".patch"),patch,{flag:"wx",mode:0o600});
      }
    }
    const completed={...row,behavior:tests.behavior,total:tests.total,failed:tests.failed};
    if (config.files) {
      if (!result.files) return {...completed,reason:"file-review-unavailable"};
      deliver("files",result.files);
      completed.filesSha256=hash(JSON.stringify(result.files)+"\n");
    }
    if (config.embedded) {
      if (!result.hints) return {...completed,reason:"python-hints-unavailable"};
      deliver("hints",result.hints);
      completed.pythonHintsSha256=hash(JSON.stringify(result.hints)+"\n");
      completed.pythonSnapshotId=result.hints.snapshotId;
    }
    return completed;
  });
  if (images!==undefined) for (const [index,row] of repositories.entries()) {
    const project=projects[index];
    const issue=imageIssue(project,row,images,results.get(project.name));
    if (issue) row.imageIssue=issue;
  }
  // Pin files must represent the entire operator selection.
  save(join(metadata,"heads.json"),heads);
  const exitCode=batchStatus(repositories);
  const summary={version:1,planSha256,generatedAt:new Date(now).toISOString(),repositories,exitCode};
  save(join(metadata,"summary.json"),summary);
  if (rechecks) save(join(metadata,"rechecks.json"),{version:1,planSha256,generatedAt:summary.generatedAt,projects:rechecks});
  if (config.handoffs) for (const [index,row] of repositories.entries()) {
    const {copies,receipts}=handoffs.get(row.id);
    // Older scoped readers reject image observations for jobs with receipts.
    // Keep their summary unchanged and bind the full observation to its bytes.
    const {imageIssue:issue,...scoped}=row;
    const legacy=issue && imageIssue(projects[index],row,images);
    if (legacy) scoped.imageIssue=legacy;
    const handoff={version:1,scope:"handoff",generatedAt:summary.generatedAt,
      embeddedPython:Boolean(config.embedded),digests:receipts,repositories:[scoped],exitCode:batchStatus([row])};
    for (const copy of copies) {
      const folder=join(copy,"metadata");
      save(join(folder,"heads.json"),{[row.repository]:heads[row.repository]});
      save(join(folder,"summary.json"),handoff);
      if (issue && !isDeepStrictEqual(issue,legacy))
        save(join(folder,"runner-images.json"),{version:1,summarySha256:hash(JSON.stringify(handoff)+"\n"),issue});
    }
  }
  delivery?.publish(projects.map(p=>p.id));
  symlinkSync(name,join(dir,"latest"));
  return summary;
}

export async function batch(args,request=fetch,analyze=inspect,head) {
  requirePlan((process.env.ALCHEMI_PAUSED??"false")==="false");
  const config=configuration(args);
  const {dir}=config;
  mkdirSync(dir,{recursive:true,mode:0o700});
  if (!privateFile(dir)?.isDirectory()) throw Error("Expected private directory");
  const lock=join(dir,".batch-lock");
  mkdirSync(lock,{mode:0o700});
  try {
    if (lstatSync(join(dir,".watch"),{throwIfNoEntry:false})) throw Error("Reserved watch directory");
    const delivery=startDelivery(config);
    try {
      invalidate(join(dir,"latest"));
      const home=mkdtempSync(join(tmpdir(),"alchemi-batch-"));
      try {
        const results=await collect(config,home,request,analyze,head??(repo=>publicHead(repo,home)));
        return publish(config,results,delivery);
      } finally { rmSync(home,{recursive:true,force:true}); }
    } finally { delivery?.close(); }
  } finally { rmdirSync(lock); }
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  process.umask(0o077);
  try {
    const result=await batch(process.argv.slice(2));
    console.log(JSON.stringify(result));
    process.exitCode=result.exitCode;
  } catch {
    console.error("Could not run batch. Check the operator plan, approval, private directories, delivery scope and job locks.");
    process.exitCode=2;
  }
}
