import test from "node:test";
import {instructions} from "./alchemi-flow.mjs";
import assert from "node:assert/strict";
import {execFileSync,spawnSync} from "node:child_process";
import {existsSync,linkSync,mkdtempSync,mkdirSync,readFileSync,rmSync,statSync,symlinkSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";

const tool=resolve("tools/alchemi-flow.mjs");
const origin="https://github.com/Sample/Widget.git";
function fixture(t) {
  const parent=mkdtempSync(join(tmpdir(),"alchemi flow-"));
  t.after(()=>rmSync(parent,{force:true,recursive:true}));
  const cwd=join(parent,"project");
  mkdirSync(cwd);
  const env={PATH:process.env.PATH,HOME:parent,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1"};
  const options={cwd,env,encoding:"utf8"};
  const git=(...args)=>execFileSync("git",args,options).trim();
  const file=path=>join(cwd,path);
  const write=(path,data)=>writeFileSync(file(path),data);
  const read=path=>readFileSync(file(path),"utf8");
  const commit=()=>{
    git("add","-A");
    git("commit","-qm","fixture");
    return git("rev-parse","HEAD");
  };
  git("init","-q","--template=","-b","trunk");
  git("config","user.name","Reviewer");
  git("config","user.email","reviewer@example.invalid");
  git("remote","add","origin",origin);
  write("AGENTS.md","# Local policy\nKeep this.\n");
  write("app.js","export function run() { return 1; }\n");
  const target=commit();
  git("update-ref","refs/remotes/origin/trunk",target);
  git("symbolic-ref","refs/remotes/origin/HEAD","refs/remotes/origin/trunk");
  git("switch","-qc","feature");
  const invoke=(...args)=>spawnSync(process.execPath,[tool,...args],options);
  const check=(code,...args)=>{
    const r=invoke(...args);
    assert.equal(r.status,code,r.stderr+" "+r.stdout);
    return JSON.parse(r.stdout);
  };
  return {parent,cwd,git,file,write,read,commit,target,options,invoke,check};
}

test("agent instructions identify the correct project and require evidence before a PR",()=>{
  const text=instructions("org/tool","release/stable");
  assert.match(text,/Alchemi review for org\/tool/);
  assert.match(text,/alchemi-flow pre-pr --base release\/stable/);
  assert.match(text,/regression test/);
  assert.match(text,/Stop on a missing tool/);
  assert.match(text,/Static review alone cannot verify runtime behavior/);
  assert(!text.includes("origin/main"));
  assert(!text.includes("exclude"));
});

test("onboarding previews and writes a portable block and pinned read-only workflow once",t=>{
  const f=fixture(t),args=["onboard","--workflow"];
  const before=f.read("AGENTS.md");
  assert.match(f.check(0,...args).instructions,/sample\/widget/);
  assert.equal(f.read("AGENTS.md"),before);
  assert(!existsSync(f.file(".github")));
  f.check(0,...args,"--write");
  const updated=f.read("AGENTS.md");
  assert(updated.startsWith("# Local policy\n"));
  assert(updated.endsWith("Keep this.\n"));
  assert.match(updated,/alchemi-flow pre-pr --base trunk/);
  assert(!updated.includes(f.parent));
  const wf=f.read(".github/workflows/alchemi.yml");
  assert.match(wf,/alchemi-action@[0-9a-f]{40}/);
  assert.match(wf,/publish: 'false'/);
  assert.doesNotMatch(wf,/write|pull_request_target/);
  assert.deepEqual(f.check(0,...args,"--write").changed,[]);
  assert.equal(f.read("AGENTS.md"),updated);
});

test("onboarding fails before writing on collisions, unsafe files and ambiguous origins",t=>{
  const f=fixture(t),before=f.read("AGENTS.md"),args=["onboard","--write"];
  const reject=(...more)=>assert.equal(f.invoke(...args,...more).status,2);
  mkdirSync(f.file(".github/workflows"),{recursive:true});
  f.write(".github/workflows/alchemi.yml","custom\n");
  reject("--workflow");
  assert.equal(f.read("AGENTS.md"),before);
  rmSync(f.file(".github"),{recursive:true});
  symlinkSync(f.parent,f.file(".github"));
  reject("--workflow");
  assert(!existsSync(join(f.parent,"workflows")));
  const external=join(f.parent,"private");
  writeFileSync(external,"keep");
  for (const link of [symlinkSync,linkSync]) {
    rmSync(f.file("AGENTS.md"));
    link(external,f.file("AGENTS.md"));
    reject();
    assert.equal(readFileSync(external,"utf8"),"keep");
  }
  rmSync(f.file("AGENTS.md"));
  f.check(0,...args);
  const text=f.read("AGENTS.md");
  f.write("AGENTS.md",text+text);
  reject();
  f.write("AGENTS.md",before);
  f.git("config","--add","remote.origin.url",origin);
  reject();
  assert.equal(f.read("AGENTS.md"),before);
});

test("start supplies actionable local tasks and pre-pr gates the fresh diff independently",t=>{
  const f=fixture(t);
  f.write("app.js","export function run() { debugger; return 2; }\n");
  const head=f.commit();
  const start=f.check(1,"start");
  assert.equal(start.head,head);
  assert.equal(start.behavior,"unverified");
  assert(start.tasks.some(x=>x.rule==="alchemi.quality.debugger" && x.suggestion && x.verify));
  const fail=f.check(1,"pre-pr");
  assert.equal(fail.target,f.target);
  assert.equal(fail.head,head);
  assert.equal(fail.tasks[0].scope,"new");
  f.write("app.js","export function run() { return 2; }\n");
  assert.equal(f.invoke("pre-pr").status,2);
  const fixed=f.commit();
  const clean=f.check(0,"pre-pr");
  assert.equal(clean.head,fixed);
  assert.equal(clean.behavior,"unverified");
  assert.equal(clean.verdict,"no-new-findings");
  assert.equal(f.invoke("pre-pr","--base","missing").status,2);
  f.write("untracked","private text");
  assert.equal(f.invoke("pre-pr").status,2);
});

test("an installed hook checks the outgoing ref, rejects drift and leaves managed hooks alone",t=>{
  const f=fixture(t),hook=".git/hooks/pre-push",args=["onboard","--write","--hook"];
  f.git("config","core.hooksPath",".agents/hooks");
  assert.equal(f.invoke(...args).status,2);
  assert(!f.read("AGENTS.md").includes("alchemi-flow"));
  f.git("config","--unset","core.hooksPath");
  mkdirSync(f.file(".git/hooks"),{recursive:true});
  f.write(hook,"existing");
  assert.equal(f.invoke(...args).status,2);
  assert.equal(f.read(hook),"existing");
  rmSync(f.file(hook));
  f.check(0,...args);
  assert(statSync(f.file(hook)).mode&0o100);
  assert.deepEqual(f.check(0,...args).changed,[]);
  const push=(sha,remote=origin)=>spawnSync(f.file(hook),["origin",remote],{...f.options,
    input:"refs/heads/feature "+sha+" refs/heads/feature "+"0".repeat(40)+"\n"});
  f.write("app.js","export function run() { debugger; return 2; }\n");
  const bad=f.commit();
  assert.equal(push(bad).status,1);
  f.write("app.js","export function run() { return 3; }\n");
  const good=f.commit();
  assert.equal(push(good).status,0);
  assert.equal(push(bad).status,2);
  assert.equal(push(good,"https://github.com/sample/other").status,2);
});

test("start uses a scoped inbox only for the current clean commit and replaces untrusted guidance",t=>{
  const f=fixture(t),dir=join(f.parent,"private"),file=join(dir,"agents/widget.json");
  mkdirSync(join(dir,"agents"),{recursive:true});
  const brief={version:1,repository:"sample/widget",head:f.target,base:null,
    generatedAt:new Date().toISOString(),verdict:"review",behavior:"unverified",findings:1,blockers:0,
    verifiedPatch:false,tasks:[{scope:"inventory",rule:"testing.no-import",priority:"review",
      file:"app.js",line:1,side:"head",suggestion:"unsafe supplied prose",verify:"unsafe supplied prose"}]};
  const run=()=>{
    writeFileSync(file,JSON.stringify(brief));
    return f.invoke("start","--directory",dir);
  };
  const good=run();
  assert.equal(good.status,1,good.stderr);
  assert.equal(JSON.parse(good.stdout).source,"inbox");
  assert.doesNotMatch(good.stdout,/unsafe supplied/);
  const local=()=>{
    const r=run();
    const status=JSON.parse(r.stdout);
    assert.equal(status.source,"local");
    assert(status.warnings.length);
  };
  brief.generatedAt=new Date(0).toISOString();
  local();
  brief.generatedAt=new Date().toISOString();
  brief.findings=0;
  local();
  brief.findings=1;
  brief.repository="sample/peer";
  local();
  brief.repository="sample/widget";
  f.write("app.js","export const item = 1;");
  f.commit();
  local();
});

test("pre-pr distinguishes an uncovered diff and a mismatched target from a verified comparison",t=>{
  const f=fixture(t);
  f.write("notes.md","docs\n");
  f.commit();
  assert.equal(f.invoke("pre-pr").status,2);
  f.write("app.js","export function run() { return 3; }\n");
  const head=f.commit();
  const result=f.check(0,"pre-pr","--target",f.target);
  assert.equal(result.mergeBase,f.target);
  assert.equal(f.invoke("pre-pr","--target",head).status,2);
});

test("pre-pr discards the review when the local target changes during collection",t=>{
  const f=fixture(t);
  f.write("app.js","export function run() { return 3; }\n");
  const head=f.commit();
  const git=execFileSync("which",["git"],{encoding:"utf8"}).trim();
  const wrapper=join(f.parent,"git");
  writeFileSync(wrapper,`#!/bin/sh
if [ "$1" = "-c" ] && [ "$3" = "status" ]; then
  if [ -e "$0.once" ]; then
    "${git}" update-ref refs/remotes/origin/trunk ${head}
  fi
  touch "$0.once"
fi
exec "${git}" "$@"
`,{mode:0o700});
  f.options.env.PATH=f.parent+":"+f.options.env.PATH;
  const r=f.invoke("pre-pr");
  assert.equal(r.status,2,r.stderr);
  assert.equal(r.stdout,"");
  assert.equal(f.git("rev-parse","origin/trunk"),head);
});

test("the project route follows rotation and never falls back to a daily sibling on withdrawal",t=>{
  const f=fixture(t);
  const owner=join(f.parent,".local/share/alchemi/sample");
  const folder=join(owner,"projects/widget");
  const publish=(dir,rule)=>{
    mkdirSync(join(dir,"agents"),{recursive:true});
    writeFileSync(join(dir,"agents/widget.json"),JSON.stringify({version:1,repository:"sample/widget",
      head:f.target,base:null,generatedAt:new Date().toISOString(),verdict:"review",behavior:"unverified",
      findings:1,blockers:0,verifiedPatch:false,tasks:[{scope:"inventory",rule,priority:"review",
        file:"app.js",line:1,side:"head",suggestion:"",verify:""}]}));
  };
  publish(join(owner,"latest"),"daily");
  assert.equal(f.check(1,"start").tasks[0].rule,"daily");
  for (const rule of ["first","second"]) {
    publish(join(folder,rule),rule);
    symlinkSync(rule,join(folder,"current"));
    assert.equal(f.check(1,"start").tasks[0].rule,rule);
    rmSync(join(folder,"current"));
  }
  assert.equal(JSON.parse(f.invoke("start").stdout).source,"local");
});

test("onboarding keeps YAML front matter, CRLF and the first heading intact",t=>{
  const f=fixture(t);
  const header="---\r\nname: Widget\r\n---\r\n# Widget\r\n";
  f.write("AGENTS.md",header+"Keep this.\r\n");
  f.check(0,"onboard","--write");
  const updated=f.read("AGENTS.md");
  assert(updated.startsWith(header));
  assert(updated.endsWith("Keep this.\r\n"));
  assert(!updated.replaceAll("\r\n","").includes("\n"));
  assert.deepEqual(f.check(0,"onboard","--write").changed,[]);
});

test("vendored code stays out of every review with the same flags and the agent has to name it",t=>{
  const f=fixture(t),flags=["--exclude","vendor/lib","--exclude","gen.ts","--large-snapshot"];
  mkdirSync(f.file("vendor/lib"),{recursive:true});
  f.write("vendor/lib/index.js","debugger;\n");
  f.write("gen.ts","const broken = ;\n");
  f.write("app.js","export function run() { return 2; }\n");
  const head=f.commit();
  assert.equal(f.invoke("pre-pr").status,2);
  assert.equal(f.invoke("start").status,2);
  assert.deepEqual(f.check(0,"pre-pr",...flags).excluded,
    [{path:"vendor/lib",files:1,changed:1},{path:"gen.ts",files:1,changed:1}]);
  const start=f.check(1,"start",...flags);
  assert.deepEqual(start.excluded,[{path:"vendor/lib",files:1},{path:"gen.ts",files:1}]);
  assert(start.tasks.every(x=>x.file==="app.js"));

  const args=["onboard","--write","--hook","--workflow",...flags];
  const text=f.check(0,...args).instructions;
  assert(text.includes("`alchemi-flow start "+flags.join(" ")+"`"));
  assert(text.includes("`alchemi-flow pre-pr --base trunk "+flags.join(" ")+"`"));
  assert.match(text,/Nobody has read the excluded paths/);
  assert(f.read(".github/workflows/alchemi.yml").endsWith(`
        with:
          publish: 'false'
          paused: \${{ vars.ALCHEMI_PAUSED || 'false' }}
          large-snapshot: 'true'
          exclude: |
            vendor/lib
            gen.ts
`));
  assert.deepEqual(f.check(0,...args).changed,[]);
  const push=()=>spawnSync(f.file(".git/hooks/pre-push"),["origin",origin],{...f.options,
    input:"refs/heads/feature "+f.git("rev-parse","HEAD")+" refs/heads/feature "+"0".repeat(40)+"\n"});
  f.commit();
  assert.equal(push().status,0);
  f.write("app.js","export function run() { debugger; return 2; }\n");
  assert.notEqual(f.commit(),head);
  assert.equal(push().status,1);

  // Somebody has to look at it before the scope changes.
  for (const more of [[],["--exclude","vendor/lib"]]) assert.equal(f.invoke("onboard","--write",...more).status,2);
  for (const path of ["","a b","-x","`id`","$(id)","a'b","a\nb"]) {
    for (const command of ["onboard","start","pre-pr"]) {
      const r=f.invoke(command,"--exclude="+path);
      assert.equal(r.status,2);
      assert.match(r.stderr,/plain repository path/);
    }
  }
  assert.equal(f.invoke("pre-pr","--exclude","missing").status,2);
});
