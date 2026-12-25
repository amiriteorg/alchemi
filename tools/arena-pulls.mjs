#!/usr/bin/env node
// Review a project's merged pull requests again. Keep the reason that a reader gave for each finding.
import {execFile,spawnSync} from "node:child_process";
import {readFileSync,renameSync,writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";

const usage=`Usage: node tools/arena-pulls.mjs CORPUS OWNER/NAME=PATH...
CORPUS is docs/benchmarks/merged-pulls.json or a file like it. PATH is a full clone.
Exits 0 when every finding has a reason, 1 when somebody has to add some, 2 on an error.`;
const program=process.env.ALCHEMI_BIN??fileURLToPath(new URL("../target/release/alchemi",import.meta.url));
const env={...process.env,GIT_NO_LAZY_FETCH:"1"};
const source=/\.(?:[cm]?[jt]s|[jt]sx|py|rs)$/;

function git(path,...args) {
  const r=spawnSync("git",["-C",path,...args],{encoding:"utf8",maxBuffer:1<<28,env});
  if (r.status!==0) throw new Error(`git ${args[0]} failed in ${path}`);
  return r.stdout;
}

// A merge has the proposed commit as its second parent. A squash is that commit.
export function pulls(path,{after,head,skip}) {
  const found=[],range=after?`${after}..${head}`:head;
  for (const line of git(path,"log","--first-parent","--reverse","--format=%H %P%x09%s",range).split("\n")) {
    const [ids,title=""]=line.split("\t"),[commit,base,tip]=ids.split(" ");
    const merge=/^Merge pull request #(\d+) from [^\s/]+\/(\S+)/.exec(title);
    const number=(merge??/\(#(\d+)\)$/.exec(title))?.[1];
    if (base && number && !(skip && merge?.[2].startsWith(skip))) found.push({pull:Number(number),base,head:tip??commit});
  }
  return found;
}

function added(path,{base,head},exclude) {
  const from=git(path,"merge-base",base,head).trim();
  const outside=file=>exclude.some(p=>file===p || file.startsWith(p+"/"));
  const rows=git(path,"diff","--numstat","--no-renames","-z",from,head).split("\0").map(row=>row.split("\t"));
  return rows.reduce((sum,[lines,,file])=>file && source.test(file) && !outside(file)?sum+Number(lines):sum,0);
}

function review(path,{pull,base,head},{exclude,large}) {
  const args=["review",".","--base",base,"--head",head,"--merge-base","--format","json",
    ...exclude.flatMap(p=>["--exclude",p]),...(large?["--large-snapshot"]:[])];
  return new Promise((done,fail)=>execFile(program,args,{cwd:path,env,maxBuffer:1<<28},(error,stdout,stderr)=>{
    if (error && error.code!==1) return fail(new Error(`#${pull}: ${stderr.trim() || error.message}`));
    done(JSON.parse(stdout).findings.map(({rule,file,line})=>({pull,rule,file,line})));
  }));
}

const key=r=>JSON.stringify([r.pull,r.rule,r.file,r.line]);
const order=(a,b)=>a.pull-b.pull || (a.file<b.file?-1:a.file>b.file?1:a.line-b.line) || (a.rule<b.rule?-1:1);

// A finding that today's rules leave out stays in the list, so nobody loses a true one unseen.
export function merge(earlier,findings) {
  const now=new Set(findings.map(key)),known=new Map(earlier.map(r=>[key(r),r]));
  for (const f of findings) if (!known.has(key(f))) known.set(key(f),{...f,why:null});
  return [...known.values()].map(({gone,...r})=>now.has(key(r))?r:{...r,gone:true}).sort(order);
}

export async function replay(repository,path) {
  const list=pulls(path,repository),found=[];
  let next=0;
  const worker=async()=>{
    for (let at=next++;at<list.length;at=next++) found[at]=await review(path,list[at],repository);
  };
  await Promise.all([worker(),worker(),worker()]);
  return {...repository,pulls:list.length,clean:found.filter(f=>!f.length).length,
    lines:list.reduce((sum,pull)=>sum+added(path,pull,repository.exclude),0),
    reports:merge(repository.reports,found.flat())};
}

// One line per report, so that a change of a label is one line in a diff.
export function print(corpus) {
  const lists=[];
  const text=JSON.stringify(corpus,(name,value)=>name==="reports"?`@${lists.push(value)-1}`:value,2);
  return text.replace(/"@(\d+)"/g,(_,at)=>lists[at].length?
    "[\n"+lists[at].map(r=>"        "+JSON.stringify(r)).join(",\n")+"\n      ]":"[]")+"\n";
}

async function main([file,...names]) {
  if (!file || !names.length) { console.error(usage); return 2; }
  const corpus=JSON.parse(readFileSync(file,"utf8"));
  let open=0;
  for (const argument of names) {
    const [name,path]=argument.split("=",2),at=corpus.repositories.findIndex(r=>r.name===name);
    if (at<0 || !path) { console.error(usage); return 2; }
    const now=corpus.repositories[at]=await replay(corpus.repositories[at],resolve(path));
    const left=now.reports.filter(r=>!r.gone),unread=left.filter(r=>!r.why);
    console.log(`${name}: ${now.pulls} pull requests, ${now.clean} without a finding, ${left.length} findings`);
    for (const r of unread) console.log(`  no reason yet: #${r.pull} ${r.file}:${r.line} ${r.rule}`);
    open+=unread.length;
  }
  writeFileSync(file+".tmp",print(corpus));
  renameSync(file+".tmp",file);
  return open?1:0;
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then(code=>{ process.exitCode=code; },error=>{
    console.error(error.message);
    process.exitCode=2;
  });
}
