// Trusted operator entry point. Never run this script from the reviewed checkout.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {lstatSync, realpathSync, writeFileSync} from "node:fs";
import {isAbsolute, join, relative, resolve, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";

const script = fileURLToPath(import.meta.url);
const binary = fileURLToPath(new URL("../target/release/alchemi", import.meta.url));
const sha = /^[a-f0-9]{40}$/;
const digest = /^[a-f0-9]{64}$/;
class FixError extends Error {}
function check(ok, message) {
  if (!ok) throw new FixError(message);
}
function options(args) {
  const string = {type:"string"};
  const v = parseArgs({args, options:{
    root:string, head:string, spec:string, finding:string, patch:string,
    "sandbox-image":string, "docker-socket":string, "max-attempts":string,
    mode:string, state:string, repo:string, pr:string, base:string,
  }}).values;
  v.mode ??= "suggest";
  v.limit = v["max-attempts"] ?? "1";
  check(["suggest","branch-commit","stacked-pr"].includes(v.mode) &&
    v.root && v.finding && sha.test(v.head) && isAbsolute(v.spec) &&
    (v.patch === undefined || isAbsolute(v.patch)) &&
    isAbsolute(v["docker-socket"]) && /^sha256:[a-f0-9]{64}$/.test(v["sandbox-image"]) &&
    /^[1-3]$/.test(v.limit), "Invalid fix mode, pinned inputs or attempt limit.");
  if (v.mode === "suggest") return v;
  check(/^[A-Za-z0-9-]+\/[A-Za-z0-9_.-]+$/.test(v.repo) && !/^\.+$/.test(v.repo.split("/")[1]) &&
    /^[1-9]\d{0,14}$/.test(v.pr) && sha.test(v.base) && v.head !== v.base && isAbsolute(v.state),
    "Publishing requires --repo OWNER/REPO --pr NUMBER --base SHA --state ABSOLUTE_DIR.");
  v.root = realpathSync(v.root);
  check(lstatSync(v.state).isDirectory(), "Expected an operator directory.");
  v.state = realpathSync(v.state);
  const external = path => {
    const rel = relative(v.root,realpathSync(path));
    return rel===".." || rel.startsWith(".."+sep) || isAbsolute(rel);
  };
  check([v.state,v.spec,script,binary,...(v.patch?[v.patch]:[])].every(external),
    "Keep the installation, state, contract and submitted patch outside the checkout.");
  return v;
}

// Exclusive reservations survive process crashes. Both successful and unsuccessful
// proof attempts consume the same three-slot PR allowance, including across pushes.
function control(v) {
  const digest = s => createHash("sha256").update(s.toLowerCase()).digest("hex");
  const org = digest(v.repo.split("/")[0]);
  const repo = digest(v.repo);
  const original = lstatSync(v.state,{bigint:true});
  const prefix = repo+"-"+v.pr;
  const deadline = Date.now()+30*60*1000;
  const active = () => {
    const dir = lstatSync(v.state,{bigint:true});
    check(Date.now()<deadline && realpathSync(v.state)===v.state &&
      dir.dev===original.dev && dir.ino===original.ino &&
      ["PAUSED","org-"+org+".paused",repo+".paused",prefix+".paused"].every(name =>
        !lstatSync(join(v.state,name),{throwIfNoEntry:false})), "Fix delivery paused or expired.");
  };
  function reserve() {
    active();
    let remaining = Number(v.limit);
    for (let i=1;i<=3;i++) {
      try {
        writeFileSync(join(v.state,prefix+"-"+i+".json"), JSON.stringify({
          version:1, head:v.head, mode:v.mode, attempt:i,
        })+"\n",{flag:"wx",mode:0o600});
      } catch (e) {
        if (e.code==="EEXIST") continue;
        throw e;
      }
      if (--remaining===0) return;
    }
    throw new FixError("Fix attempt budget exhausted for this PR.");
  }
  return {active,reserve};
}

function prove(v,env) {
  const suggest = v.mode==="suggest";
  const args = ["fix",resolve(v.root),"--head",v.head,"--spec",v.spec,"--finding",v.finding,
    "--max-attempts",v.limit,"--sandbox-image",v["sandbox-image"],"--docker-socket",v["docker-socket"],
    "--format",suggest?"patch":"publication"];
  if (v.patch) args.push("--patch",v.patch);
  const child = spawnSync(binary,args,{env:{PATH:env.PATH},encoding:"utf8",
    timeout:900000,maxBuffer:32*1024*1024,stdio:["ignore","pipe","pipe"]});
  check(!child.error && [0,1].includes(child.status),
    "Incomplete repair proof. Check the trusted CLI, contract and runner.");
  if (child.status===1) return {code:1,body:""};
  check(child.stdout, "No verified repair returned.");
  if (suggest) return {code:0,body:child.stdout};
  const {version,head,report:r,publication:p} = JSON.parse(child.stdout);
  const a = r.attempts.at(-1);
  const b = r.baseline;
  const clean = run => run.verdict==="passed" && run.blockers===0 &&
    run.skippedTests===0 && run.suiteId===b.suiteId &&
    run.snapshotId===a.candidate.snapshotId &&
    ["outcomes","checks"].every(k=>Object.keys(b[k]).length>0 &&
      Object.keys(run[k]).length===Object.keys(b[k]).length &&
      Object.keys(b[k]).every(key=>run[k][key]==="passed"));
  check(version===1 && head===v.head && r.version===1 && r.verified && r.verdict==="verified" &&
    r.image===v["sandbox-image"] && r.attempts.length<=Number(v.limit) &&
    b.verdict==="failed" && b.outcomes[v.finding]==="failed" && digest.test(b.suiteId) &&
    b.skippedTests===0 && digest.test(b.snapshotId) && b.snapshotId!==a.candidate.snapshotId &&
    digest.test(a.candidate.snapshotId) && digest.test(a.diffId) && a.resolved.includes(v.finding) &&
    !a.newIssues.length && !a.regressions.length && clean(a.candidate) && clean(a.confirmation) &&
    sha.test(p.baseTree) && sha.test(p.expectedTree) && p.baseTree!==p.expectedTree &&
    p.tree.length>0 && p.tree.length<=4 && p.tree.length===a.files.length &&
    p.tree.every(e=>a.files.includes(e.path) && e.type==="blob" &&
      ["100644","100755"].includes(e.mode) && typeof e.content==="string"),
    "Unexpected or incomplete publication proof.");
  return {tree:p, diff:a.diffId, snapshot:a.candidate.snapshotId, baseline:b.snapshotId};
}

// There is no generic write path. These four creates are the entire write surface.
const creates = new Set(["/git/trees","/git/commits","/git/refs","/pulls"]);
function api(v,token,request,active) {
  return async (path,body) => {
    active();
    const write = body!==undefined;
    check(!write || creates.has(path), "Unsupported operation.");
    const response = await request("https://api.github.com/repos/"+v.repo+path,{
      method:write?"POST":"GET", redirect:"error", signal:AbortSignal.timeout(20000),
      headers:{Authorization:"Bearer "+token,Accept:"application/vnd.github+json",
        "Content-Type":"application/json","User-Agent":"alchemi-fix"},
      body:write?JSON.stringify(body):undefined,
    });
    check(response.status===(write?201:200), "GitHub refused a fix operation. Inspect the PR and fix branch before retrying.");
    return response.json();
  };
}

export async function fix(args,env,request=fetch) {
  const v = options(args);
  if (v.mode==="suggest") return prove(v,env);
  check(env.ALCHEMI_FIX_TOKEN, "Missing scoped fix token.");
  const {active,reserve} = control(v);
  const send = api(v,env.ALCHEMI_FIX_TOKEN,request,active);
  const branch = "alchemi/fix-"+v.pr+"-"+v.head;
  const ref = "refs/heads/"+branch;
  const repo = part => part.repo?.full_name===v.repo;
  async function current(previous) {
    const pr = await send("/pulls/"+v.pr);
    const name = pr.head.ref;
    check(pr.state==="open" && String(pr.number)===v.pr && repo(pr.head) && repo(pr.base) &&
      pr.head.sha===v.head && pr.base.sha===v.base && name && name!==pr.base.ref &&
      !name.toLowerCase().startsWith("alchemi/") && (!previous || name===previous),
      "Expected an open same-repository PR at the pinned revisions.");
    return name;
  }
  const parent = await current();
  const original = await send("/git/commits/"+v.head);
  check(original.sha===v.head && !original.message.includes("Alchemi-Fix:"),
    "Cannot process a previous Alchemi fix.");
  reserve();
  const proof = prove(v,env);
  if (proof.code===1) return proof;
  check(original.tree.sha===proof.tree.baseTree, "PR tree differs from local proof.");
  await current(parent);
  const tree = await send("/git/trees",{base_tree:proof.tree.baseTree,tree:proof.tree.tree});
  check(tree.sha===proof.tree.expectedTree, "Published tree differs from verified tree.");
  const title = "Verified repair for #"+v.pr;
  const message = title+"\n\nAlchemi-Fix: "+proof.diff;
  const commit = await send("/git/commits",{tree:tree.sha,parents:[v.head],message});
  check(sha.test(commit.sha) && commit.tree.sha===tree.sha &&
    commit.parents.length===1 && commit.parents[0].sha===v.head && commit.message.trim()===message,
    "Unexpected fix commit.");
  await current(parent);
  const checkRef = r => check(r.ref===ref && r.object.type==="commit" && r.object.sha===commit.sha,
    "Unexpected fix branch. Inspect the repository.");
  checkRef(await send("/git/refs",{ref,sha:commit.sha}));
  const url = "https://github.com/"+v.repo;
  const result = {mode:v.mode,branch,commit:commit.sha,diffId:proof.diff,
    url:url+"/commit/"+commit.sha};
  const fresh = async () => {
    await current(parent);
    checkRef(await send("/git/ref/heads/"+branch));
  };
  await fresh();
  if (v.mode==="stacked-pr") {
    const body = [
      "Repair for #"+v.pr+" at "+v.head+".","",
      "The original acceptance check failed. The candidate passed two isolated audits with the same test collection.",
      "Review the diff and run your normal CI before merging.","",
      "Original snapshot "+proof.baseline, "Candidate snapshot "+proof.snapshot, "Diff "+proof.diff,
    ].join("\n");
    const pr = await send("/pulls",{title,body,head:branch,base:parent,maintainer_can_modify:false});
    check(pr.state==="open" && Number.isSafeInteger(pr.number) && pr.number>0 &&
      repo(pr.base) && repo(pr.head) && pr.base.ref===parent && pr.base.sha===v.head &&
      pr.head.ref===branch && pr.head.sha===commit.sha, "Unexpected stacked PR. Inspect the repository.");
    await fresh();
    result.url=url+"/pull/"+pr.number;
  }
  return {code:0,body:JSON.stringify(result)+"\n"};
}

if (process.argv[1] && resolve(process.argv[1])===script) {
  try {
    const {body,code} = await fix(process.argv.slice(2),process.env);
    process.stdout.write(body);
    process.exitCode=code;
  } catch (e) {
    console.error(e instanceof FixError?e.message:"Fix delivery failed. Check trusted inputs and remote state.");
    process.exitCode=2;
  }
}
