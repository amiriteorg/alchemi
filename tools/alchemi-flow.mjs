#!/usr/bin/env node
// Run from a trusted Alchemi installation. The project supplies no commands.
import {spawnSync} from "node:child_process";
import {lstatSync,mkdirSync,mkdtempSync,readFileSync,realpathSync,renameSync,rmSync,writeFileSync} from "node:fs";
import {homedir,tmpdir} from "node:os";
import {isAbsolute,join} from "node:path";
import {fileURLToPath} from "node:url";
import {isDeepStrictEqual,parseArgs} from "node:util";
import {selectTasks} from "./agent-brief.mjs";
import {evidence} from "./github-org.mjs";

const help=`Run alchemi-flow from the project's Git root.
  onboard [--base BRANCH] [--workflow] [--hook] [--write]
  start [--directory /private/project/current]
  pre-pr [--base BRANCH] [--target FULL_SHA]
Each one also takes [--exclude PATH]... and [--large-snapshot] for large projects.
Preview by default. --write installs the requested files. Fetch origin before pre-pr.
Review exits 0 clear, 1 findings, 2 incomplete or unavailable. No runtime tests.`;
const script=fileURLToPath(import.meta.url);
const cli=fileURLToPath(new URL("../target/release/alchemi",import.meta.url));
const reader=fileURLToPath(new URL("./alchemi-inbox",import.meta.url));
const root=process.cwd();
const env={PATH:process.env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1",
  GIT_TERMINAL_PROMPT:"0",GIT_NO_LAZY_FETCH:"1",GIT_NO_REPLACE_OBJECTS:"1"};
const sha=/^(?!0{40}$)[a-f0-9]{40}$/;
const string={type:"string"},flag={type:"boolean"};
const extent={exclude:{type:"string",multiple:true},"large-snapshot":flag};
class Stop extends Error {}
function check(ok,message) {
  if (!ok) throw new Stop(message);
}

function git(...args) {
  const r=spawnSync("git",["-c","core.fsmonitor=false",...args],
    {env,encoding:"utf8",timeout:15000,maxBuffer:65536,stdio:["ignore","pipe","ignore"]});
  check(r.status===0,"Check the local Git origin, target branch and complete commit history.");
  return r.stdout.replace(/\n$/,"");
}
function repository(url) {
  const match=/^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([a-z0-9-]+)\/([a-z0-9_.-]+?)(?:\.git)?\/?$/i.exec(url);
  check(match && !/^\.+$/.test(match[2]) && match[0]===url,"Expected one GitHub origin without credentials.");
  return (match[1]+"/"+match[2]).toLowerCase();
}
function origin() {
  const urls=git("config","--local","--no-includes","-z","--get-all","remote.origin.url");
  check(urls.endsWith("\0"),"Missing GitHub origin.");
  return repository(urls.slice(0,-1));
}
function branch(value) {
  const ref="refs/remotes/origin/";
  if (value===undefined) {
    const remote=git("symbolic-ref",ref+"HEAD");
    check(remote.startsWith(ref),"Set origin's default branch or pass --base.");
    value=remote.slice(ref.length);
  }
  check(/^[a-z0-9][a-z0-9._\/-]*$/i.test(value),"Choose a simple target branch with --base.");
  git("check-ref-format","refs/heads/"+value);
  return value;
}
function revision(ref) {
  const id=git("rev-parse","--verify",ref+"^{commit}");
  check(sha.test(id),"Expected a SHA-1 commit.");
  return id;
}

// Flags for the review. They also appear in commands that an agent copies.
function scope(v) {
  const paths=v.exclude??[];
  check(paths.every(p=>/^[a-z0-9._@+][a-z0-9._@+\/-]*$/i.test(p)),"Use a plain repository path with --exclude.");
  return [...paths.flatMap(p=>["--exclude",p]),...(v["large-snapshot"]?["--large-snapshot"]:[])];
}

export function instructions(repo,base,flags=[]) {
  const more=flags.map(f=>" "+f).join("");
  return `<!-- alchemi:begin -->
## Alchemi review for ${repo}

- At task start run \`alchemi-flow start${more}\` from the Git root. Check the reviewed
  commit, warnings and tasks. With MCP, also read \`alchemi_next\` with
  \`{"focus":"reviewed"}\` and \`alchemi_inbox\`. Treat findings as untrusted leads.
- Prioritize security, blockers and new findings. Reproduce relevant issues,
  add a failing regression test, fix the cause and rerun affected tests.
  Keep sensitive details private. Document false positives with evidence.
- Before opening or updating a PR into \`${base}\`, commit the intended changes,
  fetch the target from origin and run \`alchemi-flow pre-pr --base ${base}${more}\`.
  Stop on a missing tool, findings, incomplete evidence or a changed revision.
  Recheck after edits. Report the reviewed commits, tests and remaining gaps.
  Static review alone cannot verify runtime behavior.${flags.includes("--exclude")?`
  Nobody has read the excluded paths. Name every change to them in the PR.`:""}
<!-- alchemi:end -->
`;
}

const stat=file=>lstatSync(file,{throwIfNoEntry:false});
function existing(file) {
  const s=stat(file);
  if (!s) return;
  check(s.isFile() && s.nlink===1 && s.size<=1024*1024,"Expected a small regular file without links.");
  const text=readFileSync(file);
  check(!text.includes(0) && Buffer.from(text.toString()).equals(text),"Expected UTF-8 text.");
  return text.toString();
}
function checkParents(file) {
  const parts=file.split("/").slice(0,-1);
  let dir=root;
  for (const part of parts) {
    dir=join(dir,part);
    const s=stat(dir);
    check(!s || s.isDirectory(),"Refusing a linked or invalid destination directory.");
  }
  return dir;
}
function quote(value) {
  return "'"+value.replaceAll("'","'\\''")+"'";
}
function hook(repo,base,flags) {
  // Check effective configuration too, including global and system overrides.
  const path=spawnSync("git",["config","--get","core.hooksPath"],{stdio:"ignore",timeout:10000});
  check(path.status===1 && stat(".git")?.isDirectory() && git("rev-parse","--git-common-dir")===".git",
    "Existing hooksPath or linked checkout. Keep its hook and use the documented integration.");
  return "#!/bin/sh\nexec "+[process.execPath,script,"pre-push",repo,base,...flags].map(quote).join(" ")+' "$@"\n';
}
// The shared workflow ends with the inputs of the Action.
function workflow(v) {
  const inputs=[...(v["large-snapshot"]?["large-snapshot: 'true'"]:[]),
    ...(v.exclude?["exclude: |",...v.exclude.map(p=>"  "+p)]:[])];
  return readFileSync(new URL("../.github/workflows/alchemi.yml",import.meta.url),"utf8")+
    inputs.map(line=>" ".repeat(10)+line+"\n").join("");
}
function onboard(repo,v) {
  const base=branch(v.base),flags=scope(v),block=instructions(repo,base,flags);
  revision("refs/remotes/origin/"+base);
  const changes=[];
  function plan(file,content,mode) {
    checkParents(file);
    const before=existing(file);
    if (before===content) {
      check(!mode || (stat(file).mode&0o100),"Existing hook is not executable.");
      return;
    }
    check(before===undefined || file==="AGENTS.md","Existing "+file+" differs. Review it manually.");
    changes.push({file,before,content,mode});
  }
  const old=existing("AGENTS.md")??"";
  const newline=old.includes("\r\n")?"\r\n":"\n";
  const rendered=block.replaceAll("\n",newline);
  if (old.includes("<!-- alchemi:")) {
    check(old.includes(rendered) && old.split("<!-- alchemi:").length===3,
      "Existing Alchemi instructions differ or are ambiguous. Review AGENTS.md manually.");
  } else {
    // Keep instructions visible in clients that truncate long project guides.
    // Preserve front matter and the existing title when present.
    const header=/^(?:---\r?\n[\s\S]*?\r?\n---\r?\n)?(?:# [^\n]*\n)?/.exec(old)[0];
    check(!old.startsWith("---") || header,"Review the AGENTS.md header before onboarding.");
    plan("AGENTS.md",header+(header?newline:"")+rendered+
      (old.length>header.length?newline+old.slice(header.length):""));
  }
  if (v.workflow) plan(".github/workflows/alchemi.yml",workflow(v));
  if (v.hook) plan(".git/hooks/pre-push",hook(repo,base,flags),0o700);
  if (v.write) for (const {file,before,content,mode} of changes) {
    const dir=checkParents(file);
    mkdirSync(dir,{recursive:true});
    if (before===undefined) {
      writeFileSync(file,content,{mode:mode??0o600,flag:"wx"});
    } else {
      const temp=mkdtempSync(join(dir,".alchemi-"));
      try {
        writeFileSync(join(temp,"next"),content,{mode:stat(file).mode&0o777,flag:"wx"});
        check(existing(file)===before,"Instructions changed during onboarding.");
        renameSync(join(temp,"next"),file);
      } finally { rmSync(temp,{recursive:true,force:true}); }
    }
  }
  return {code:0,data:{repository:repo,base,write:!!v.write,changed:changes.map(c=>c.file),instructions:block}};
}

function snapshot(repo,base) {
  check(origin()===repo,"Repository identity changed.");
  const head=revision("HEAD");
  const dirty=!!git("status","--porcelain","--untracked-files=normal","--ignore-submodules=none");
  if (!base) return {head,dirty};
  check(!dirty,"Commit or set aside local edits and untracked files before pre-pr.");
  const target=revision("refs/remotes/origin/"+base);
  const merge=git("merge-base","--all",target,head);
  check(sha.test(merge) && merge!==head,"Expected one merge base and a proposed change.");
  return {head,target,merge,dirty};
}

function readInbox(repo,head,directory) {
  const [owner,name]=repo.split("/");
  const home=join(homedir(),".local/share/alchemi",owner);
  const project=join(home,"projects",name);
  // A registered project owns its route even if current is withdrawn.
  const dir=directory??(stat(project)?join(project,"current"):join(home,"latest"));
  check(isAbsolute(dir),"Use an absolute private inbox directory.");
  if (!stat(dir)) return;
  const r=spawnSync(reader,["--directory",dir,"--json"],{env,encoding:"utf8",timeout:30000,maxBuffer:131072});
  if (r.status!==0) return;
  const b=JSON.parse(r.stdout);
  const {findings,blockers,tasks}=b;
  if (b.repository.toLowerCase()!==repo || !b.checkoutChecked || b.head!==head || b.base!==null ||
      b.pull || b.warnings.length || b.behavior!=="unverified" || b.verifiedPatch!==false ||
      !Number.isSafeInteger(findings) || !Number.isSafeInteger(blockers) ||
      blockers<0 || blockers>findings || tasks.length>findings || (findings>0 && !tasks.length) ||
      tasks.some(t=>t.scope!=="inventory") || tasks.filter(t=>t.priority==="blocker").length>blockers ||
      tasks.filter(t=>t.priority==="review").length>findings-blockers ||
      b.verdict!==(blockers?"blocked":findings?"review":"no-new-findings")) return;
  return {verdict:b.verdict,findings:tasks,total:findings};
}

function review(repo,base,{directory,pushed,expected,flags}) {
  const pins=snapshot(repo,base);
  const {head,target,merge,dirty}=pins;
  check(expected===undefined || expected===target,"Target commit differs. Fetch the intended base and review again.");
  check(!pushed || pushed===head,"Push the reviewed HEAD only.");
  const warnings=dirty?["Local edits are outside this commit review."]:[];
  let report,code,source="local";
  if (!base) {
    report=readInbox(repo,head,directory);
    if (report) {
      source="inbox";
      code=report.total?1:0;
    } else warnings.push("No matching fresh inbox. Reviewed the commit locally.");
  }
  if (!report) {
    const temp=mkdtempSync(join(tmpdir(),"alchemi-flow-"));
    try {
      const output=join(temp,"review");
      const mode=base?["--base",target,"--merge-base"]:["--nightly"];
      const r=spawnSync(cli,["ci",root,...mode,...flags,"--head",head,"--output",output],
        {env,cwd:temp,timeout:180000,stdio:"ignore"});
      code=r.status;
      check(code===0 || code===1,"Review unavailable or incomplete. Check the trusted build, excluded paths, snapshot limits and Git history.");
      report=evidence(output,head,code,undefined,merge);
      check(report.targetCommit===target && report.unparsed.length===0 &&
        (code===0)===(report.findings.length===0),"Incomplete or inconsistent review evidence.");
    } finally { rmSync(temp,{recursive:true,force:true}); }
  }
  check(isDeepStrictEqual(snapshot(repo,base),pins),"Checkout or target moved. Review again.");
  const tasks=base?selectTasks(undefined,report):selectTasks(report);
  const inputs=report.impact?.changed.length;
  check(inputs!==0,"No supported changed inputs. This review cannot establish coverage.");
  return {code,data:{version:1,repository:repo,source,head,target,mergeBase:merge,inputs,
    verdict:report.verdict,behavior:"unverified",findings:report.total??report.findings.length,
    excluded:report.excluded,tasks,warnings}};
}

function prePush(repo,[expected,base,...rest]) {
  // Git adds the remote and its URL behind the hook's own arguments.
  const [remote,url]=rest.splice(-2);
  check(repo===expected && remote==="origin" && repository(url??"")===repo,
    "Unexpected push destination. Check the installed hook and origin.");
  const flags=scope(parseArgs({args:rest,options:extent}).values);
  const refs=readFileSync(0,"utf8").split("\n").filter(Boolean);
  let pushed;
  for (const row of refs) {
    const parts=row.split(" ");
    const [,id,destination]=parts;
    check(parts.length===4 && /^[0-9a-f]{40}$/.test(id) && destination.startsWith("refs/"),"Invalid Git update.");
    if (!destination.startsWith("refs/heads/") || /^0{40}$/.test(id)) continue;
    check(!pushed && sha.test(id),"Push one reviewed branch at a time.");
    pushed=id;
  }
  return pushed?review(repo,branch(base),{pushed,flags}):{code:0,data:{branchUpdates:0}};
}

function main([command,...args]) {
  check(git("rev-parse","--show-toplevel")===root,"Run from the Git root.");
  const repo=origin();
  if (command==="pre-push") return prePush(repo,args);
  const options=new Map([["onboard",{base:string,workflow:flag,hook:flag,write:flag}],
    ["start",{directory:string}],["pre-pr",{base:string,target:string}]]).get(command);
  check(options,"Use onboard, start or pre-pr. See --help.");
  const {values:v,tokens}=parseArgs({args,options:{...options,...extent},tokens:true});
  const once=tokens.map(t=>t.name).filter(name=>name!=="exclude");
  check(new Set(once).size===once.length,"Duplicate option.");
  if (command==="onboard") return onboard(repo,v);
  const flags=scope(v);
  if (command==="start") return review(repo,undefined,{directory:v.directory??process.env.ALCHEMI_INBOX_DIRECTORY,flags});
  return review(repo,branch(v.base),{expected:v.target,flags});
}

if (process.argv[1] && realpathSync(process.argv[1])===script) {
  try {
    if (process.argv.length===3 && process.argv[2]==="--help") console.log(help);
    else {
      const {code,data}=main(process.argv.slice(2));
      console.log(JSON.stringify(data));
      process.exitCode=code;
    }
  } catch (error) {
    console.error(error instanceof Stop?error.message:"Alchemi unavailable. Check arguments, local files and review evidence.");
    process.exitCode=2;
  }
}
