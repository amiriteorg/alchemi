// Self-hosted operator job. No writes to GitHub. See ADR 0064.
import {existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync} from "node:fs";
import {basename, isAbsolute, join, resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual, parseArgs} from "node:util";
import {inspect} from "../crates/alchemi-cli/github-snapshot.mjs";
import {bounded} from "./forge-api.mjs";
import {pullDigest,reviewPulls,validPullScope} from "./github-pulls.mjs";
import {writeBrief} from "./agent-brief.mjs";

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
    "pull-repo":{...string,multiple:true,default:[]},
    org:string, user:string, repo:{...string,multiple:true,default:[]}, all:flag, list:flag, output:string, since:string,
    contracts:string, "sandbox-image":string, "docker-socket":string,
  }}).values;
  check((v.org===undefined)!==(v.user===undefined) &&
    /^[A-Za-z0-9][A-Za-z0-9-]{0,38}$/.test(v.org ?? v.user ?? "") &&
    [v.all,v.list,v.repo.length].filter(Boolean).length === 1 &&
    (v.list ? v.output === undefined : !!v.output),
    "Use --org NAME or --user NAME with --list, or with --output NEW_DIRECTORY and --repo NAME (repeatable) or --all.");
  v.owner=v.org??v.user;
  check(v.repo.every(name) && new Set(v.repo.map(n=>n.toLowerCase())).size === v.repo.length,
    "Invalid or duplicate repository name.");
  check(v.since===undefined || (!v.list && v.since.length>0), "Use --since with --repo or --all.");
  check(!v["pull-repo"].length || (!v.list && !v.contracts && validPullScope(v["pull-repo"],v.repo)),
    "Use --pull-repo with up to 10 distinct selected projects and static review only.");
  const flags = [v.contracts,v["sandbox-image"],v["docker-socket"]];
  if (flags.some(f=>f!==undefined)) {
    check(v.repo.length && flags.every(Boolean) && isAbsolute(v.contracts) &&
      isAbsolute(v["docker-socket"]) && /^sha256:[0-9a-f]{64}$/.test(v["sandbox-image"]),
      "Runtime audits require named repositories, absolute --contracts and --docker-socket paths and a pinned --sandbox-image.");
  }
  return v;
}

// Only commit pins are reused. The trusted local report never selects a URL,
// repository, runtime image, contract or output path.
function previous(v) {
  const stat = lstatSync(v.since);
  check(stat.isFile() && stat.size>0 && stat.size<=16*1024*1024, "Invalid previous summary.");
  const prior = JSON.parse(readFileSync(v.since,"utf8"));
  const owner = v.user ? prior?.user : prior?.org;
  check(prior?.version===1 && typeof owner==="string" && owner.toLowerCase()===v.owner.toLowerCase() &&
    (v.user ? prior.org : prior.user)===undefined &&
    ["named","all-visible"].includes(prior.selection) && Array.isArray(prior.repositories) &&
    prior.repositories.length>0 && prior.repositories.length<=50, "Expected a previous summary for this GitHub owner.");
  const byName = new Map(), ids = new Set();
  for (const row of prior.repositories) {
    check(name(row?.name) && !byName.has(row.name.toLowerCase()) &&
      Number.isSafeInteger(row.id) && row.id>0 && !ids.has(row.id) &&
      typeof row.head==="string" && hex.test(row.head), "Invalid or duplicate previous repository pin.");
    byName.set(row.name.toLowerCase(),row);
    ids.add(row.id);
  }
  return byName;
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

function addRepositories(owner,batch,repos,ids) {
  for (const repo of batch) {
    check(name(repo.name) && repo.full_name?.toLowerCase() === (owner+"/"+repo.name).toLowerCase() &&
      Number.isSafeInteger(repo.id) && repo.id>0 && !ids.has(repo.id) &&
      !repos.has(repo.name.toLowerCase()) &&
      [repo.fork,repo.archived,repo.disabled,repo.private].every(b=>typeof b==="boolean"),
      "Unexpected or duplicate GitHub repository. Retry discovery.");
    ids.add(repo.id);
    const excluded = ["disabled","archived","fork"].find(key=>repo[key]);
    repos.set(repo.name.toLowerCase(), {name:repo.name, id:repo.id, private:repo.private, excluded});
  }
}

async function inventory(v, get, authenticated) {
  const endpoint = v.org ? "/orgs/"+v.org+"/repos?type=all" :
    authenticated ? "/user/repos?affiliation=owner" : "/users/"+v.user+"/repos?type=owner";
  const repos = new Map(), ids = new Set();
  for (let page=1; page<=11; page++) {
    const {data:batch,next} = await get(endpoint+"&sort=full_name&direction=asc&per_page=100&page="+page);
    check(Array.isArray(batch) && batch.length<=100 && repos.size+batch.length<=1000,
      "Cannot establish inventory within 1,000 visible repositories.");
    addRepositories(v.owner,batch,repos,ids);
    if (!next && batch.length < 100) return repos;
  }
  throw new Stop("Incomplete GitHub inventory.");
}

export function evidence(dir, head, code, runtime, base) {
  for (const file of ["review.json","review.sarif","digest.md"]) {
    const stat = lstatSync(join(dir,file));
    check(stat.isFile() && stat.size>0 && stat.size<=16*1024*1024, "Invalid CI bundle.");
  }
  const r = JSON.parse(readFileSync(join(dir,"review.json"),"utf8"));
  const sarif = JSON.parse(readFileSync(join(dir,"review.sarif"),"utf8"));
  const run = sarif.runs[0];
  check(sarif.version==="2.1.0" && sarif.runs.length===1 && run.properties.scope===(base?"Review":"Nightly") &&
    run.properties.headCommit===head && run.properties.baseCommit===(base??head) &&
    run.properties.verdict===r.verdict && run.properties.behavior===r.behavior &&
    Array.isArray(run.results) && run.results.length===r.findings.length &&
    r.version===1 && r.scope===(base?undefined:"nightly") && r.headCommit===head && r.baseCommit===(base??head) &&
    codes.has(r.verdict) && codes.get(r.verdict)===code &&
    Array.isArray(r.findings) && Array.isArray(r.impact.changed) && (base || r.impact.changed.length>0) &&
    ["unverified","passed","failed"].includes(r.behavior) &&
    (runtime ? r.comparison?.image===runtime.image : r.behavior==="unverified" && !r.comparison),
    "Invalid review.");
  return r;
}

function counts(r, digest) {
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
    digest,
  };
}

function changes(row, output, runtime, result, inventory, reports) {
  const {base,head} = row;
  const failure = error=>({verdict:"incomplete",error});
  if (!base) return failure("no-matching-pin");
  if (inventory.verdict==="incomplete") return failure("inventory");
  if (base===head) return {verdict:"unchanged"};
  if (result.changeError) return failure(result.changeError);
  try {
    const r = evidence(join(output,"changes"),head,result.changeCode,runtime,base);
    check(typeof r.snapshotId==="string" && /^[a-f0-9]{64}$/.test(r.snapshotId) &&
      r.snapshotId===inventory.snapshotId && Number.isSafeInteger(r.existing) && r.existing>=0 &&
      Number.isSafeInteger(r.resolved) && r.resolved>=0, "Inconsistent review.");
    const c = {...counts(r,basename(output)+"/changes/digest.md"),existing:r.existing,resolved:r.resolved};
    if (runtime) {
      const {current,baseline,regressions,fixed} = r.comparison;
      const prior = inventory.comparison.current;
      check(current.snapshotId===r.snapshotId && baseline.snapshotId===r.baselineId &&
        prior.snapshotId===r.snapshotId && current.suiteId===prior.suiteId &&
        isDeepStrictEqual(current.outcomes,prior.outcomes) && isDeepStrictEqual(current.checks,prior.checks) &&
        Array.isArray(regressions) && Array.isArray(fixed), "Inconsistent execution.");
      c.regressions=regressions.length;
      c.fixed=fixed.length;
    }
    reports.delta=r;
    return c;
  } catch {
    return failure("comparison-bundle");
  }
}

async function review(v, repo, root, get, analyze, env, pin, reports, pullHead) {
  const row = {name:repo.name, id:repo.id, verdict:"incomplete", behavior:"unverified"};
  if (v.since || pullHead) {
    row.changes = {verdict:"incomplete",error:"inventory"};
    if (repo.id && pin?.id===repo.id) row.base=pin.head;
  }
  if (!repo.id || repo.excluded) return {...row,error:repo.excluded ?? "not-visible"};
  const repository = v.owner+"/"+repo.name;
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
    if (pullHead) row.head=pullHead;
    else if (v.publicHead) {
      row.head=await v.publicHead(repository.toLowerCase());
      check(typeof row.head==="string" && hex.test(row.head),"Missing public commit.");
    } else {
      const {data:commits} = await get("/repositories/"+repo.id+"/commits?per_page=1");
      check(Array.isArray(commits) && commits.length===1 && typeof commits[0].sha==="string" &&
        hex.test(commits[0].sha), "Missing commit.");
      row.head = commits[0].sha;
    }
    stage = "snapshot";
    const result = await analyze({repository,head:row.head,base:row.base,output,runtime,env});
    if (result.error) return {...row,error:result.error};
    stage = "ci-bundle";
    check(existsSync(output), "Missing review.");
    const inventory = evidence(output,row.head,result.code,runtime);
    reports.full=inventory;
    if (row.changes) row.changes=changes(row,output,runtime,result,inventory,reports);
    return {...row,...counts(inventory,basename(output)+"/digest.md")};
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
  const lines = ["# Alchemi · "+(summary.org??summary.user), "",
    "Visible repositories only. Static review leaves behavior unverified.", ""];
  if (summary.pulls) lines.push(...pullDigest(summary.pulls));
  if (summary.changes) {
    const changed = summary.repositories.filter(r=>r.changes.verdict!=="unchanged");
    lines.push("## Changes since the previous scan","",
      (summary.repositories.length-changed.length)+" unchanged commits · "+
      summary.changes.missing+" previously selected repositories unavailable","");
    if (changed.length) {
      lines.push("| Repository | Base → Head | Verdict | New | Existing | No longer seen | Regressions | Fixed checks |",
        "| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |");
      for (const row of changed) {
        const c = row.changes;
        const label = "`"+row.name+"`";
        lines.push("| "+[c.digest?"["+label+"]("+c.digest+")":label,
          (row.base?.slice(0,12)??"—")+" → "+(row.head?.slice(0,12)??"—"),
          c.verdict+(c.error?" ("+c.error+")":""),c.findings??"—",c.existing??"—",c.resolved??"—",
          c.regressions??"—",c.fixed??"—"].join(" | ")+" |");
      }
      lines.push("");
    }
    lines.push("## Current inventory","");
  }
  lines.push(
    "| Repository | Commit | Verdict | Findings | Blockers | Behavior |",
    "| --- | --- | --- | ---: | ---: | --- |");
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

export async function organization(args,env,request=fetch,analyze=inspect,publicBatch) {
  const v = options(args);
  check((env.ALCHEMI_PAUSED ?? "false")==="false", "Organization reviews are paused.");
  check(env.ALCHEMI_GITHUB_TOKEN === undefined || /^\S+$/.test(env.ALCHEMI_GITHUB_TOKEN),
    "Expected a nonempty GitHub credential or an unset variable for anonymous access.");
  const pins = v.since ? previous(v) : undefined;
  const get = github(request, env.ALCHEMI_GITHUB_TOKEN);
  const known = await inventory(v, get, !!env.ALCHEMI_GITHUB_TOKEN);
  if (publicBatch) {
    check(!v.all && !v.list && !v["pull-repo"].length && !v.contracts && !env.ALCHEMI_GITHUB_TOKEN,
      "Batch discovery requires a named, anonymous static review.");
    v.publicHead=publicBatch.head;
    for (const [key,repo] of known) {
      if (repo.private || publicBatch.ids.get(key)!==repo.id) known.delete(key);
    }
  }
  return collect(v,env,get,analyze,known,pins);
}

// Installation tokens enumerate their own repositories. Never fall back to
// owner discovery, which can include unrelated public repositories.
export async function reviewInstallation(owner,batch,pulls,output,env,request,analyze=inspect) {
  const known=new Map();
  addRepositories(owner,batch,known,new Set());
  const v=options(["--org",owner,"--output",output,...batch.map(r=>"--repo="+r.name)]);
  check(validPullScope(pulls,v.repo),"Outside installation scope.");
  const get=github(request,env.ALCHEMI_GITHUB_TOKEN);
  const inventory=await collect(v,env,get,analyze,known);
  // Keep the checker bundle's exit code independent of open pull requests.
  const result={inventory:inventory.code};
  if (pulls.length) {
    result.pulls=await openPulls(v,env,get,analyze,known,undefined,pulls,output);
    writeFileSync(join(output,"pulls.md"),pullDigest(result.pulls).join("\n"),{flag:"wx",mode:0o600});
  }
  // A later push must not turn a previous inventory into a clean current run.
  const summary=JSON.parse(readFileSync(join(output,"summary.json"),"utf8"));
  for (const row of summary.repositories) {
    if (!row.head) continue;
    const {data}=await get("/repositories/"+row.id+"/commits?per_page=1");
    check(Array.isArray(data) && data.length===1 && data[0].sha===row.head,
      "Default branch moved during installation review.");
  }
  return result;
}

async function collect(v,env,get,analyze,known,pins) {
  const owner = v.org ? {org:v.org} : {user:v.user};
  const visible = [...known.values()];
  if (v.list) return {code:0,text:JSON.stringify({version:1,...owner,visible},null,2)};
  const targets = v.all ? visible.filter(r=>!r.excluded) :
    v.repo.map(input=>known.get(input.toLowerCase()) ?? {name:input});
  check(targets.length>0 && targets.length<=50, "Select between 1 and 50 repositories per run.");
  const root = resolve(v.output);
  mkdirSync(root,{mode:0o700});
  const repositories = [];
  for (const repo of targets) {
    const reports={};
    const row=await review(v,repo,root,get,analyze,env,pins?.get(repo.name.toLowerCase()),reports);
    writeBrief(root,v.owner,row,reports.full,reports.delta);
    repositories.push(row);
  }
  let code = Math.max(...repositories.map(r=>codes.get(r.verdict)));
  const summary = {version:1, ...owner, selection:v.all?"all-visible":"named", visible:visible.length,
    excluded:v.all ? visible.filter(r=>r.excluded) : [], repositories,
    priorities:priorities(repositories), exitCode:code};
  if (pins) {
    const missing = v.all ? pins.size-repositories.filter(r=>r.base).length : 0;
    const exitCode = Math.max(missing?2:0,...repositories.map(r=>
      r.changes.verdict==="unchanged" ? 0 : codes.get(r.changes.verdict)));
    summary.changes={missing,exitCode};
    code = summary.exitCode = Math.max(code,exitCode);
  }
  if (v["pull-repo"].length) {
    summary.pulls=await openPulls(v,env,get,analyze,known,pins,v["pull-repo"],root);
    code=summary.exitCode=Math.max(code,summary.pulls.exitCode);
  }
  const text = markdown(summary);
  const opts = {flag:"wx",mode:0o600};
  writeFileSync(join(root,"digest.md"),text,opts);
  writeFileSync(join(root,"summary.json"),JSON.stringify(summary,null,2)+"\n",opts);
  return {code,text};
}

function openPulls(v,env,get,analyze,known,pins,names,root) {
  return reviewPulls(root,v.owner,names,known,pins,get,async(repo,dir,head,base)=>{
    const reports={};
    const row=await review(v,repo,dir,get,analyze,env,{id:repo.id,head:base},reports,head);
    if (reports.delta) writeBrief(dir,v.owner,row,reports.full,reports.delta);
    return row;
  });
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
