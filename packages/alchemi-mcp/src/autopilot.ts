// Read one static worker brief. Never enumerate the owner's reports or fetch Git objects.
import {spawnSync} from "node:child_process";
import {homedir} from "node:os";
import {join} from "node:path";
import {projectName,readBrief,type Brief} from "./inbox.js";

function git(root:string,...args:string[]) {
  const result=spawnSync("git",args,{cwd:root,encoding:"utf8",stdio:["ignore","pipe","ignore"],
    timeout:10000,maxBuffer:8192,env:{PATH:process.env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",
      GIT_CONFIG_NOSYSTEM:"1",GIT_TERMINAL_PROMPT:"0",GIT_NO_LAZY_FETCH:"1",GIT_NO_REPLACE_OBJECTS:"1"}});
  if (result.status!==0) throw Error("Missing local project history");
  return result.stdout;
}

function origin(root:string) {
  const urls=git(root,"config","--local","--no-includes","-z","--get-all","remote.origin.url");
  const match=/^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([a-z0-9-]+\/[a-z0-9_.-]+?)(?:\.git)?\/?\0$/i.exec(urls);
  return projectName.parse(match?.[1]?.toLowerCase());
}

const number="[1-9][0-9]{0,15}";
const sha="(?!0{40}$)[a-f0-9]{40}";
export const validScope=new RegExp("^pr:"+number+":"+number+":"+number+"(?::"+sha+")?$|^branch$");

function scopeOf(b:Brief,target?:string) {
  const p=b.pull;
  if (target!==undefined && target!==p?.target) throw Error("Target differs");
  return p?["pr",p.number,p.id,p.repositoryId,...(target?[target]:[])].join(":"):"branch";
}

// Inventory-only, unchanged and compared reports have different count fields.
function validComparison({base,head,comparison,newFindings,tasks}:Brief) {
  switch (comparison) {
    case undefined: return base===null && newFindings===undefined;
    case "unchanged": return base===head && newFindings===undefined;
    case "incomplete": return false;
  }
  if (!base || base===head || newFindings===undefined) return false;
  if (newFindings===0) return comparison==="no-new-findings";
  const delta=tasks.filter(t=>t.scope==="new");
  const hasBlocker=delta.some(t=>t.priority==="blocker");
  // A bounded task list can omit a blocker only when there are unseen findings.
  if (comparison==="blocked") return hasBlocker || delta.length<newFindings;
  return comparison==="review" && !hasBlocker;
}

function checked(root:string,file:string,repo:string) {
  const b=readBrief(root,file,repo,undefined,"pretty");
  const age=Date.now()-Date.parse(b.generatedAt);
  const review=b.blockers?"blocked":b.findings?"review":"no-new-findings";
  if (age>7200000 || age< -60000 || b.behavior!=="unverified" || b.verdict!==review ||
      b.checkoutChecked!==undefined || b.warnings!==undefined || b.fixed!==undefined || b.regressions!==undefined ||
      b.tasks.filter(t=>t.scope==="inventory" && t.priority==="review").length>b.findings-b.blockers ||
      !validComparison(b))
    throw Error("Expected a complete current static review");
  // Permit new local commits on top of the reviewed tip, never unrelated histories.
  const head=git(root,"rev-parse","--verify","HEAD^{commit}").trim();
  if (head!==b.head) git(root,"merge-base","--is-ancestor",b.head,head);
  return {brief:b,head};
}

export function readAutopilot(root:string,file:string,repo:string,scope:string) {
  if (origin(root)!==repo) throw Error("Origin changed");
  const {brief}=checked(root,file,repo);
  if (scopeOf(brief,scope.split(":")[4])!==scope) throw Error("Review scope changed");
  return brief;
}

export function autopilotConnection(root:string,directory?:string,pr?:string,target?:string) {
  const repository=origin(root);
  const [owner,name]=repository.split("/");
  if (!owner || !name || (pr!==undefined && (!new RegExp("^"+number+"$").test(pr) || !Number.isSafeInteger(Number(pr)))))
    throw Error("Invalid project or PR number");
  const dir=directory??join(homedir(),".local/share/alchemi",owner,"latest");
  const file=pr?join(dir,"pulls/inbox",name,"pr-"+pr+".json"):join(dir,"agents",name+".json");
  const {brief,head}=checked(root,file,repository);
  if (brief.pull?.number.toString()!==pr) throw Error("Different review");
  return {file,repository,scope:scopeOf(brief,target),brief,head};
}
