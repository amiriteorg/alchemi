import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { review } from "./github-review.mjs";

const script = fileURLToPath(new URL("./github-review.mjs", import.meta.url));
const fixture = file => fileURLToPath(new URL("../fixtures/" + file, import.meta.url));

function project(t) {
  const root = mkdtempSync(join(tmpdir(), "alchemi-pr-"));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  const git = (...args) => execFileSync("git", args, {
    cwd:root, env:{PATH:process.env.PATH}, encoding:"utf8",
  }).trim();
  const commit = () => {
    git("add", ".");
    git("-c","user.name=Tests","-c","user.email=test@example.invalid","-c","commit.gpgSign=false","commit","-qm","test");
    return git("rev-parse","HEAD");
  };
  git("init","-q");
  cpSync(fixture("combined-reviews"),root,{recursive:true});
  cpSync(fixture("git-review/base.mjs"),join(root,"src/quote.mjs"));
  writeFileSync(join(root,"old.js"),"export const PRIVATE_SYMBOL=1;");
  const base = commit();
  rmSync(join(root,"old.js"));
  cpSync(fixture("combined-reviews/src/quote.mjs"),join(root,"src/quote.mjs"));
  cpSync(fixture("git-review/refund.mjs"),join(root,"src/refund.mjs"));
  const head = commit();
  writeFileSync(join(root,"ignored.js"),"export const bad = ;");
  const args = ["--root",root,"--repo","sample/shop","--pr","3","--base",base,"--head",head];
  return {root,base,head,args,commit};
}

// No network or credentials. The simulated service records every requested mutation.
function service(p) {
  const state = { comments:[], changes:[], reads:0, head:p.head, target:p.base, status:"open" };
  state.request = async (url, opts) => {
    assert.equal(opts.redirect,"error");
    assert.equal(opts.headers.Authorization,"Bearer simulated");
    const api = "https://api.github.com";
    const repo = api+"/repos/sample/shop";
    const reply = (v,status=200) => Response.json(v,{status});
    if (url===api+"/user") return reply({id:42});
    if (url===repo+"/pulls/3") {
      state.reads++;
      return reply({number:3,state:state.status,head:{sha:state.head},base:{sha:state.target,repo:{full_name:"sample/shop"}}});
    }
    const list=repo+"/issues/3/comments";
    if (url.startsWith(list+"?")) {
      const page = Number(new URL(url).searchParams.get("page"));
      assert.equal(new URL(url).searchParams.get("per_page"),"100");
      return reply(state.comments.slice((page-1)*100,page*100));
    }
    const {body}=JSON.parse(opts.body);
    state.changes.push(opts.method);
    if (state.deny) return reply({message:"PRIVATE_RESPONSE"},403);
    if (opts.method==="POST") {
      assert.equal(url,list);
      const item={id:501,user:{id:42},body};
      state.comments.push(item);
      return reply(item,201);
    }
    assert.equal(url,repo+"/issues/comments/501");
    assert.equal(opts.method,"PATCH");
    const item=state.comments.find(c=>c.id===501);
    item.body=body;
    return reply(item);
  };
  return state;
}

const env = {PATH:process.env.PATH, ALCHEMI_GITHUB_TOKEN:"simulated"};

test("offline default uses both Git commits and links base and current locations",async t=>{
  const p=project(t);
  const local=await review(p.args,env,()=>assert.fail("offline"));
  assert.equal(local.code,1);
  assert.match(local.body,/Behavior.*unverified/);
  assert.ok(local.body.includes("/blob/"+p.head+"/src/refund.mjs#L2"));
  assert.ok(local.body.includes("/blob/"+p.base+"/old.js#L1"));
  assert.match(local.body,/test\/quote.test.mjs/);
  assert.doesNotMatch(local.body,/PRIVATE_|ignored.js|return \{|simulated/);
  const cli=spawnSync(process.execPath,[script,...p.args],{encoding:"utf8",env});
  assert.equal(cli.status,1,cli.stderr);
  assert.equal(cli.stdout.trimEnd(),local.body.trimEnd());
  const clean=await review([...p.args.slice(0,-1),p.base],env,()=>assert.fail("offline"));
  assert.equal(clean.code,0);
  assert.match(clean.body,/No new findings/);
});

test("one owned comment across pages, no duplicate writes and no edits to other authors",async t=>{
  const p=project(t),host=service(p);
  const run=()=>review([...p.args,"--publish"],env,host.request);
  const preview=await review(p.args,env,()=>assert.fail("offline"));
  host.comments=Array.from({length:100},(_,id)=>({id,user:{id:2},body:preview.body}));
  const first=await run();
  assert.equal(first.code,1);
  assert.equal(host.comments[100].body,first.body);
  host.comments[100].body=first.body.replaceAll("\n","\r\n");
  await run();
  host.comments[100].body=first.body+" stale";
  await run();
  assert.deepEqual(host.changes,["POST","PATCH"]);
  assert.equal(host.comments[100].body,first.body);
  host.comments.push({...host.comments[100],id:502});
  await assert.rejects(run,/multiple/i);
  assert.equal(host.changes.length,2);
});

test("a push during publication is reported even after a successful write",async t=>{
  const p=project(t),host=service(p);
  const race=async (url,options)=>{
    const response=await host.request(url,options);
    if(options.method==="POST") host.head=p.base;
    return response;
  };
  await assert.rejects(review([...p.args,"--publish"],env,race),/changed/);
  assert.deepEqual(host.changes,["POST"]);
});

test("stale, closed, malformed or unauthorized publication fails without leaking data",async t=>{
  const p=project(t),host=service(p);
  const run=()=>review([...p.args,"--publish"],env,host.request);
  for (const [field,bad] of [["head",p.base],["target",p.head],["status","closed"]]) {
    const original=host[field]; host[field]=bad;
    await assert.rejects(run,/changed|closed/i);
    host[field]=original;
  }
  await assert.rejects(review([...p.args,"--publish"],{},host.request),/TOKEN/);
  const stale=async (url,options)=>{
    if (url.includes("comments?")) host.head=p.base;
    return host.request(url,options);
  };
  await assert.rejects(review([...p.args,"--publish"],env,stale),/changed/i);
  assert.equal(host.changes.length,0);
  host.head=p.head; host.deny=true;
  await assert.rejects(run,e=>/403/.test(e.message) && !/PRIVATE_|simulated/.test(e.message));
  for (const [index,value] of [[3,"a/../b"],[5,"-1"],[7,"HEAD"],[9,"abc"]]) {
    await assert.rejects(review(p.args.with(index,value),env,()=>assert.fail()),/expected/i);
  }
});

test("paths stay inert, incomplete evidence remains visible and the comment is bounded",async t=>{
  const p=project(t);
  writeFileSync(join(p.root,"!bad`@team](file).js"),"const a = ;");
  for(let i=0;i<80;i++) writeFileSync(join(p.root,"x"+i+".js"),"debugger;");
  const head=p.commit();
  const result=await review(p.args.with(9,head),env,()=>assert.fail());
  assert.equal(result.code,2);
  assert.match(result.body,/Incomplete/);
  assert.match(result.body,/more/);
  assert.ok(result.body.includes("%60%40team%5D%28file%29.js"));
  assert.doesNotMatch(result.body,/`@team|\]\(file\)/);
  assert.ok(result.body.length<30000);
});

test("isolated acceptance results survive the PR summary",async t=>{
  const p=project(t);
  const result=await review([...p.args,"--spec",fixture("combined-reviews/alchemi.audit.json"),
    "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET],
    env,()=>assert.fail("offline"));
  assert.equal(result.code,1);
  assert.match(result.body,/BULK case 1/);
  assert.match(result.body,/SHIP case 1/);
  assert.match(result.body,/node:test.*passed/);
  assert.doesNotMatch(result.body,/subtotal|The \$4 unit price|PRIVATE_|simulated/);
});

test("the review explains when an edited test masked a regression",async t=>{
  const p=project(t);
  rmSync(join(p.root,"ignored.js"));
  cpSync(fixture("test-replay/base"),p.root,{recursive:true});
  const base=p.commit();
  cpSync(fixture("test-replay/change"),p.root,{recursive:true});
  const head=p.commit();
  const result=await review([...p.args.with(7,base).with(9,head),"--spec",fixture("test-replay/contract.json"),
    "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET],
    env,()=>assert.fail("offline"));
  assert.equal(result.code,1);
  assert.match(result.body,/same original tests failed twice/);
  assert.match(result.body,/test\/price\.test\.mjs/);
  assert.doesNotMatch(result.body,/bulk discount at ten|assert\.equal|PRIVATE_/);
});
