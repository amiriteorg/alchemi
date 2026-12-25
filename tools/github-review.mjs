// Run from a trusted Alchemi installation, never from a pull request checkout.
import {spawnSync} from "node:child_process";
import {isAbsolute, resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";

const script = fileURLToPath(import.meta.url);
const binary = fileURLToPath(new URL("../target/release/alchemi", import.meta.url));
const marker = "<!-- alchemi:pr-review:v1 -->";
const hex = /^[0-9a-f]{40}$/;
const verdicts = new Map([
  ["no-new-findings", [0, "No new findings"]], ["review", [1, "Review needed"]],
  ["blocked", [1, "Changes blocked"]], ["incomplete", [2, "Incomplete evidence"]],
]);

class ReviewError extends Error {}
function requireThat(ok, message) {
  if (!ok) throw new ReviewError(message);
}

function options(args) {
  const string = {type:"string"};
  let v;
  try {
    v = parseArgs({args, options:{
      root:string, repo:string, pr:string, base:string, head:string,
      spec:string, "sandbox-image":string, "docker-socket":string, publish:{type:"boolean"},
    }}).values;
  } catch {
    throw new ReviewError("Expected named review arguments. Check flag names and values.");
  }
  requireThat(v.root && /^[A-Za-z0-9-]+\/[A-Za-z0-9_.-]+$/.test(v.repo) &&
    !/^\.+$/.test(v.repo.split("/")[1]) && /^[1-9]\d{0,14}$/.test(v.pr) &&
    hex.test(v.base) && hex.test(v.head),
    "Expected --root PATH --repo OWNER/REPO --pr NUMBER --base TARGET_SHA --head HEAD_SHA. Use full commit IDs.");
  const flags = [v.spec,v["docker-socket"],v["sandbox-image"]];
  if (flags.some(value=>value!==undefined)) {
    requireThat(flags.every(Boolean) && isAbsolute(v.spec) && isAbsolute(v["docker-socket"]) &&
      /^sha256:[0-9a-f]{64}$/.test(v["sandbox-image"]),
      "Expected an absolute --spec and --docker-socket with a pinned --sandbox-image.");
  }
  return v;
}

function analyze(v, env) {
  const args = ["review",resolve(v.root),"--base",v.base,"--head",v.head,"--merge-base","--format","json"];
  if (v.spec) args.push("--spec",v.spec,"--docker-socket",v["docker-socket"],"--sandbox-image",v["sandbox-image"]);
  // No token, inherited Git overrides, credentials or shell in the child.
  const child = spawnSync(binary,args,{
    env:{PATH:env.PATH}, encoding:"utf8", timeout:v.spec ? 900000 : 60000,
    maxBuffer:16*1024*1024, stdio:["ignore","pipe","pipe"],
  });
  requireThat(!child.error && child.stdout && [0,1,2].includes(child.status),
    "No review available. Check the trusted build, local Git history and optional sandbox with alchemi review.");
  const r = JSON.parse(child.stdout);
  requireThat(r.version===1 && r.headCommit===v.head && r.targetCommit===v.base &&
    hex.test(r.baseCommit) && verdicts.get(r.verdict)?.[0]===child.status &&
    (v.spec ? r.comparison?.image===v["sandbox-image"] : !r.comparison && r.behavior==="unverified"),
    "Unexpected Alchemi output. Check the installed version and inputs.");
  return r;
}

// Bound the summary independently of the size of the full local report.
function code(value) {
  const clean = value.replace(/\p{C}/gu,"�").replace(/[`@\[\]]/g,segment);
  const short = [...clean].slice(0,160).join("");
  return "`"+short+(short===clean?"":"…")+"`";
}
function segment(part) {
  return encodeURIComponent(part).replace(/[!'()*]/g, c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
}
function summary(v, r, growth) {
  const repo = "https://github.com/"+v.repo;
  const commit = id=>"["+id.slice(0,10)+"]("+repo+"/commit/"+id+")";
  const count = (n,label) => "**"+n+"** "+label+(n===1?"":"s");
  const lines = [
    marker, "## Alchemi · "+verdicts.get(r.verdict)[1], "",
    "Merge base "+commit(r.baseCommit)+" → "+commit(v.head)+" · Target "+commit(v.base), "",
    [count(r.impact.changed.length,"changed input"),count(r.findings.length,"new finding"),
      count(r.impact.tests.length,"affected test")].join(" · "), "",
    "**Behavior** · "+r.behavior+(r.comparison?" (isolated checks)":" (static review only)"),
  ];
  if (growth) {
    lines.push("", "**Source growth · "+growth.status+"**", "", growth.detail);
    if (growth.status!=="within") lines[1]="## Alchemi · Source growth "+growth.status+
      " · "+verdicts.get(r.verdict)[1];
  }
  function section(title, items, render=code, limit=8) {
    if (!items.length) return;
    lines.push("", "### "+title, "");
    for (const item of items.slice(0,limit)) lines.push("- "+render(item));
    if (items.length>limit) lines.push("- "+(items.length-limit)+" more in the local report");
  }
  if (growth?.status==="exceeded") {
    section("Growth to review",growth.contributors,item=>{
      const bytes=growth.reachExceeded?item.unreachedBytes:item.sourceBytes;
      const action=growth.reachExceeded
        ? item.lostTestPath?"Check the lost test import path and restore the intended assertions."
          :growth.leads?.some(lead=>lead.file===item.file)
            ?"Check the existing test references below before proposing another case."
            :"Check indirect coverage and add a behavior test for the changed code."
        :"Check for generated or duplicated code and split unrelated changes.";
      return code(item.file)+" · +"+bytes+" bytes · "+action;
    },3);
  }
  if (growth?.leads===null) lines.push("", "Indirect Python test references unavailable.");
  if (growth?.leads?.length) {
    section("Indirect test references · unverified",growth.leads,({file,inspection,embedded})=>{
      const hints=[];
      if (inspection) hints.push("Source inspection at "+code(inspection.test+":"+inspection.parseLine)+
        ". Check behavior separately.");
      if (embedded) hints.push("Embedded import at "+code(embedded.test+":"+embedded.importLine)+
        ". Check assertions in the subprocess called on line "+embedded.callLine+".");
      return code(file)+" · "+hints.join(" ");
    },3);
  }
  const pair=r.comparison;
  if (pair) {
    if (pair.testReplay) {
      lines.push("", "**Original tests** · "+({
        failed:"The same original tests failed twice against the proposed code. Review the changed expectations.",
        passed:"Passed twice against the proposed code.",
        unverified:"Replay inconclusive. Check collection, skips and repeatability before merging.",
      })[pair.testReplay.status]);
      section("Changed test inputs",pair.testReplay.files);
    }
    if (pair.suiteChanged) lines.push("", "Collected test identities changed. Check for lost coverage.");
    for (const [label,run] of [["Base",pair.baseline],["Head",pair.current]]) {
      if (run.skippedTests) lines.push("", label+" skipped "+run.skippedTests+" tests.");
      if (!Object.keys(run.outcomes).length) lines.push("", label+" has no acceptance examples.");
    }
    section("Unverified base checks",Object.entries({...pair.baseline.outcomes,...pair.baseline.checks})
      .filter(([,status])=>status==="unverified").map(([name])=>name));
    section("Regressions",pair.regressions);
    section("Fixed",pair.fixed);
    section("Missing checks",pair.removedChecks);
    section("Other failing or unverified cases",Object.entries(pair.current.outcomes)
      .filter(([name,status])=>status!=="passed" && !pair.regressions.includes(name)),
      ([name,status])=>code(name)+" · "+status);
    section("Project checks",Object.entries(pair.current.checks),([name,status])=>code(name)+" · "+status);
  }
  section("Incomplete syntax analysis",r.unparsed);
  section("Not reviewed",r.excluded??[],({path,files,changed})=>code(path)+" · supported files: "+files+
    (changed===undefined?"":", changed: "+changed));
  section("New findings",r.findings,f=>{
    const removed=f.rule.startsWith("change.removed-");
    const sha=removed?r.baseCommit:v.head;
    const url=repo+"/blob/"+sha+"/"+f.file.split("/").map(segment).join("/")+"#L"+f.line;
    const label=code(f.file+":"+f.line);
    const ref=url.length<=600?"["+label+"]("+url+")":label;
    return "**"+f.priority+"** · "+(removed?"Base ":"")+ref+" · "+code(f.rule)+"  \n  "+f.title+". "+f.action;
  },10);
  section("Affected tests",r.impact.tests);
  lines.push("", "Import paths estimate test reachability. Only executed checks provide behavioral evidence.");
  return lines.join("\n");
}

function client(request,token) {
  return async (path,method="GET",body)=>{
    const response=await request("https://api.github.com"+path,{
      method,redirect:"error",signal:AbortSignal.timeout(20000),
      headers:{Authorization:"Bearer "+token,Accept:"application/vnd.github+json",
        "User-Agent":"alchemi-review","Content-Type":"application/json"},
      body:body===undefined?undefined:JSON.stringify({body}),
    });
    requireThat(response.ok,"GitHub request failed (HTTP "+response.status+").");
    const chunks=[];
    let size=0;
    for await (const chunk of response.body) {
      size+=chunk.length;
      requireThat(size<=12*1024*1024,"GitHub response exceeded the size limit.");
      chunks.push(chunk);
    }
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  };
}

async function current(api,v) {
  const pull=await api("/repos/"+v.repo+"/pulls/"+v.pr);
  requireThat(pull.state==="open" && String(pull.number)===v.pr &&
    pull.base?.repo?.full_name?.toLowerCase()===v.repo.toLowerCase() &&
    pull.head?.sha===v.head && pull.base?.sha===v.base,
    "Pull request changed or closed. Recheck both commits.");
}

async function previous(api,v,me) {
  const repo="/repos/"+v.repo;
  const list=repo+"/issues/"+v.pr+"/comments";
  requireThat(Number.isSafeInteger(me.id) && me.id>0,"Expected a dedicated GitHub user token.");
  let own;
  for(let page=1; ; page++) {
    requireThat(page<=10,"Too many comments to identify the previous review.");
    const comments=await api(list+"?per_page=100&page="+page);
    requireThat(Array.isArray(comments),"Invalid GitHub comments.");
    for(const c of comments) {
      if(c.user?.id!==me.id || !c.body?.replaceAll("\r\n","\n").startsWith(marker+"\n")) continue;
      requireThat(!own && Number.isSafeInteger(c.id) && c.id>0,"Multiple or invalid Alchemi comments.");
      own=c;
    }
    if(comments.length<100) break;
  }
  await current(api,v);
  return own;
}

async function publish(api,v,body,me,own) {
  const repo="/repos/"+v.repo;
  const list=repo+"/issues/"+v.pr+"/comments";
  requireThat(body.length<=60000,"Review summary exceeds publication limit.");
  if(own?.body.replaceAll("\r\n","\n")===body) return;
  const saved=own ? await api(repo+"/issues/comments/"+own.id,"PATCH",body)
                  : await api(list,"POST",body);
  requireThat(saved.user?.id===me.id && saved.body?.replaceAll("\r\n","\n")===body && (!own || saved.id===own.id),
    "GitHub did not confirm the expected comment.");
  // GitHub comment writes have no commit precondition. Do not silently report
  // success if a new push raced the write.
  await current(api,v);
}

// The Actions installation token has no authenticated user endpoint.
// Only edit the GitHub Actions bot's marked comment on the exact PR.
export async function actionPublisher(args,token,maxRuns,request=fetch) {
  const v=options(args);
  requireThat(token && Number.isInteger(maxRuns) && maxRuns>=1 && maxRuns<=100,
    "Missing Actions token or invalid publication budget.");
  const api=client(request,token);
  await current(api,v);
  const me=await api("/users/github-actions%5Bbot%5D");
  requireThat(me.login==="github-actions[bot]" && me.type==="Bot","Unexpected Actions bot identity.");
  const own=await previous(api,v,me);
  const count=/\n<!-- alchemi:ci:runs=(\d+) -->$/.exec(own?.body??"");
  requireThat(!own || count,"Unrecognized Actions review counter.");
  const runs=Number(count?.[1]??0);
  requireThat(runs<maxRuns,"PR publication budget reached.");
  return async (report,growth)=>{
    requireThat(report.headCommit===v.head && report.targetCommit===v.base,
      "Cannot publish a different review.");
    const latest=await previous(api,v,me);
    requireThat(latest?.id===own?.id && latest?.body===own?.body,"Concurrent review detected.");
    const body=summary(v,report,growth);
    const tracked=n=>body+"\n<!-- alchemi:ci:runs="+n+" -->";
    if(own?.body.replaceAll("\r\n","\n")===tracked(runs)) return;
    await publish(api,v,tracked(runs+1),me,own);
  };
}

export async function review(args,env,request=fetch) {
  const v=options(args);
  let api;
  if(v.publish) {
    requireThat(env.ALCHEMI_GITHUB_TOKEN,"Set ALCHEMI_GITHUB_TOKEN for publication.");
    api=client(request,env.ALCHEMI_GITHUB_TOKEN);
    await current(api,v);
  }
  const report=analyze(v,env);
  const body=summary(v,report);
  if(api) {
    const me=await api("/user");
    await publish(api,v,body,me,await previous(api,v,me));
  }
  return {body,code:verdicts.get(report.verdict)[0]};
}

if (process.argv[1] && resolve(process.argv[1])===script) {
  try {
    const {body,code}=await review(process.argv.slice(2),process.env);
    process.stdout.write(body+"\n");
    process.exitCode=code;
  } catch(error) {
    console.error(error instanceof ReviewError ? error.message : "Review failed. Check arguments, local inputs and GitHub access.");
    process.exitCode=2;
  }
}
