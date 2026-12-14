// Trusted job entry point for GitLab and Forgejo. Never load from a PR checkout.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {lstatSync, readFileSync, realpathSync} from "node:fs";
import {dirname, isAbsolute, join, relative, resolve, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";

const script = fileURLToPath(import.meta.url);
const cli = fileURLToPath(new URL("../target/release/alchemi",import.meta.url));
const sha = /^[a-f0-9]{40}$/;
const codes = new Map([["no-new-findings",0],["review",1],["blocked",1],["incomplete",2]]);
const marker = "<!-- alchemi:forge-review:v1 -->";
const hash = text => createHash("sha256").update(text).digest("hex");
const id = n => Number.isSafeInteger(n) && n>0;
class ReviewError extends Error {}
function check(ok,message) {
  if (!ok) throw new ReviewError(message);
}
function options(args,env) {
  const string = {type:"string"};
  const v = parseArgs({args,options:{
    root:string,output:string,head:string,base:string,spec:string,"sandbox-image":string,
    "docker-socket":string,forge:string,server:string,repo:string,pr:string,"bot-id":string,
    "max-reviews":string,publish:{type:"boolean"},
  }}).values;
  check((env.ALCHEMI_PAUSED??"false")==="false","Alchemi paused or invalid pause setting.");
  check(v.root && v.output && sha.test(v.head) && sha.test(v.base),
    "Expected --root PATH --output NEW_DIR --base SHA --head SHA.");
  v.root = realpathSync(v.root);
  v.output = resolve(v.output);
  const external = file => {
    const rel = relative(v.root,realpathSync(file));
    return isAbsolute(file) && (rel===".." || rel.startsWith(".."+sep));
  };
  check(external(script) && external(cli) && external(dirname(v.output)),
    "Keep the reviewer and artifacts outside the checkout.");
  check(!lstatSync(v.output,{throwIfNoEntry:false}),"Choose a new CI artifact directory.");
  const flags = [v.spec,v["docker-socket"],v["sandbox-image"]];
  if (flags.some(x=>x!==undefined)) {
    check(flags.every(Boolean) && external(v.spec) && external(v["docker-socket"]) &&
      /^sha256:[a-f0-9]{64}$/.test(v["sandbox-image"]), "Invalid or incomplete sandbox inputs.");
  }
  if (!v.publish) return v;
  v.limit = Number(v["max-reviews"]??20);
  check(["gitlab","forgejo"].includes(v.forge) && env.ALCHEMI_FORGE_TOKEN &&
    /^[1-9]\d{0,14}$/.test(v["bot-id"]) && /^[1-9]\d{0,14}$/.test(v.pr) &&
    id(v.limit) && v.limit<=100,"Missing or invalid publication settings.");
  const server = new URL(v.server);
  check(server.protocol==="https:" && !server.username && !server.password &&
    !server.search && !server.hash && /^[/a-zA-Z0-9_.-]+$/.test(server.pathname),
    "Expected a trusted HTTPS installation URL.");
  v.server = server.href.replace(/\/$/,"");
  const parts = v.repo.split("/");
  check(parts.length>=2 && (parts.length===2 || v.forge==="gitlab") &&
    parts.every(p=>/^[a-zA-Z0-9_.-]+$/.test(p) && !/^\.+$/.test(p)),
    "Invalid repository path.");
  return v;
}

function analyze(v,env,deadline) {
  const args = ["ci",v.root,"--base",v.base,"--head",v.head,"--merge-base","--output",v.output];
  if (v.spec) args.push("--spec",v.spec,"--sandbox-image",v["sandbox-image"],"--docker-socket",v["docker-socket"]);
  const child = spawnSync(cli,args,{cwd:dirname(v.output),env:{PATH:env.PATH},
    stdio:"ignore",timeout:deadline-Date.now(),killSignal:"SIGKILL"});
  check(!child.error && [0,1,2].includes(child.status),"CI failed to finish.");
  const read = name => readFileSync(join(v.output,name),"utf8");
  const r = JSON.parse(read("review.json"));
  const sarif = JSON.parse(read("review.sarif")).runs[0];
  check(r.version===1 && !r.scope && r.headCommit===v.head && r.targetCommit===v.base &&
    sha.test(r.baseCommit) && codes.get(r.verdict)===child.status &&
    (v.spec ? r.comparison?.image===v["sandbox-image"] : !r.comparison && r.behavior==="unverified") &&
    sarif.properties.headCommit===v.head && sarif.properties.baseCommit===r.baseCommit &&
    sarif.properties.verdict===r.verdict && sarif.results.length===r.findings.length && read("digest.md"),
    "Missing or inconsistent CI evidence.");
  return r;
}

// Publish a bounded summary. Never interpolate source, evidence, contract values,
// rule prose or raw branch names into the remote Markdown.
function summary(r) {
  const code = s => "\x60"+encodeURIComponent(s.slice(0,200)).replaceAll("%2F","/")+"\x60";
  const lines = [
    marker,"## Alchemi · "+r.verdict,"",
    "Head "+code(r.headCommit)+" · Target "+code(r.targetCommit),
    "Merge base "+code(r.baseCommit),"",
    r.impact.changed.length+" supported inputs · "+r.findings.length+" findings · "+
      r.impact.tests.length+" affected tests",
    "Behavior **"+r.behavior+"**",
  ];
  if (r.comparison) {
    const c = r.comparison;
    lines.push(c.regressions.length+" regressions · "+c.removedChecks.length+" missing checks · "+
      (c.current.skippedTests??0)+" skipped tests");
    if (c.suiteChanged) lines.push("Collected test identities changed.");
    if (c.testReplay) lines.push("Original tests · "+c.testReplay.status);
  } else lines.push("Static review only. No project tests ran.");
  lines.push("");
  for (const f of r.findings.slice(0,10)) {
    const side = f.rule.startsWith("change.removed-") ? "base" : "head";
    lines.push("- "+side+" "+code(f.file+":"+f.line)+" · "+code(f.rule)+" · "+f.priority);
  }
  lines.push("","See the job artifacts for the full review and SARIF.");
  return lines.join("\n");
}

function client(v,token,request,deadline) {
  const lab = v.forge==="gitlab";
  const url = v.server+(lab?"/api/v4":"/api/v1");
  const headers = {"Content-Type":"application/json",Accept:"application/json",
    ...(lab?{"PRIVATE-TOKEN":token}:{Authorization:"token "+token})};
  return async (path,method="GET",body) => {
    const left = deadline-Date.now();
    check(left>0,"Review deadline reached.");
    const response = await request(url+path,{method,headers,redirect:"error",
      signal:AbortSignal.timeout(Math.min(left,20000)),
      body:body===undefined?undefined:JSON.stringify(body)});
    check(response.status===(method==="POST"?201:200),"Forge refused the request.");
    const chunks = [];
    let size = 0;
    for await (const chunk of response.body) {
      size+=chunk.length;
      check(size<=8*1024*1024,"Forge response exceeded the size limit.");
      chunks.push(chunk);
    }
    return {data:JSON.parse(Buffer.concat(chunks).toString("utf8")),headers:response.headers};
  };
}

function forge(v,send) {
  const lab = v.forge==="gitlab";
  const repo = lab?"/projects/"+encodeURIComponent(v.repo):"/repos/"+v.repo;
  const pull = repo+(lab?"/merge_requests/":"/pulls/")+v.pr;
  const list = lab?pull+"/notes":repo+"/issues/"+v.pr+"/comments";
  const owner = c=>lab?c.author?.id:c.user?.id;
  const bot = Number(v["bot-id"]);
  const context = "alchemi/review-"+v.pr;
  let projectId;
  const statuses = repo+"/statuses/"+v.head;

  async function current(previous) {
    if (lab && !previous) {
      const {data:project} = await send(repo);
      check(id(project.id) && project.path_with_namespace===v.repo,"Unexpected GitLab project.");
      projectId = project.id;
    }
    const {data:p} = await send(pull);
    const source = lab?p.source_branch:p.head?.ref;
    const target = lab?p.target_branch:p.base?.ref;
    const local = lab ?
      p.state==="opened" && String(p.iid)===v.pr && p.project_id===projectId &&
        p.source_project_id===p.project_id && p.target_project_id===p.project_id && p.sha===v.head :
      p.state==="open" && String(p.number)===v.pr && p.head?.sha===v.head && p.base?.sha===v.base &&
        p.head.repo?.full_name===v.repo && p.base.repo?.full_name===v.repo;
    check(local && source && target && source!==target && !source.toLowerCase().startsWith("alchemi/") &&
      (!previous || (previous.source===source && previous.target===target)),
      "Expected an open same-project review at the pinned revisions.");
    const branches = repo+(lab?"/repository/branches/":"/branches/");
    for (const [name,expected] of [[source,v.head],[target,v.base]]) {
      check(name!=="." && name!=="..","Invalid branch.");
      const {data:branch} = await send(branches+encodeURIComponent(name));
      check(branch.name===name && branch.commit?.id===expected,"A reviewed branch moved.");
    }
    return {source,target};
  }

  function owned(c) {
    return owner(c)===bot && typeof c.body==="string" && c.body.startsWith(marker);
  }
  async function previous() {
    let own;
    for (let page=1; page<=10; page++) {
      const {data,headers} = await send(list+(lab?"?per_page=100&page="+page:""));
      check(Array.isArray(data),"Invalid comment list.");
      for (const c of data) {
        if (!owned(c)) continue;
        check(!own && id(c.id),"Ambiguous review ownership.");
        const body = c.body.replaceAll("\r\n","\n");
        const match = /\n<!-- alchemi:runs=([1-9]\d{0,2}) -->$/.exec(body);
        check(match && body.startsWith(marker+"\n"),"Invalid review counter.");
        own = {id:c.id,body,runs:Number(match[1])};
      }
      const next = headers.get("x-next-page") || /rel="?next"?/.test(headers.get("link")??"");
      if (!lab) {
        check(!next,"Unexpected Forgejo comment pagination.");
        return own;
      }
      if (!next && data.length<100) return own;
    }
    throw new ReviewError("Too many review comments to establish ownership.");
  }
  async function save(own,body) {
    const path = own ? (lab?list+"/":repo+"/issues/comments/")+own.id : list;
    const {data:c} = await send(path,own?(lab?"PUT":"PATCH"):"POST",{body});
    check(owned(c) && id(c.id) && (!own || c.id===own.id) && c.body.replaceAll("\r\n","\n")===body,
      "Forge did not confirm the expected review comment.");
    return c.id;
  }

  async function status(refs,report,text) {
    const state = codes.get(report.verdict)===0 ? "success" : lab?"failed":"failure";
    const description = "Alchemi "+report.verdict+" · behavior "+report.behavior+" · "+hash(text).slice(0,16);
    const path = lab ? repo+"/repository/commits/"+v.head+"/statuses?"+
      new URLSearchParams({ref:refs.source,name:context,sort:"desc",per_page:"1"}):
      statuses+"?sort=highestindex&limit=50";
    const {data:recent} = await send(path);
    check(Array.isArray(recent),"Invalid status response.");
    const matches = s => lab ? s.name===context && s.sha===v.head && s.ref===refs.source : s.context===context;
    const confirmed = s=>s && matches(s) && s.status===state && s.description===description &&
      (lab?s.author?.id:s.creator?.id)===bot && (!lab || s.allow_failure!==true);
    if (confirmed(recent.find(matches))) return;
    await current(refs);
    const {data:s} = await send(statuses,"POST",lab ?
      {name:context,state,ref:refs.source,description} : {context,state,description});
    check(confirmed(s),"Forge did not confirm the expected commit status.");
  }
  return {current,previous,save,status};
}

async function publish(v,r,text,send) {
  const {data:user} = await send("/user");
  check(user.id===Number(v["bot-id"]),"Unexpected forge account.");
  const api = forge(v,send);
  const refs = await api.current();
  const prior = await api.previous();
  const runs = prior?.runs??0;
  const tracked = n=>text+"\n<!-- alchemi:runs="+n+" -->";
  const changed = prior?.body!==tracked(runs);
  check(!changed || runs<v.limit,"PR review budget reached.");
  await api.current(refs);
  const latest = await api.previous();
  check(latest?.id===prior?.id && latest?.body===prior?.body,"Concurrent review detected.");
  const body = changed?tracked(runs+1):prior.body;
  const comment = changed?await api.save(prior,body):prior.id;
  await api.current(refs);
  const saved = await api.previous();
  check(saved?.id===comment && saved.body===body,"Review changed before status publication.");
  await api.status(refs,r,text);
  await api.current(refs);
}

export async function review(args,env,request=fetch) {
  const v = options(args,env);
  const deadline = Date.now()+15*60*1000;
  const r = analyze(v,env,deadline);
  const body = summary(r);
  if (v.publish) await publish(v,r,body,client(v,env.ALCHEMI_FORGE_TOKEN,request,deadline));
  return {body,code:codes.get(r.verdict)};
}

if (process.argv[1] && resolve(process.argv[1])===script) {
  try {
    const result = await review(process.argv.slice(2),process.env);
    process.stdout.write(result.body+"\n");
    process.exitCode = result.code;
  } catch (e) {
    console.error(e instanceof ReviewError?e.message:"Review incomplete. Check inputs, local artifacts and forge access.");
    process.exitCode = 2;
  }
}
