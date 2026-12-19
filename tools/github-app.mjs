#!/usr/bin/env node
// Trusted, one-shot GitHub.com App runner. No listener or project configuration.
import {createPrivateKey,sign} from "node:crypto";
import {closeSync,constants,fstatSync,lstatSync,mkdirSync,openSync,readFileSync,rmSync,writeFileSync} from "node:fs";
import {isAbsolute,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {writeQueue} from "./alchemi-checker.mjs";
import {startDelivery} from "./agent-delivery.mjs";
import {bounded} from "./forge-api.mjs";
import {reviewInstallation} from "./github-org.mjs";
import {validPullScope} from "./github-pulls.mjs";
import {readRun,triage,validateScope,writeTriage} from "./triage.mjs";

const id=n=>Number.isSafeInteger(n) && n>0;
const help=`Alchemi · self-hosted GitHub App
  node tools/github-app.mjs --setup-url [--org OWNER]
  node tools/github-app.mjs --owner OWNER --app-id ID --installation ID --key-file /private/key.pem
    --init /private/scope.json
    OR --scope /private/scope.json --output /private/new-run [--pull-repo NAME ...]
       [--agent-directory /private/projects]

Use a trusted checkout. Read docs/github-app.md before scanning.
Exit 0 clear, 1 findings, 2 incomplete or unavailable. No public feedback.`;

function setupUrl(args) {
  const org=args.length===3 && args[1]==="--org"?args[2]:undefined;
  check(args.length===1 || org && /^[a-z0-9][a-z0-9-]{0,38}$/i.test(org));
  const owner=org?"/organizations/"+org:"";
  const url=new URL("https://github.com"+owner+"/settings/apps/new");
  url.search=new URLSearchParams({url:"https://alchemi.sh",public:"false",webhook_active:"false",
    contents:"read",pull_requests:"read"});
  return {code:0,text:url.href};
}

const privateFile={mode:0o600,flag:"wx"};
function check(value) {
  if (!value) throw Error("Invalid GitHub App scope or response.");
}

function read(path,secret=false) {
  check(isAbsolute(path));
  const fd=openSync(path,constants.O_RDONLY|constants.O_NOFOLLOW|constants.O_NONBLOCK);
  try {
    const stat=fstatSync(fd);
    check(stat.isFile() && stat.size>0 && stat.size<=65536);
    if (secret) check(stat.uid===process.getuid() && !(stat.mode&0o077));
    return readFileSync(fd);
  } finally { closeSync(fd); }
}

function jwt(path,app) {
  const bytes=read(path,true);
  try {
    const key=createPrivateKey({key:bytes,format:"pem"});
    check(key.asymmetricKeyType==="rsa" && key.asymmetricKeyDetails.modulusLength>=2048);
    const encode=value=>Buffer.from(JSON.stringify(value)).toString("base64url");
    const now=Math.floor(Date.now()/1000);
    const payload=encode({alg:"RS256",typ:"JWT"})+"."+encode({iss:app,iat:now-60,exp:now+540});
    return payload+"."+sign("RSA-SHA256",Buffer.from(payload),key).toString("base64url");
  } finally { bytes.fill(0); }
}

function options(args) {
  const string={type:"string"};
  const {values:v,tokens}=parseArgs({args,tokens:true,options:{
    owner:string,"app-id":string,installation:string,"key-file":string,
    init:string,scope:string,output:string,"agent-directory":string,"pull-repo":{...string,multiple:true,default:[]},
  }});
  const flags=tokens.filter(t=>t.kind==="option" && t.name!=="pull-repo").map(t=>t.name);
  check(new Set(flags).size===flags.length && v.owner && /^[a-z0-9][a-z0-9-]{0,38}$/i.test(v.owner));
  for (const key of ["app-id","installation"]) check(/^[1-9]\d*$/.test(v[key]) && id(Number(v[key])));
  const pulls=v["pull-repo"];
  if (v["agent-directory"]!==undefined) {
    check(v.init===undefined && isAbsolute(v["agent-directory"]));
  }
  if (v.init!==undefined) {
    check(isAbsolute(v.init) && v.scope===undefined && v.output===undefined && !pulls.length);
    check(!lstatSync(v.init,{throwIfNoEntry:false}));
  } else {
    check(isAbsolute(v.output));
    v.expected=JSON.parse(read(v.scope));
    v.ids=validateScope(v.expected,v.owner);
    check(validPullScope(pulls,v.expected.repositories.map(r=>r.name)));
  }
  return v;
}

async function send(request,token,path,method="GET",body) {
  const response=await request("https://api.github.com"+path,{
    method,redirect:"error",signal:AbortSignal.timeout(20000),
    headers:{Accept:"application/vnd.github+json","User-Agent":"alchemi-app",
      Authorization:"Bearer "+token,"Content-Type":"application/json"},
    body:body && JSON.stringify(body),
  });
  const expected=method==="DELETE"?204:method==="POST"?201:200;
  if (response.status!==expected) {
    await response.body?.cancel();
    throw Error("GitHub refused the App operation.");
  }
  if (method==="DELETE") return;
  check(!/;\s*rel="next"/.test(response.headers.get("link")??""));
  return JSON.parse((await bounded(response)).toString("utf8"));
}

async function repositories(request,token,account,ids) {
  const {repositories:rows,total_count:count}=await send(request,token,"/installation/repositories?per_page=100");
  check(Array.isArray(rows) && rows.length===count && count>0 && count<=50);
  const scope={version:1,org:account.login,maxAgeHours:26,repositories:[]};
  const batch=rows.map(r=>{
    check(r.owner?.id===account.id && r.owner.login.toLowerCase()===account.login.toLowerCase() &&
      r.full_name.toLowerCase()===(account.login+"/"+r.name).toLowerCase() &&
      [r.archived,r.disabled,r.private,r.fork].every(b=>typeof b==="boolean"));
    scope.repositories.push({id:r.id,name:r.name});
    const {id,name,full_name,archived,disabled,fork}=r;
    return {id,name,full_name,archived,disabled,fork,private:r.private};
  }).sort((a,b)=>a.id-b.id);
  const live=validateScope(scope,account.login);
  if (ids) check(ids.length===live.length && ids.every(i=>live.includes(i)));
  return {batch,scope};
}

async function withInstallation(v,request,work) {
  const app=Number(v["app-id"]),auth=jwt(v["key-file"],app);
  const path="/app/installations/"+v.installation;
  const installation=await send(request,auth,path);
  const account=installation.account;
  check(installation.id===Number(v.installation) && installation.app_id===app &&
    installation.suspended_at===null && ["User","Organization"].includes(account.type) &&
    id(account.id) && account.login.toLowerCase()===v.owner.toLowerCase());
  const permissions={metadata:"read"};
  if (!v.init) permissions.contents="read";
  if (v["pull-repo"].length) permissions.pull_requests="read";
  const issued=await send(request,auth,path+"/access_tokens","POST",{permissions,repository_ids:v.ids});
  const {token}=issued;
  check(typeof token==="string" && /^[\x21-\x7e]{1,8192}$/.test(token));
  try {
    check(isDeepStrictEqual(issued.permissions,permissions) && Date.parse(issued.expires_at)>Date.now());
    const live=await repositories(request,token,account,v.ids);
    if (v.init) return live.scope;
    const names=v["agent-directory"]?v.expected.repositories.map(r=>r.name):v["pull-repo"];
    for (const name of names) {
      const expected=v.expected.repositories.find(r=>r.name.toLowerCase()===name.toLowerCase());
      check(expected && live.batch.some(r=>r.id===expected.id && r.name.toLowerCase()===name.toLowerCase()));
    }
    const result=await work(token,live.batch);
    const after=await repositories(request,token,account,v.ids);
    check(isDeepStrictEqual(live.batch,after.batch) && Date.parse(issued.expires_at)>Date.now());
    return result;
  } finally {
    await send(request,token,"/installation/token","DELETE");
  }
}

// Only copy the generated static JSON briefs. A new generation with no
// matching file withdraws a closed PR, missing inventory or mismatched pin.
function stageInboxes(delivery,root,dashboard,pulls) {
  for (const project of dashboard.projects) {
    const {id,name,head,verdict}=project;
    const dir=delivery.generation(id),key=name.toLowerCase();
    mkdirSync(dir,{mode:0o700});
    const copy=(folder,file,revision,pr)=>{
      const bytes=read(join(root,folder,file));
      const brief=JSON.parse(bytes);
      check(brief.repository===dashboard.org+"/"+name && brief.head===revision &&
        brief.behavior==="unverified" && brief.verifiedPatch===false &&
        (pr ? brief.pull?.repositoryId===id && brief.pull.id===pr.id &&
          brief.pull.number===pr.number && brief.base===pr.base && brief.pull.target===pr.target
          : !brief.pull));
      mkdirSync(join(dir,folder),{mode:0o700,recursive:true});
      writeFileSync(join(dir,folder,file),bytes,privateFile);
    };
    if (verdict!=="incomplete" && !dashboard.coverage.headMismatches.some(m=>m.id===id)) {
      copy("agents",key+".json",head);
    }
    const selection=pulls?.projects.find(p=>p.id===id);
    for (const pr of selection?.requests??[]) {
      if (pr.inbox) copy(join("pulls/inbox",key),"pr-"+pr.number+".json",pr.head,pr);
    }
  }
}

export async function appReview(args,env,request=fetch,analyze) {
  if (args.length===1 && args[0]==="--help") return {code:0,text:help};
  if (args[0]==="--setup-url") return setupUrl(args);
  check((env.ALCHEMI_PAUSED??"false")==="false");
  const v=options(args);
  if (v.init) {
    const scope=await withInstallation(v,request);
    writeFileSync(v.init,JSON.stringify(scope,null,2)+"\n",privateFile);
    return {code:0,text:"Private scope created. Review the selected repositories before scanning."};
  }
  const output=resolve(v.output);
  mkdirSync(output,{mode:0o700});
  const created=lstatSync(output);
  let delivery;
  try {
    if (v["agent-directory"]) {
      delivery=startDelivery({agentDirectory:resolve(v["agent-directory"]),dir:output,
        owner:v.owner,projects:v.expected.repositories,app:[v["app-id"],v.installation]});
    }
    const root=join(output,"review");
    const result=await withInstallation(v,request,(token,batch)=>
      reviewInstallation(v.owner,batch,v["pull-repo"],root,
        {PATH:env.PATH,ALCHEMI_GITHUB_TOKEN:token},request,analyze));
    writeQueue(v.owner,root,result.inventory);
    const dashboard=triage(readRun(root),undefined,"blocker",v.expected);
    writeTriage(join(output,"inbox"),dashboard);
    const exitCode=Math.max(result.inventory,dashboard.exitCode,result.pulls?.exitCode??0);
    const run={version:1,behavior:"unverified",exitCode,inventory:result.inventory,
      coverage:dashboard.coverage,pulls:result.pulls};
    if (delivery) {
      stageInboxes(delivery,root,dashboard,result.pulls);
      check(isDeepStrictEqual(v.expected,JSON.parse(read(v.scope))));
    }
    writeFileSync(join(output,"result.json"),JSON.stringify(run,null,2)+"\n",privateFile);
    delivery?.publish(v.ids);
    const requests=result.pulls?.projects.flatMap(p=>p.requests)??[];
    return {code:exitCode,text:"Alchemi · "+dashboard.coverage.complete+"/"+v.ids.length+
      " complete inventories · "+dashboard.totals.findings+" static findings · "+requests.length+
      " pull requests · "+requests.reduce((n,r)=>n+(r.changes?.findings??0),0)+" new PR findings · behavior unverified"};
  } catch (error) {
    const current=lstatSync(output,{throwIfNoEntry:false});
    if (current?.dev===created.dev && current.ino===created.ino) rmSync(output,{recursive:true,force:true});
    throw error;
  } finally { delivery?.close(); }
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const result=await appReview(process.argv.slice(2),process.env);
    console.log(result.text);
    process.exitCode=result.code;
  } catch {
    console.error("App review unavailable. See --help. Check key permissions, installation access, stable revisions and fresh output. Verify token revocation.");
    process.exitCode=2;
  }
}
