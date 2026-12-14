import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join,resolve} from "node:path";
import {test} from "node:test";
import {fix} from "./github-fix.mjs";

const base = "b".repeat(40);
const sha = "a".repeat(40);
const token = "test-only";
const repo = {full_name:"example/demo"};
const correct = readFileSync("fixtures/test-replay/base/price.mjs","utf8");
const env = {PATH:process.env.PATH,ALCHEMI_FIX_TOKEN:token};

function setup(t) {
  const dir = mkdtempSync(join(tmpdir(),"alchemi-fix-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root = join(dir,"project");
  const state = join(dir,"operator");
  mkdirSync(state);
  cpSync("fixtures/test-replay/base",root,{recursive:true});
  cpSync("fixtures/test-replay/change/price.mjs",join(root,"price.mjs"));
  writeFileSync(join(root,"private.txt"),"KEEP_ME");
  const git = (...args) => execFileSync("git",args,{cwd:root,env,encoding:"utf8"}).trim();
  git("init","-q");
  git("add",".");
  git("update-index","--chmod=+x","price.mjs");
  git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","Original");
  const head = git("rev-parse","HEAD");
  const parent = git("rev-parse","HEAD^{tree}");
  writeFileSync(join(root,"price.mjs"),correct);
  git("add","price.mjs");
  git("update-index","--chmod=+x","price.mjs");
  const expected = git("write-tree");
  writeFileSync(join(root,"price.mjs"),"DIRTY_PRIVATE");
  const args = ["--root",root,"--head",head,"--spec",resolve("fixtures/bisect/contract.json"),
    "--finding","PRICE case 1","--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,
    "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET];
  const branch = "alchemi/fix-7-"+head;
  const tip = {repo,sha:head,ref:"feature/pricing"};
  const original = {number:7,state:"open",head:tip,base:{repo,ref:"main",sha:base}};
  const ref = {ref:"refs/heads/"+branch,object:{type:"commit",sha}};
  const writes = [];
  let reads = 0;
  let change = ()=>{};
  const request = async (url,options) => {
    const prefix = "https://api.github.com/repos/example/demo";
    assert.ok(url.startsWith(prefix));
    assert.equal(options.redirect,"error");
    assert.equal(options.headers.Authorization,"Bearer "+token);
    const path = url.slice(prefix.length);
    let response;
    const write = options.method==="POST";
    if (write) {
      writes.push(path);
      assert.doesNotMatch(options.body,/KEEP_ME|DIRTY_PRIVATE|PRICE case|test-only/);
      const body = JSON.parse(options.body);
      if (path==="/git/trees") {
        assert.deepEqual(body,{base_tree:parent,tree:[
          {type:"blob",mode:"100755",path:"price.mjs",content:correct},
        ]});
        response = {sha:expected};
      } else if (path==="/git/commits") {
        assert.deepEqual(body.parents,[head]);
        assert.equal(body.tree,expected);
        assert.match(body.message,/Alchemi-Fix: [a-f0-9]{64}$/);
        response = {sha,tree:{sha:expected},parents:[{sha:head}],message:body.message};
      } else if (path==="/git/refs") {
        assert.deepEqual(body,{ref:ref.ref,sha});
        response = ref;
      } else if (path==="/pulls") {
        assert.equal(body.base,tip.ref);
        assert.equal(body.head,branch);
        assert.equal(body.maintainer_can_modify,false);
        response = {state:"open",number:8,head:{repo,sha,ref:branch},base:tip};
      } else assert.fail("Unexpected write");
    } else {
      assert.equal(options.method,"GET");
      if (path==="/pulls/7") { reads++; response=original; }
      else if (path==="/git/commits/"+head) response={sha:head,tree:{sha:parent},message:"Original"};
      else if (path==="/git/ref/heads/"+branch) response=ref;
      else assert.fail("Unexpected read");
    }
    const value = structuredClone(response);
    const status = change(path,value,reads) ?? (write?201:200);
    return {status,json:async()=>value};
  };
  const publish = (mode="stacked-pr",extra=[])=>fix([...args,"--mode",mode,"--repo",repo.full_name,
    "--pr","7","--base",base,"--state",state,...extra],env,request);
  return {args,writes,state,dir,root,publish,adjust:f=>{change=f;},unchanged(){
    assert.equal(git("rev-parse","HEAD"),head);
    assert.equal(git("write-tree"),expected);
    assert.equal(readFileSync(join(root,"price.mjs"),"utf8"),"DIRTY_PRIVATE");
  }};
}

const creates = ["/git/trees","/git/commits","/git/refs","/pulls"];
test("the default only prints a proven patch, with no token or network",async t=>{
  const f = setup(t);
  const out = await fix(f.args,{PATH:env.PATH},()=>assert.fail("Unexpected network"));
  assert.equal(out.code,0);
  assert.match(out.body,/^\+.*items >= 10/m);
  assert.doesNotMatch(out.body,/DIRTY_PRIVATE/);
  f.unchanged();
});

for (const mode of ["branch-commit","stacked-pr"]) {
  test(mode+" publishes the exact independently reconstructed tree and never changes the original",async t=>{
    const f = setup(t);
    const result = await f.publish(mode);
    assert.equal(result.code,0);
    const r = JSON.parse(result.body);
    assert.equal(r.commit,sha);
    assert.equal(r.url,"https://github.com/example/demo/"+(mode==="stacked-pr"?"pull/8":"commit/"+sha));
    assert.deepEqual(f.writes,creates.slice(0,mode==="stacked-pr"?4:3));
    f.unchanged();
  });
}

test("a rejected submitted fix makes no writes and exhausts reserved attempts",async t=>{
  const f = setup(t);
  const patch = join(f.dir,"proposal.patch");
  writeFileSync(patch,"--- a/price.mjs\n+++ b/price.mjs\n@@ -2 +2 @@\n-  return items * (items > 10 ? 4 : 5);\n+  return 42;\n");
  assert.deepEqual(await f.publish("stacked-pr",["--patch",patch,"--max-attempts","3"]),{code:1,body:""});
  await assert.rejects(f.publish(),/budget/);
  assert.equal(readdirSync(f.state).length,3);
  assert.deepEqual(f.writes,[]);
});

test("reject forks, self triggers, paused jobs, unsafe modes and in-tree state before proof",async t=>{
  const f = setup(t);
  for (const change of [
    (p,r)=>{if (r.head) r.head.repo={full_name:"fork/demo"};},
    (p,r)=>{if (r.head) r.head.ref="alchemi/fix-other";},
    (p,r)=>{if (r.message) r.message="Alchemi-Fix: previous";},
  ]) {
    f.adjust(change);
    await assert.rejects(f.publish(),/same-repository|previous/);
  }
  for (const mode of ["merge","auto-commit","force"]) await assert.rejects(f.publish(mode),/mode/);
  await assert.rejects(f.publish("stacked-pr",["--state",f.root]),/outside/);
  assert.deepEqual(readdirSync(f.state),[]);
  writeFileSync(join(f.state,"PAUSED"),"");
  await assert.rejects(f.publish(),/paused/);
  assert.deepEqual(f.writes,[]);
});

for (const [name,n,pattern,change] of [
  ["a stale PR after proof",0,/same-repository/,(p,r,k)=>{if (r.head && k===2) r.head.sha=sha;}],
  ["unexpected server tree",1,/verified tree/,(p,r)=>{if (p==="/git/trees") r.sha=sha;}],
  ["unexpected commit parent",2,/fix commit/,(p,r)=>{if (r.parents) r.parents=[{sha:base}];}],
  ["a pause before branch creation",2,/paused/,(p,r,k,f)=>{if (r.parents) writeFileSync(join(f.state,"PAUSED"),"");}],
  ["branch already exists",3,/refused/,(p)=>p==="/git/refs"?422:undefined],
  ["someone changed the new branch",3,/fix branch/,(p,r)=>{if (p.startsWith("/git/ref/")) r.object.sha=base;}],
  ["the returned PR has a different base",4,/stacked PR/,(p,r)=>{if(p==="/pulls") r.base.sha=base;}],
]) {
  test("stop on "+name,async t=>{
    const f = setup(t);
    f.adjust((...args)=>change(...args,f));
    await assert.rejects(f.publish(),pattern);
    assert.deepEqual(f.writes,creates.slice(0,n));
    f.unchanged();
  });
}

test("organization, repository and PR pauses compose and resuming cannot reset the budget",async t=>{
  const f = setup(t);
  const scope = ["--repo","Example/Demo"];
  const pr = [...scope,"--pr","7"];
  const org = ["--org","EXAMPLE"];
  const action = (verb,args)=>JSON.parse(execFileSync(resolve("target/release/alchemi"),
    ["autopilot",verb,"--state",f.state,...args],{env,encoding:"utf8"}));
  assert.equal(action("status",pr).paused,false);
  for (const selector of [org,scope,pr]) {
    action("pause",selector);
    await assert.rejects(f.publish(),/paused/);
    action("resume",selector);
  }
  action("pause",org);
  action("pause",pr);
  assert.deepEqual(action("resume",pr).pausedBy,["organization"]);
  action("resume",org);
  assert.equal(action("status",pr).paused,false);
  const edit = join(f.dir,"invalid.patch");
  writeFileSync(edit,"invalid");
  await assert.rejects(f.publish("branch-commit",["--patch",edit]),/Incomplete/);
  action("pause",[]);
  assert.equal(action("resume",[]).paused,false);
  assert.equal(action("status",pr).reservedAttempts,1);
  assert.deepEqual(f.writes,[]);
});
