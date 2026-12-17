// One serialized poll per trusted repository. No checkout, listener or source execution.
import {lstatSync,mkdirSync,mkdtempSync,readFileSync,realpathSync,renameSync,rmSync,rmdirSync,writeFileSync} from "node:fs";
import {basename,isAbsolute,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {run} from "../crates/alchemi-cli/github-snapshot.mjs";
import {check,client,id,pinned,validateForge} from "./forge-api.mjs";
import {review} from "./forge-review.mjs";

const script=fileURLToPath(import.meta.url);
const sha=value=>typeof value==="string" && /^(?!0{40}$)[a-f0-9]{40}$/.test(value);
const numeric=value=>/^[1-9]\d{0,14}$/.test(value);
const branch=name=>typeof name==="string" && name.length>0 && name.length<=1024 &&
  !/[\p{C}\\]/u.test(name) && name.split("/").every(p=>p && p!=="." && p!=="..");

function options(args,env) {
  const s={type:"string"};
  const {tokens,values:v}=parseArgs({args,tokens:true,options:{
    server:s,repo:s,"repo-id":s,"bot-id":s,state:s,publish:{type:"boolean"},"max-reviews":s,
  }});
  check(tokens.length===Object.keys(v).length && (env.ALCHEMI_PAUSED??"false")==="false" &&
    numeric(v["repo-id"]) && numeric(v["bot-id"]) && isAbsolute(v.state) &&
    (v["max-reviews"]===undefined || (v.publish && numeric(v["max-reviews"]) && Number(v["max-reviews"])<=100)) &&
    typeof env.ALCHEMI_FORGE_TOKEN==="string" && /^[!-~]{1,4096}$/.test(env.ALCHEMI_FORGE_TOKEN),
    "Paused or invalid poll configuration.");
  v.forge="forgejo";
  validateForge(v);
  const state=lstatSync(v.state);
  check(state.isDirectory() && state.uid===process.getuid() && !(state.mode&0o077),
    "Expected a private state directory.");
  v.state=realpathSync(v.state);
  return v;
}

function selection(p,v) {
  const repo=Number(v["repo-id"]);
  check(id(p.id) && id(p.number) && numeric(p.number) && p.state==="open" && id(p.user?.id) &&
    p.base?.repo?.id===repo && p.base.repo.full_name===v.repo && typeof p.draft==="boolean",
    "Invalid pull request.");
  const key={number:p.number,id:p.id};
  if (p.draft) return {...key,reason:"draft"};
  if (p.user.id===Number(v["bot-id"])) return {...key,reason:"bot"};
  check(id(p.head?.repo?.id),"Missing source repository.");
  if (p.head.repo.id!==repo) {
    check(p.head.repo.full_name!==v.repo,"Conflicting repository identity.");
    return {...key,reason:"fork"};
  }
  check(p.head.repo.full_name===v.repo && branch(p.head.ref) && branch(p.base.ref) &&
    p.head.ref!==p.base.ref && sha(p.head.sha) && sha(p.base.sha),"Invalid branch identity.");
  if (p.head.ref.toLowerCase().startsWith("alchemi/")) return {...key,reason:"repair"};
  return {...key,author:p.user.id,source:p.head.ref,target:p.base.ref,head:p.head.sha,base:p.base.sha};
}

async function discover(v,send) {
  const rows=[], numbers=new Set(), ids=new Set();
  let total;
  for (let page=1; page<=100; page++) {
    const {data,headers}=await send("/repos/"+v.repo+"/pulls?state=open&limit=50&page="+page);
    const count=headers.get("x-total-count");
    check(/^(0|[1-9]\d?|100)$/.test(count) && (total===undefined || total===Number(count)) &&
      Array.isArray(data) && data.length<=50 && (data.length || count==="0"),"Incomplete pull list.");
    total=Number(count);
    for (const p of data) {
      const row=selection(p,v);
      check(!numbers.has(row.number) && !ids.has(row.id),"Duplicate pull request.");
      numbers.add(row.number);
      ids.add(row.id);
      rows.push(row);
    }
    check(rows.length<=total,"Unexpected pull count.");
    if (rows.length===total) {
      check(!/rel="?next"?/i.test(headers.get("link")??""),"Contradictory pagination.");
      return rows.sort((a,b)=>a.number-b.number);
    }
  }
  throw Error("Pull limit exceeded.");
}

async function download(v,env,user,rows,cwd,deadline,execute) {
  const clean={PATH:env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1",
    GIT_TERMINAL_PROMPT:"0",GIT_ALLOW_PROTOCOL:"https",GIT_NO_LAZY_FETCH:"1"};
  async function git(args,settings,limit) {
    const timeout=Math.min(limit,deadline-Date.now());
    check(timeout>0 && await execute("git",args,{cwd,env:settings},timeout)===0,"Git acquisition failed.");
  }
  await git(["init","--quiet","--template=","--object-format=sha1"],clean,10000);
  const url=v.server+"/"+v.repo+".git";
  const basic=Buffer.from(user+":"+env.ALCHEMI_FORGE_TOKEN).toString("base64");
  // Full ancestry is required for a real merge base. No persisted remote or ref.
  const commits=new Set(rows.flatMap(r=>[r.base,r.head]));
  await git(["-c","http.followRedirects=false","-c","fetch.fsckObjects=true","fetch",
    "--no-auto-maintenance","--no-tags","--no-recurse-submodules","--no-write-fetch-head",url,...commits],
    {...clean,GIT_CONFIG_COUNT:"1",GIT_CONFIG_KEY_0:"http."+url+"/.extraHeader",
      GIT_CONFIG_VALUE_0:"Authorization: Basic "+basic},120000);
}

async function inspect(v,env,row,root,dir,send,request,deadline) {
  const {number,head,base}=row;
  const result={number,pullId:row.id,head,base,publication:v.publish?"withheld":"off"};
  const opts={...v,pr:String(number),head,base};
  const api=pinned(opts,async path=>{
    const response=await send(path);
    if (path===api.pull) check(isDeepStrictEqual(selection(response.data,v),row),"Review changed.");
    return response;
  });
  const output=join(dir,String(number));
  const args=["--root",root,"--head",head,"--base",base,"--output",output];
  if (v.publish) args.push("--forge","forgejo","--server",v.server,"--repo",v.repo,
    "--pr",String(number),"--bot-id",v["bot-id"],"--max-reviews",v["max-reviews"]??"20","--publish");
  let stage="identity";
  try {
    await api.current();
    stage="review";
    // Recheck the numeric identity and branch names immediately before each
    // write as well as the existing adapter's ownership and branch tip checks.
    const guarded=async (url,options)=>{
      if (options.method!=="GET") {
        await api.current();
        result.publication="unconfirmed";
      }
      return request(url,options);
    };
    const {code}=await review(args,env,guarded,deadline);
    stage="confirmation";
    await api.current();
    const report=JSON.parse(readFileSync(join(output,"review.json")));
    return {...result,code,verdict:report.verdict,findings:report.findings.length,
      behavior:"unverified",publication:v.publish?"confirmed":"off"};
  } catch {
    return {...result,code:2,error:stage};
  }
}

export async function poll(args,env,request=fetch,execute=run) {
  const v=options(args,env);
  const started=Date.now(), deadline=started+900000;
  const send=client(v,env.ALCHEMI_FORGE_TOKEN,request,deadline);
  const lock=join(v.state,"poll.lock");
  mkdirSync(lock,{mode:0o700});
  try {
    const {data:user}=await send("/user");
    check(user.id===Number(v["bot-id"]) && typeof user.login==="string" &&
      /^[a-zA-Z0-9_.-]+$/.test(user.login),"Unexpected bot.");
    const {data:repo}=await send("/repos/"+v.repo);
    check(repo.id===Number(v["repo-id"]) && repo.full_name===v.repo && repo.archived===false,
      "Unexpected repository.");
    const rows=await discover(v,send);
    check(isDeepStrictEqual(rows,await discover(v,send)),"Open reviews changed during discovery.");
    const active=rows.filter(r=>!r.reason);
    const dir=mkdtempSync(join(v.state,"poll-"));
    const root=join(dir,"objects");
    const pulls=[];
    if (active.length) {
      mkdirSync(root,{mode:0o700});
      try {
        await download(v,env,user.login,active,root,deadline,execute);
        for (const row of active) pulls.push(await inspect(v,env,row,root,dir,send,request,deadline));
      } finally { rmSync(root,{recursive:true,force:true}); }
    }
    for (const {number,id,reason} of rows) if (reason) pulls.push({number,pullId:id,reason});
    const result={version:1,repositoryId:repo.id,botId:user.id,run:basename(dir),startedAt:new Date(started).toISOString(),
      durationMs:Date.now()-started,code:Math.max(0,...pulls.map(p=>p.code??0)),pulls:pulls.sort((a,b)=>a.number-b.number)};
    writeFileSync(join(dir,"report.tmp"),JSON.stringify(result)+"\n",{flag:"wx",mode:0o600});
    renameSync(join(dir,"report.tmp"),join(dir,"report.json"));
    return result;
  } finally { rmdirSync(lock); }
}

if (process.argv[1] && resolve(process.argv[1])===script) {
  try {
    const result=await poll(process.argv.slice(2),process.env);
    console.log(JSON.stringify(result));
    process.exitCode=result.code;
  } catch {
    console.error("Forgejo poll incomplete. Check configuration, lock, open reviews and access.");
    process.exitCode=2;
  }
}
