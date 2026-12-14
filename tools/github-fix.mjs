// Trusted operator entry point. Never run this script from the reviewed checkout.
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {check, control, description, FixError, options, prove, sha} from "./fix-proof.mjs";

const script = fileURLToPath(import.meta.url);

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
  const v = options(args,script);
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
    const body = description(v,proof);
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
