// Shared options, controls and in-process proof checks for trusted fix jobs.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {lstatSync, realpathSync, writeFileSync} from "node:fs";
import {isAbsolute, join, relative, resolve, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";

const binary = fileURLToPath(new URL("../target/release/alchemi", import.meta.url));
const sha = /^[a-f0-9]{40}$/;
const digest = /^[a-f0-9]{64}$/;
class FixError extends Error {}
function check(ok, message) {
  if (!ok) throw new FixError(message);
}
function options(args,script,selfHosted=false) {
  const string = {type:"string"};
  const v = parseArgs({args, options:{
    root:string, head:string, spec:string, finding:string, patch:string,
    "sandbox-image":string, "docker-socket":string, "max-attempts":string,
    mode:string, state:string, repo:string, pr:string, base:string,
    ...(selfHosted?{forge:string,server:string,"bot-id":string}:{}),
  }}).values;
  v.mode ??= "suggest";
  v.limit = v["max-attempts"] ?? "1";
  check(["suggest","branch-commit","stacked-pr"].includes(v.mode) &&
    v.root && v.finding && sha.test(v.head) && isAbsolute(v.spec) &&
    (v.patch === undefined || isAbsolute(v.patch)) &&
    isAbsolute(v["docker-socket"]) && /^sha256:[a-f0-9]{64}$/.test(v["sandbox-image"]) &&
    /^[1-3]$/.test(v.limit), "Invalid fix mode, pinned inputs or attempt limit.");
  if (v.mode === "suggest") return v;
  check((selfHosted || (/^[A-Za-z0-9-]+\/[A-Za-z0-9_.-]+$/.test(v.repo) && !/^\.+$/.test(v.repo.split("/")[1]))) &&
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

function prove(v,env,format="publication") {
  const suggest = v.mode==="suggest";
  const args = ["fix",resolve(v.root),"--head",v.head,"--spec",v.spec,"--finding",v.finding,
    "--max-attempts",v.limit,"--sandbox-image",v["sandbox-image"],"--docker-socket",v["docker-socket"],
    "--format",suggest?"patch":format];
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

function description(v,proof) {
  return [
    "Repair for "+(v.forge==="gitlab"?"!":"#")+v.pr+" at "+v.head+".","",
    "The original acceptance check failed. The candidate passed two isolated audits with the same test collection.",
    "Review the diff and run your normal CI before merging.","",
    "Original snapshot "+proof.baseline, "Candidate snapshot "+proof.snapshot, "Diff "+proof.diff,
  ].join("\n");
}

export {check, control, description, FixError, options, prove, sha};
