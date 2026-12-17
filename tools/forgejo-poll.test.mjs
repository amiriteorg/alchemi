import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {chmodSync,existsSync,mkdirSync,mkdtempSync,readFileSync,readdirSync,rmSync,statSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {test} from "node:test";
import {poll} from "./forgejo-poll.mjs";

const server="https://forge.invalid/company", repo="work/demo", path="/repos/"+repo;
const env={PATH:process.env.PATH,ALCHEMI_FORGE_TOKEN:"test-only",GIT_DIR:"PRIVATE_INJECTED"};
function fixture(t) {
  const parent=mkdtempSync(join(tmpdir(),"forgejo-poll-"));
  t.after(()=>rmSync(parent,{recursive:true,force:true}));
  const state=join(parent,"state"), source=join(parent,"source");
  mkdirSync(state,{mode:0o700});
  const git=(...args)=>execFileSync("git",args,{env:{PATH:env.PATH}}).toString().trim();
  git("init","-q",source);
  function commit(value) {
    writeFileSync(join(source,"price.mjs"),value);
    git("-C",source,"add",".");
    git("-C",source,"-c","user.name=Tests","-c","user.email=test@example.invalid",
      "-c","commit.gpgSign=false","commit","-qm","fixture");
    return git("-C",source,"rev-parse","HEAD");
  }
  const base=commit("export const price=1;\n");
  const head=commit("export const other=1; // PRIVATE_SOURCE\n");
  const project={id:17,full_name:repo,archived:false};
  const item=number=>({id:100+number,number,state:"open",draft:false,user:{id:5},
    base:{sha:base,ref:"main",repo:project},head:{sha:head,ref:"feature/price",repo:project}});
  const f={state,base,head,item,pulls:[item(7)],writes:[],calls:[],downloads:0};
  const settings=["--server",server,"--repo",repo,"--repo-id","17","--bot-id","24","--state",state];
  async function request(url,options) {
    const prefix=server+"/api/v1";
    assert.ok(url.startsWith(prefix+"/"));
    assert.equal(options.headers.Authorization,"token test-only");
    assert.equal(options.redirect,"error");
    assert.ok(options.signal instanceof AbortSignal);
    const suffix=url.slice(prefix.length);
    f.calls.push(suffix);
    if(options.method!=="GET") {
      f.writes.push(suffix);
      throw Error("PRIVATE_WRITE");
    }
    const response=f.intercept?.(suffix);
    if(response) return response;
    if(suffix==="/user") return Response.json({id:24,login:"tester"});
    if(suffix===path) return Response.json(project);
    if(suffix.startsWith(path+"/pulls?")) {
      const q=new URL(url).searchParams;
      assert.equal(q.get("state"),"open");
      const page=Number(q.get("page"));
      return Response.json(f.pulls.slice(page-1,page),{headers:{"X-Total-Count":String(f.pulls.length)}});
    }
    if(suffix.startsWith(path+"/pulls/")) return Response.json(f.pulls.find(p=>p.number===Number(suffix.split("/").at(-1))));
    if(suffix.includes("/branches/")) {
      const name=decodeURIComponent(suffix.split("/").at(-1));
      return Response.json({name,commit:{id:name==="main"?base:head}});
    }
    if(suffix.endsWith("/comments")) return Response.json([]);
    throw Error("Unexpected route");
  }
  async function execute(command,args,{cwd,env:child},timeout) {
    assert.equal(command,"git");
    assert.ok(timeout>0 && timeout<=120000);
    assert.equal(child.GIT_DIR,undefined);
    assert.equal(child.ALCHEMI_FORGE_TOKEN,undefined);
    assert.doesNotMatch(JSON.stringify(args),/PRIVATE_|test-only/);
    if(args.includes("init")) {
      assert.equal(child.GIT_CONFIG_VALUE_0,undefined);
      git("-C",cwd,...args);
    } else {
      assert.equal(child.GIT_ALLOW_PROTOCOL,"https");
      assert.equal(child.GIT_CONFIG_KEY_0,"http."+server+"/"+repo+".git/.extraHeader");
      assert.equal(child.GIT_CONFIG_VALUE_0,"Authorization: Basic "+Buffer.from("tester:test-only").toString("base64"));
      assert.ok(args.includes("http.followRedirects=false") && args.includes("--no-recurse-submodules"));
      assert.deepEqual(args.slice(-3),[server+"/"+repo+".git",base,head]);
      f.downloads++;
      if(f.noGit) return 1;
      git("-C",cwd,"fetch","--quiet","--no-tags",source,base,head);
      assert.ok(!existsSync(join(cwd,"price.mjs")));
      f.afterFetch?.();
    }
    return 0;
  }
  f.run=(extra=[],options=env)=>poll([...settings,...extra],options,request,execute);
  return f;
}

test("a private poll discovers all pages and reviews only eligible pinned tips without checkout",async t=>{
  const f=fixture(t);
  const fork=f.item(8);
  fork.head.repo={id:18,full_name:"other/demo"};
  const own=f.item(9);own.head.ref="alchemi/repair";
  f.pulls.push(fork,own,{...f.item(10),draft:true},{...f.item(11),user:{id:24}});
  const r=await f.run();
  assert.equal(r.code,1);
  assert.equal(f.downloads,1);
  assert.deepEqual(f.writes,[]);
  assert.deepEqual(r.pulls.map(p=>p.reason??p.verdict),["review","fork","repair","draft","bot"]);
  assert.equal(r.repositoryId,17);
  assert.equal(r.botId,24);
  assert.deepEqual(r.pulls.map(p=>p.pullId),[107,108,109,110,111]);
  assert.equal(r.pulls[0].head,f.head);
  assert.equal(r.pulls[0].base,f.base);
  assert.equal(r.pulls[0].behavior,"unverified");
  assert.equal(r.pulls[0].publication,"off");
  assert.doesNotMatch(JSON.stringify(r),/PRIVATE_|test-only|feature\/price/);
  const dir=join(f.state,r.run);
  assert.equal(statSync(dir).mode&0o777,0o700);
  assert.deepEqual(JSON.parse(readFileSync(join(dir,"report.json"))),r);
  assert.deepEqual(readdirSync(dir).sort(),["7","report.json"]);
  assert.deepEqual(readdirSync(join(dir,"7")).sort(),["digest.md","review.json","review.sarif"]);
});

test("no open reviews, pause, lock contention and invalid options do not fetch or write",async t=>{
  const f=fixture(t);
  for(const flags of [["--docker-socket","/tmp"],["--repo","evil/repo"],["--publish","--publish"],["--spec","plan"],
    ["--max-reviews","1"],["--publish","--max-reviews","101"],["--publish","--max-reviews","0"]])
    await assert.rejects(f.run(flags));
  await assert.rejects(f.run([],{...env,ALCHEMI_PAUSED:"true"}));
  await assert.rejects(f.run([],{PATH:env.PATH}));
  chmodSync(f.state,0o755);
  await assert.rejects(f.run());
  chmodSync(f.state,0o700);
  assert.deepEqual(f.calls,[]);
  f.pulls=[];
  const [first,second]=await Promise.allSettled([f.run(),f.run()]);
  assert.equal(first.status,"fulfilled");
  assert.equal(second.status,"rejected");
  assert.equal(first.value.code,0);
  assert.deepEqual(first.value.pulls,[]);
  assert.notEqual((await f.run()).run,first.value.run);
  assert.equal(f.downloads,0);
  assert.deepEqual(f.writes,[]);
});

test("pin failures, unstable lists, oversized inventories and incomplete pages fail before Git",async t=>{
  const f=fixture(t);
  const list=(items,total,headers={})=>Response.json(items,{headers:{"X-Total-Count":String(total),...headers}});
  for (const change of [
    p=>p==="/user" && Response.json({id:42,login:"tester"}),
    p=>p===path && Response.json({id:1,full_name:repo,archived:false}),
    p=>p===path && Response.json({id:17,full_name:repo,archived:true}),
    ()=>Response.json(f.pulls),
    ()=>list(f.pulls,101),
    ()=>list([],1),
    ()=>list(f.pulls,1,{link:'<https://elsewhere.invalid/>; rel="next"'}),
    ()=>list([f.item(7),f.item(7)],2),
    ()=>list([f.item(7),{...f.item(8),id:107}],2),
    ()=>list(f.pulls,2),
    ()=>list([{...f.item(7),head:{...f.item(7).head,sha:"-h"}}],1),
    ()=>list([{...f.item(7),base:{...f.item(7).base,repo:{id:99,full_name:repo}}}],1),
    ()=>list([{...f.item(7),head:{...f.item(7).head,repo:{id:99,full_name:repo}}}],1),
    ()=>list([{...f.item(7),head:{...f.item(7).head,ref:"../other"}}],1),
    ()=>new Response("",{status:302,headers:{location:"https://other.invalid"}}),
  ]) {
    f.intercept=p=>p.startsWith(path+"/pulls?")?change(p):change.length && change(p);
    await assert.rejects(f.run(["--publish"]));
  }
  let reads=0;
  f.intercept=p=>p.startsWith(path+"/pulls?") && list([f.item(++reads)],1);
  await assert.rejects(f.run(["--publish"]),/changed/);
  assert.equal(f.downloads,0);
  assert.deepEqual(f.writes,[]);
  assert.deepEqual(readdirSync(f.state),[]);
});

test("a stale pull cannot write or conceal another result and a failed fetch releases the lock",async t=>{
  const f=fixture(t);
  f.noGit=true;
  await assert.rejects(f.run(["--publish"]),/acquisition/);
  assert.deepEqual(f.writes,[]);
  for (const name of readdirSync(f.state)) assert.deepEqual(readdirSync(join(f.state,name)),[]);
  f.noGit=false;
  f.pulls.push(f.item(12));
  f.afterFetch=()=>{f.pulls[0].head.sha="f".repeat(40);};
  const r=await f.run();
  assert.equal(r.code,2);
  assert.equal(r.pulls[0].error,"identity");
  assert.equal(r.pulls[1].verdict,"review");
  assert.deepEqual(f.writes,[]);
  assert.ok(!existsSync(join(f.state,r.run,"objects")));
});

test("a change immediately before publication prevents a write even at the same SHA",async t=>{
  for (const change of [
    p=>p.id++,p=>p.head.ref="renamed",p=>p.base.repo.id++,p=>p.user.id=24,p=>p.draft=true,
  ]) {
    const f=fixture(t);
    let comments=0;
    f.intercept=url=>{
      if(url.endsWith("/comments") && ++comments===2) change(f.pulls[0]);
    };
    const r=await f.run(["--publish"]);
    assert.equal(comments,2);
    assert.equal(r.pulls[0].publication,"withheld");
    assert.equal(r.code,2);
    assert.deepEqual(f.writes,[]);
    assert.ok(existsSync(join(f.state,r.run,"7","review.sarif")));
  }
});

test("ambiguous delivery never retries a write and keeps remote errors private",async t=>{
  const f=fixture(t);
  const r=await f.run(["--publish","--max-reviews","1"]);
  assert.equal(r.code,2);
  assert.equal(r.pulls[0].publication,"unconfirmed");
  assert.deepEqual(f.writes,[path+"/issues/7/comments"]);
  assert.doesNotMatch(JSON.stringify(r),/PRIVATE_|test-only/);
});
