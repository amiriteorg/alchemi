// Foreground host process for approved public projects. Only scheduling
// metadata survives between polls. Never replay a test receipt or a patch.
import {createHash,randomUUID} from "node:crypto";
import {lstatSync,mkdirSync,mkdtempSync,readdirSync,readFileSync,readlinkSync,realpathSync,
  renameSync,rmSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {dirname,join,resolve} from "node:path";
import {setTimeout as delay} from "node:timers/promises";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";
import {inspect} from "../crates/alchemi-cli/github-snapshot.mjs";
import {inventory as listImages,imageReport,recovered} from "./image-health.mjs";
import {startPoll} from "./watch-otel.mjs";
import {workerLock} from "./worker-lock.mjs";
import {startDelivery} from "./agent-delivery.mjs";
import {batchStatus,collect,configuration,invalidate,publicHead,publicTips,publish} from "./autopilot-batch.mjs";

const hash=data=>createHash("sha256").update(data).digest("hex");
const stat=path=>lstatSync(path,{throwIfNoEntry:false});
const owned=s=>s?.uid===process.getuid() && !(s.mode&0o077);
function requireWatch(ok) {
  if (!ok) throw Error("Invalid watch arguments, private directory or scope");
}

function options(argv) {
  const split=argv.indexOf("--");
  requireWatch(split>=0);
  const {tokens,values}=parseArgs({args:argv.slice(0,split),tokens:true,options:{
    "check-images":{type:"boolean"},"systemd-unit":{type:"boolean"},service:{type:"boolean"},
    "interval-minutes":{type:"string"},"otlp-port":{type:"string"},cycles:{type:"string"},
  }});
  const interval=values["interval-minutes"]??"10";
  const cycles=values.cycles;
  requireWatch(tokens.length===Object.keys(values).length &&
    /^[1-9]\d?$/.test(interval) && +interval>=5 && +interval<=60 &&
    (cycles===undefined || /^[1-9]\d{0,3}$/.test(cycles)));
  const unit=values["systemd-unit"],service=values.service;
  const check=values["check-images"];
  const modes=[unit,service,check].filter(Boolean).length;
  requireWatch(modes<=1 && (!modes || cycles===undefined));
  const port=values["otlp-port"];
  requireWatch(port===undefined || (!check && /^[1-9]\d{3,4}$/.test(port) && +port>=1024 && +port<=65535));
  return {args:argv.slice(split+1),unit,service,check,port:port===undefined?undefined:+port,ms:+interval*60000,limit:cycles===undefined?Infinity:+cycles};
}

function directory(dir) {
  if (!stat(dir)) mkdirSync(dir,{mode:0o700});
  const info=stat(dir);
  requireWatch(owned(info) && info.isDirectory());
  return realpathSync(dir);
}

// The watch root is separate from the one-shot batch tree. Never adopt
// existing unmarked data or a different set of repository identities.
function bind(dir,config) {
  const marker=join(dir,".watch");
  const scope=hash(JSON.stringify([1,config.owner,[...config.ids].sort(),resolve(config.agentDirectory)]))+"\n";
  const info=stat(marker);
  if (!info) {
    requireWatch(readdirSync(dir).every(name=>name===".batch-lock"));
    writeFileSync(marker,scope,{flag:"wx",mode:0o600});
  } else requireWatch(owned(info) && info.isFile() && info.nlink===1 && info.size===scope.length &&
    readFileSync(marker,"utf8")===scope);
}

function save(dir,data) {
  const file=join(dir,"status.json"),info=stat(file);
  requireWatch(!info || owned(info) && info.isFile() && info.nlink===1);
  const tmp=join(dir,".status-"+randomUUID());
  writeFileSync(tmp,JSON.stringify(data)+"\n",{flag:"wx",mode:0o600});
  renameSync(tmp,file);
}

// A changed operator file invalidates an otherwise idle project. These
// checks can only withhold work. Execution still needs every worker gate.
function approvals(p) {
  const files=[[p.contract,p.sha256]];
  if (p.workspace) files.push([p.workspace,p.workspaceSha256]);
  if (p.selection) files.push([p.selection.report,p.selection.sha256,true]);
  if (p.integration) files.push([p.integration.plan,p.integration.sha256,true]);
  if (p.rust) files.push([p.rust.report,p.rust.sha256,true]);
  try {
    return files.every(([path,digest,privatePlan])=>{
      const s=stat(path);
      return s?.isFile() && (!privatePlan || owned(s)) && s.size>0 && s.size<=2*1024*1024 && hash(readFileSync(path))===digest;
    });
  } catch { return false; }
}

function trigger(project,tip,last,now,delivery,images) {
  if (!tip?.head) return tip?.reason??"head-unavailable";
  if (!approvals(project)) return "approval-changed";
  if (!last) return "initial";
  if (last.head!==tip.head) return "changed";
  if (last.retry || delivery.current(project.id)!==last.link) return "retry";
  if (recovered(project,last.summary.imageIssue,images)) return "image-recovery";
  if (now<last.started || now-last.started>=3600000) return "hourly";
}

async function poll(config,previous,home,delivery,{request,analyze,head,now,read,inventory,trace}) {
  trace?.phase("discovery");
  const lookup=head??(repo=>publicHead(repo,home));
  const initial=await publicTips(config,request,lookup).catch(()=>new Map());
  const images=[...previous.values()].some(p=>p.summary.imageIssue)?inventory(config.socket,home):undefined;
  const started=now();
  const reasons=new Map(),due=[];
  for (const p of config.projects) {
    const reason=trigger(p,initial.get(p.name),previous.get(p.id),started,delivery,images);
    if (!reason) continue;
    reasons.set(p.id,reason);
    if (["initial","changed","retry","hourly","image-recovery"].includes(reason)) due.push(p);
  }
  const scope={...config.scope,repo:due.map(p=>p.name)};
  if (due.length) trace?.phase("review");
  const work=due.length?await collect({...config,projects:due,scope},home,request,analyze,lookup)
    :{results:new Map(),tips:initial};

  if (work.results.size) work.images=inventory(config.socket,home);

  trace?.phase("delivery");
  // collect() resamples the entire owner after execution. Drop results
  // on any access loss, including changes to projects idle at poll start.
  read(); // Revalidate the pinned batch plan before changing any delivery link.
  const updates=[];
  for (const p of config.projects) {
    const before=initial.get(p.name),after=work.tips.get(p.name);
    const last=previous.get(p.id);
    let reason=reasons.get(p.id);
    if (!before?.head || !after?.head) {
      const lost=!before?.head?before:after;
      reason=lost?.reason??"head-unavailable";
      work.tips.set(p.name,{reason});
    } else if (reason==="approval-changed" || !approvals(p)) {
      reason="approval-changed";
      work.tips.set(p.name,{reason});
    } else if (!reason && after.head!==last.head) {
      reason="head-changed";
      work.tips.set(p.name,{head:after.head,reason});
    }
    if (!reason && (now()-last.started>=7200000 || now()<last.started ||
        delivery.current(p.id)!==last.link)) {
      reason="stale";
      work.tips.set(p.name,{head:after.head,reason});
    }
    if (!reason) continue;
    if (!work.tips.get(p.name)?.head) {
      work.results.delete(p.name);
      if (last?.reason===reason && !last.head && delivery.current(p.id)===last.link &&
          started>=last.started && started-last.started<3600000) continue;
    }
    reasons.set(p.id,reason);
    updates.push(p);
  }
  if (updates.length) {
    const dir=directory(join(config.dir,"updates"));
    invalidate(join(dir,"latest"));
    const fresh=publish({...config,dir,projects:updates},work,delivery);
    const batch=readlinkSync(join(dir,"latest"));
    for (const row of fresh.repositories) {
      const reason=reasons.get(row.id);
      previous.set(row.id,{started,link:delivery.current(row.id),retry:!row.head || !row.verdict || row.reason==="stale",
        reason,head:row.head,summary:{repository:row.repository,id:row.id,head:row.head,
          ...(row.imageIssue && {imageIssue:row.imageIssue}),
          generatedAt:fresh.generatedAt,batch,trigger:reason,exitCode:batchStatus([row]),...(row.reason && {reason:row.reason})}});
    }
  }
  const projects=config.projects.map(p=>previous.get(p.id).summary);
  return {projects,refreshed:updates.length,exitCode:Math.max(...projects.map(p=>p.exitCode))};
}

async function sleep(ms,signal) {
  try { await delay(ms,undefined,{signal}); }
  catch (error) { if (error.name!=="AbortError") throw error; }
}

function approved(args) {
  requireWatch((process.env.ALCHEMI_PAUSED??"false")==="false");
  const config=configuration(args);
  requireWatch(config.agentDirectory && config.handoffs && resolve(config.dir)===config.dir && config.dir!=="/");
  return config;
}

// Emit only a unit. No systemctl, network, directory creation or polling.
// Restrict every argument to literal characters in systemd command lines.
function renderUnit(argv) {
  const {args,unit,ms,port}=options(argv);
  requireWatch(unit);
  approved(args);
  const script=fileURLToPath(import.meta.url);
  const command=[process.execPath,script,"--service","--interval-minutes",String(ms/60000),
    ...(port?["--otlp-port",String(port)]:[]),"--",...args];
  requireWatch(command.every(arg=>/^[-a-zA-Z0-9_./=]+$/.test(arg)));
  return `[Unit]
Description=Alchemi project monitor
StartLimitIntervalSec=10min
StartLimitBurst=4

[Service]
Type=exec
WorkingDirectory=${dirname(dirname(script))}
Environment=PATH=${dirname(process.execPath)}:/usr/local/bin:/usr/bin:/bin
ExecStart=${command.join(" ")}
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
KillMode=mixed
TimeoutStopSec=30min
Restart=on-failure
RestartSec=1min
StandardOutput=null
StandardError=journal

[Install]
WantedBy=default.target`;
}

export async function watch(argv,{request=fetch,analyze=inspect,head,now=Date.now,
  signal,emit=()=>{},sleep:wait=sleep,inventory=listImages}={}) {
  const {args,ms,limit,service,unit,check,port}=options(argv);
  requireWatch(!unit && !check && (!service || process.platform==="linux"));
  const read=()=>approved(args);
  const config=read();
  const dir=directory(config.dir);
  for (let path=dir; ;path=dirname(path)) {
    requireWatch(!stat(join(path,".git")));
    if (path===dirname(path)) break;
  }
  const release=workerLock(join(dir,".batch-lock"),service);
  const previous=new Map();
  const common={version:1,kind:"watch",planSha256:config.planSha256};
  let latest,trace;
  try {
    bind(dir,config);
    try {
      for (let cycle=1;cycle<=limit && !signal?.aborted;cycle++) {
        trace=port?startPoll(port):undefined;
        const current=read();
        requireWatch(owned(stat(dir)) && realpathSync(current.dir)===dir);
        bind(dir,current);
        const delivery=startDelivery(current,service);
        try {
          const checking={...common,cycle,startedAt:new Date().toISOString()};
          save(dir,{...checking,state:"checking"});
          const home=mkdtempSync(join(tmpdir(),"alchemi-watch-"));
          try {
            const result=await poll(current,previous,home,delivery,{request,analyze,head,now,read,inventory,trace});
            latest={...checking,state:"complete",finishedAt:new Date().toISOString(),...result};
            if (trace) {
              latest.otlp=await trace.finish(latest);
              trace=undefined;
            }
            save(dir,latest);
            emit(latest);
          } finally { rmSync(home,{recursive:true,force:true}); }
        } finally { delivery.close(); }
        if (cycle<limit && !signal?.aborted) await wait(ms,signal);
      }
    } catch (error) {
      const failed={...common,state:"failed",finishedAt:new Date().toISOString(),exitCode:2};
      if (trace) failed.otlp=await trace.finish();
      save(dir,failed);
      throw error;
    }
  } finally { release(); }
  return latest;
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  process.umask(0o077);
  const stop=new AbortController();
  for (const name of ["SIGINT","SIGTERM"]) process.on(name,()=>stop.abort());
  try {
    const args=process.argv.slice(2);
    if (args.includes("--check-images")) {
      const flags=options(args);
      requireWatch(flags.check);
      const config=approved(flags.args);
      const home=mkdtempSync(join(tmpdir(),"alchemi-images-"));
      try {
        const report=imageReport(config,listImages(config.socket,home));
        console.log(JSON.stringify(report));
        process.exitCode=report.exitCode;
      } finally { rmSync(home,{recursive:true,force:true}); }
    } else if (args.includes("--systemd-unit")) console.log(renderUnit(args));
    else {
      const last=await watch(args,{signal:stop.signal,emit:result=>console.log(JSON.stringify(result))});
      process.exitCode=last?.exitCode??2;
    }
  } catch {
    console.error("Could not monitor projects. Check the pinned plan, watch and agent directories, permissions and locks.");
    process.exitCode=2;
  }
}
