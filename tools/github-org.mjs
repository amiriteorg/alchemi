// Self-hosted operator job. No writes to GitHub. See ADR 0064.
import {existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync} from "node:fs";
import {basename, isAbsolute, join, resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";
import {inspect} from "../crates/alchemi-cli/github-snapshot.mjs";
import {bounded} from "./forge-api.mjs";

class Stop extends Error {}
function check(ok, message) {
  if (!ok) throw new Stop(message);
}
const name = value => typeof value === "string" && /^[a-z0-9_.-]{1,100}$/i.test(value) && !/^\.+$/.test(value);
const hex = /^(?!0{40}$)[a-f0-9]{40}$/;
const codes = new Map([["no-new-findings",0],["review",1],["blocked",1],["incomplete",2]]);

function options(args) {
  const string = {type:"string"}, flag = {type:"boolean"};
  const v = parseArgs({args,options:{
    org:string, repo:{...string,multiple:true,default:[]}, all:flag, list:flag, output:string,
    contracts:string, "sandbox-image":string, "docker-socket":string,
  }}).values;
  check(/^[A-Za-z0-9][A-Za-z0-9-]{0,38}$/.test(v.org ?? "") &&
    [v.all,v.list,v.repo.length].filter(Boolean).length === 1 &&
    (v.list ? v.output === undefined : !!v.output),
    "Use --org NAME with --list, or with --output NEW_DIRECTORY and --repo NAME (repeatable) or --all.");
  check(v.repo.every(name) && new Set(v.repo.map(n=>n.toLowerCase())).size === v.repo.length,
    "Invalid or duplicate repository name.");
  const flags = [v.contracts,v["sandbox-image"],v["docker-socket"]];
  if (flags.some(f=>f!==undefined)) {
    check(v.repo.length && flags.every(Boolean) && isAbsolute(v.contracts) &&
      isAbsolute(v["docker-socket"]) && /^sha256:[0-9a-f]{64}$/.test(v["sandbox-image"]),
      "Runtime audits require named repositories, absolute --contracts and --docker-socket paths and a pinned --sandbox-image.");
  }
  return v;
}

function github(request, token) {
  const headers = {Accept:"application/vnd.github+json","User-Agent":"alchemi-org"};
  if (token) headers.Authorization = "Bearer " + token;
  return async path => {
    const read = () => request("https://api.github.com"+path, {
      method:"GET", redirect:"error", headers, signal:AbortSignal.timeout(20000),
    });
    let res = await read();
    if ([502,503,504].includes(res.status) && !res.headers.has("retry-after")) {
      await res.body?.cancel();
      await new Promise(done=>setTimeout(done,250+Math.random()*250));
      res = await read();
    }
    check(res.status === 200, "GitHub refused the read. Check access and API limits.");
    return {
      data:JSON.parse((await bounded(res)).toString("utf8")),
      next:/;\s*rel="next"/.test(res.headers.get("link") ?? ""),
    };
  };
}

async function inventory(org, get) {
  const repos = new Map(), ids = new Set();
  for (let page=1; page<=11; page++) {
    const {data:batch,next} = await get("/orgs/"+org+"/repos?type=all&sort=full_name&direction=asc&per_page=100&page="+page);
    check(Array.isArray(batch) && batch.length<=100 && repos.size+batch.length<=1000,
      "Cannot establish inventory within 1,000 visible repositories.");
    for (const repo of batch) {
      check(name(repo.name) && repo.full_name?.toLowerCase() === (org+"/"+repo.name).toLowerCase() &&
        Number.isSafeInteger(repo.id) && repo.id>0 && !ids.has(repo.id) &&
        !repos.has(repo.name.toLowerCase()) &&
        [repo.fork,repo.archived,repo.disabled,repo.private].every(b=>typeof b==="boolean"),
        "Unexpected or duplicate GitHub repository. Retry discovery.");
      ids.add(repo.id);
      const excluded = ["disabled","archived","fork"].find(key=>repo[key]);
      repos.set(repo.name.toLowerCase(), {name:repo.name, id:repo.id, private:repo.private, excluded});
    }
    if (!next && batch.length < 100) return repos;
  }
  throw new Stop("Incomplete GitHub inventory.");
}

function evidence(dir, head, code, runtime) {
  for (const file of ["review.json","review.sarif","digest.md"]) {
    const stat = lstatSync(join(dir,file));
    check(stat.isFile() && stat.size>0 && stat.size<=16*1024*1024, "Invalid CI bundle.");
  }
  const r = JSON.parse(readFileSync(join(dir,"review.json"),"utf8"));
  const sarif = JSON.parse(readFileSync(join(dir,"review.sarif"),"utf8"));
  const run = sarif.runs[0];
  check(sarif.version==="2.1.0" && sarif.runs.length===1 && run.properties.scope==="Nightly" &&
    run.properties.headCommit===head && run.properties.baseCommit===head &&
    run.properties.verdict===r.verdict && run.properties.behavior===r.behavior &&
    Array.isArray(run.results) && run.results.length===r.findings.length &&
    r.version===1 && r.scope==="nightly" && r.headCommit===head && r.baseCommit===head &&
    codes.has(r.verdict) && codes.get(r.verdict)===code &&
    Array.isArray(r.findings) && Array.isArray(r.impact.changed) && r.impact.changed.length>0 &&
    ["unverified","passed","failed"].includes(r.behavior) &&
    (runtime ? r.comparison?.image===runtime.image : r.behavior==="unverified" && !r.comparison),
    "Invalid nightly review.");
  const rules = new Map();
  for (const finding of r.findings) {
    const rule = /^[a-z0-9._-]{1,128}$/i.test(finding.rule) ? finding.rule : "other";
    const counts = rules.get(rule) ?? {rule,findings:0,blockers:0};
    counts.findings++;
    if (finding.priority==="blocker") counts.blockers++;
    rules.set(rule,counts);
  }
  return {
    verdict:r.verdict, behavior:r.behavior, inputs:r.impact.changed.length,
    findings:r.findings.length, blockers:r.findings.filter(f=>f.priority==="blocker").length,
    rules:[...rules.values()],
    digest:basename(dir)+"/digest.md",
  };
}

async function review(v, repo, root, get, analyze, env) {
  const row = {name:repo.name, id:repo.id, verdict:"incomplete", behavior:"unverified"};
  if (!repo.id || repo.excluded) return {...row,error:repo.excluded ?? "not-visible"};
  const repository = v.org+"/"+repo.name;
  const output = join(root,"repo-"+repo.id);
  let stage = "contract";
  try {
    let runtime;
    if (v.contracts) {
      const spec = join(v.contracts, repo.name+".json");
      check(lstatSync(spec).isFile(), "Missing contract.");
      runtime = {spec, image:v["sandbox-image"], socket:v["docker-socket"]};
    }
    stage = "revision";
    const {data:commits} = await get("/repositories/"+repo.id+"/commits?per_page=1");
    check(Array.isArray(commits) && commits.length===1 && typeof commits[0].sha==="string" &&
      hex.test(commits[0].sha), "Missing commit.");
    row.head = commits[0].sha;
    stage = "snapshot";
    const result = await analyze({repository,head:row.head,output,runtime,env});
    if (result.error) return {...row,error:result.error};
    stage = "ci-bundle";
    check(existsSync(output), "Missing review.");
    return {...row,...evidence(output,row.head,result.code,runtime)};
  } catch {
    return {...row,error:stage};
  }
}

function priorities(repositories) {
  const totals = new Map();
  for (const row of repositories) {
    for (const item of row.rules ?? []) {
      const current = totals.get(item.rule) ?? {rule:item.rule,repositories:0,findings:0,blockers:0};
      current.repositories++;
      current.findings+=item.findings;
      current.blockers+=item.blockers;
      totals.set(item.rule,current);
    }
  }
  return [...totals.values()].sort((a,b)=>b.blockers-a.blockers || b.repositories-a.repositories ||
    b.findings-a.findings || a.rule.localeCompare(b.rule,"en")).slice(0,10);
}

function markdown(summary) {
  const lines = ["# Alchemi · "+summary.org, "",
    "Visible repositories only. Static review leaves behavior unverified.", "",
    "| Repository | Commit | Verdict | Findings | Blockers | Behavior |",
    "| --- | --- | --- | ---: | ---: | --- |"];
  for (const row of summary.repositories) {
    const label = "`"+row.name+"`";
    const link = row.digest ? "["+label+"]("+row.digest+")" : label;
    lines.push("| "+[link, row.head?.slice(0,12) ?? "—", row.verdict+(row.error?" ("+row.error+")":""),
      row.findings ?? "—", row.blockers ?? "—", row.behavior].join(" | ")+" |");
  }
  if (summary.priorities.length) {
    lines.push("", "## Top checks by blockers and reach", "",
      "| Rule | Blockers | Repositories | Findings |", "| --- | ---: | ---: | ---: |");
    for (const item of summary.priorities) {
      lines.push("| `"+item.rule+"` | "+item.blockers+" | "+item.repositories+" | "+item.findings+" |");
    }
  }
  if (summary.selection==="all-visible") {
    lines.push("", "Automatic selection excluded "+summary.excluded.length+" repositories. See summary.json for scope.");
  }
  lines.push("");
  return lines.join("\n");
}

export async function organization(args,env,request=fetch,analyze=inspect) {
  const v = options(args);
  check((env.ALCHEMI_PAUSED ?? "false")==="false", "Organization reviews are paused.");
  check(env.ALCHEMI_GITHUB_TOKEN === undefined || /^\S+$/.test(env.ALCHEMI_GITHUB_TOKEN),
    "Expected a nonempty GitHub credential or an unset variable for anonymous access.");
  const get = github(request, env.ALCHEMI_GITHUB_TOKEN);
  const known = await inventory(v.org, get);
  const visible = [...known.values()];
  if (v.list) return {code:0,text:JSON.stringify({version:1,org:v.org,visible},null,2)};
  const targets = v.all ? visible.filter(r=>!r.excluded) :
    v.repo.map(input=>known.get(input.toLowerCase()) ?? {name:input});
  check(targets.length>0 && targets.length<=50, "Select between 1 and 50 repositories per run.");
  const root = resolve(v.output);
  mkdirSync(root,{mode:0o700});
  const repositories = [];
  for (const repo of targets) repositories.push(await review(v,repo,root,get,analyze,env));
  const code = Math.max(...repositories.map(r=>codes.get(r.verdict)));
  const summary = {version:1, org:v.org, selection:v.all?"all-visible":"named", visible:visible.length,
    excluded:v.all ? visible.filter(r=>r.excluded) : [], repositories,
    priorities:priorities(repositories), exitCode:code};
  const text = markdown(summary);
  const opts = {flag:"wx",mode:0o600};
  writeFileSync(join(root,"digest.md"),text,opts);
  writeFileSync(join(root,"summary.json"),JSON.stringify(summary,null,2)+"\n",opts);
  return {code,text};
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const {code,text} = await organization(process.argv.slice(2),process.env);
    console.log(text);
    process.exitCode = code;
  } catch (error) {
    console.error(error instanceof Stop ? error.message :
      "Organization review incomplete. Check arguments, GitHub access and the new output directory.");
    process.exitCode = 2;
  }
}
