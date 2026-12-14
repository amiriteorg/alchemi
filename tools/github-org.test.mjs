import test from "node:test";
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {cpSync,existsSync,mkdirSync,mkdtempSync,readFileSync,rmSync,statSync,writeFileSync} from "node:fs";
import {join,resolve} from "node:path";
import {tmpdir} from "node:os";
import {organization} from "./github-org.mjs";
import {inspect,run} from "../crates/alchemi-cli/github-snapshot.mjs";

const env = {PATH:process.env.PATH,ALCHEMI_GITHUB_TOKEN:"fixture-only",GIT_DIR:"invalid"};
const org = ["--org","sample"];
const metadata = (id,name,flags={}) => ({
  id,name,full_name:"sample/"+name,archived:false,disabled:false,private:false,fork:false,...flags,
});
const repo = metadata(1,"store",{private:true});
const json = file=>JSON.parse(readFileSync(file,"utf8"));

function setup(t, repos=[repo]) {
  const parent = mkdtempSync(join(tmpdir(),"org-test-"));
  t.after(()=>rmSync(parent,{recursive:true,force:true}));
  const output = join(parent,"report");
  const requests = [];
  const commits = new Map();
  function commit(id,fixture) {
    const dir = join(parent,String(id));
    mkdirSync(dir);
    if (fixture==="docs") writeFileSync(join(dir,"README.md"),"Documentation only");
    else if (fixture) cpSync(resolve("fixtures",fixture),dir,{recursive:true});
    else {
      writeFileSync(join(dir,"index.js"),"export const price = 3;\n");
      writeFileSync(join(dir,"index.test.js"),'import {price} from "./index.js"; test("price",()=>expect(price).toBe(3));');
    }
    const git = (...args) => execFileSync("git",args,{cwd:dir,encoding:"utf8",
      env:{PATH:env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1"}}).trim();
    git("init","--quiet","--template=","--object-format=sha1");
    git("add",".");
    git("-c","user.name=Example","-c","user.email=demo@example.invalid","commit","-qm","fixture");
    commits.set(id,git("rev-parse","HEAD"));
    writeFileSync(join(dir,"uncommitted.js"),"test.only('ignored');");
  }
  async function request(url,options) {
    const u = new URL(url);
    assert.equal(u.origin,"https://api.github.com");
    assert.equal(options.method,"GET");
    assert.equal(options.redirect,"error");
    assert.equal(options.headers.Authorization,"Bearer fixture-only");
    requests.push(u.pathname);
    if (u.pathname==="/orgs/sample/repos") {
      const start = (Number(u.searchParams.get("page"))-1)*100;
      return Response.json(repos.slice(start,start+100));
    }
    const match = u.pathname.match(/^\/repositories\/(\d+)\/commits$/);
    if (!match) return new Response(null,{status:404});
    const sha = commits.get(Number(match[1]));
    return sha ? Response.json([{sha}]) : new Response(null,{status:409});
  }
  const snapshots = [];
  const analyze = input=>inspect(input,async(command,args,settings,timeout)=>{
    const {cwd,env:child} = settings;
    assert.equal(child.GIT_DIR,undefined);
    assert.equal(child.ALCHEMI_GITHUB_TOKEN,undefined);
    assert(!args.join(" ").includes(env.ALCHEMI_GITHUB_TOKEN));
    if (args.includes("fetch")) {
      assert.equal(command,"git");
      assert.equal(child.GIT_CONFIG_VALUE_0,"Authorization: Basic "+
        Buffer.from("x-access-token:fixture-only").toString("base64"));
      assert(args.includes("--depth=1") && args.includes("--no-recurse-submodules"));
      assert.equal(args.at(-2),"https://github.com/"+input.repository+".git");
      const source = repos.find(r=>r.full_name===input.repository);
      const local = [...args];
      local[local.length-2] = join(parent,String(source.id));
      return run(command,local,{cwd,env:{PATH:env.PATH,GIT_ALLOW_PROTOCOL:"file"}},timeout);
    }
    assert.equal(child.GIT_CONFIG_VALUE_0,undefined);
    if (command!=="git") {
      snapshots.push(cwd);
      assert(!existsSync(join(cwd,"index.js")) && !existsSync(join(cwd,"src")));
      assert.equal(args[0],"ci");
      assert(args.includes("--nightly") && args.includes(input.head));
    }
    return run(command,args,settings,timeout);
  });
  const call = (...flags)=>organization([...org,...flags,"--output",output],env,request,analyze);
  return {parent,output,requests,commits,commit,request,analyze,call,snapshots};
}

test("list paginates without fetching a repository and never follows supplied links",async t=>{
  const repos = Array.from({length:101},(_,i)=>metadata(i+1,"sample-"+i));
  const f = setup(t,repos);
  const result = await organization([...org,"--list"],env,f.request,assert.fail);
  assert.equal(JSON.parse(result.text).visible.length,101);
  assert.equal(f.requests.length,2);
  assert(!existsSync(f.output));
  await assert.rejects(f.call("--all"),/between 1 and 50/);
  assert(!existsSync(f.output));
});

test("one immutable snapshot per active project with independent evidence",async t=>{
  const f = setup(t,[repo,metadata(2,"clean"),metadata(3,"old",{archived:true}),
    metadata(4,"copy",{fork:true}),metadata(5,"hidden",{disabled:true})]);
  f.commit(1,"checkout");
  f.commit(2);
  const {code,text} = await f.call("--all");
  assert.equal(code,1);
  const report = json(join(f.output,"summary.json"));
  assert.equal(report.exitCode,1);
  assert.deepEqual(report.excluded.map(r=>r.excluded),["archived","fork","disabled"]);
  assert.deepEqual(report.repositories.map(r=>r.verdict),["blocked","no-new-findings"]);
  assert.equal(report.repositories[0].blockers,1);
  assert.equal(report.repositories[1].findings,0);
  assert.deepEqual(report.priorities[0],{rule:"alchemi.quality.focused-test",repositories:1,findings:1,blockers:1});
  assert.equal(f.snapshots.length,2);
  assert(f.snapshots.every(p=>!existsSync(p)));
  for (const [id,head] of f.commits) {
    const row = report.repositories[id-1];
    assert.equal(row.behavior,"unverified");
    assert.equal(row.head,head);
    const dir = join(f.output,"repo-"+id);
    assert.equal(json(join(dir,"review.json")).headCommit,head);
    assert.equal(json(join(dir,"review.sarif")).runs[0].properties.headCommit,head);
    assert(existsSync(join(f.output,row.digest)));
    assert(text.includes(row.digest));
  }
  assert.equal(statSync(f.output).mode & 0o077,0);
  assert.doesNotMatch(text+JSON.stringify(report),/fixture-only|checkout.test.js|test.only/);
  await assert.rejects(f.call("--all"),/EEXIST/);
  assert.equal(f.snapshots.length,2);
});

test("a short page with a next link stays on GitHub and a transient failure retries once",async()=>{
  let calls = 0;
  const result = await organization([...org,"--list"],env,async url=>{
    assert.equal(new URL(url).origin,"https://api.github.com");
    calls++;
    if (calls===1) return new Response(null,{status:503});
    if (calls===2) return Response.json([repo],{headers:{link:'<https://elsewhere.invalid/>; rel="next"'}});
    assert(url.endsWith("&page=2"));
    return Response.json([metadata(2,"shop")]);
  });
  assert.equal(calls,3);
  assert.equal(JSON.parse(result.text).visible.length,2);
});

test("two clean repositories finish with exit zero and no behavior claim",async t=>{
  const f = setup(t,[repo,metadata(2,"other"),metadata(3,"private-fork",{fork:true,private:true})]);
  f.commit(1); f.commit(2);
  const result = await f.call("--repo","other","--repo","store");
  assert.equal(result.code,0);
  const summary = json(join(f.output,"summary.json"));
  assert.deepEqual(summary.priorities,[]);
  assert(!JSON.stringify(summary).includes("private-fork"));
  assert(summary.repositories.every(r=>r.behavior==="unverified"));
});

test("a signal, absent executable or timeout cannot produce a clean run", async()=>{
  assert.equal(await run(process.execPath,["-e","setTimeout(()=>{},5000)"],{},30),null);
  await assert.rejects(run("/missing/alchemi",[],{},2000),/ENOENT/);
});

test("missing, empty and unsupported repos remain incomplete while later scans finish",async t=>{
  const f = setup(t,[repo,metadata(2,"empty"),metadata(3,"unsupported")]);
  f.commit(1,"checkout");
  f.commit(3,"docs");
  const {code} = await f.call("--repo","missing","--repo","empty","--repo","unsupported","--repo","STORE");
  assert.equal(code,2);
  const rows = json(join(f.output,"summary.json")).repositories;
  assert.deepEqual(rows.map(r=>r.error),["not-visible","revision","ci-bundle",undefined]);
  assert.equal(rows[3].verdict,"blocked");
  assert.equal(rows[2].findings,undefined);
});

test("refuse cross-owner, duplicate or incomplete discovery, invalid flags and paused jobs",async t=>{
  for (const list of [[{...repo,full_name:"other/store"}],[repo,repo],[{...repo,private:null}]]) {
    const f = setup(t,list);
    await assert.rejects(f.call("--all"),/Unexpected or duplicate/);
    assert(!existsSync(f.output));
  }
  const f = setup(t);
  for (const args of [["--repo",".."],["--repo","/x"],["--repo","a","--repo","A"],
    ["--all","--repo","store"],["--all","--contracts","/tmp"],["--repo","store","--docker-socket","/tmp/s"]]) {
    await assert.rejects(f.call(...args));
  }
  await assert.rejects(organization([...org,"--list"],{...env,ALCHEMI_PAUSED:"true"},assert.fail),/paused/);
  await assert.rejects(organization([...org,"--list"],{...env,ALCHEMI_GITHUB_TOKEN:""},assert.fail),/credential/);
  await assert.rejects(organization([...org,"--list"],env,async()=>new Response(null,{status:403})),/refused/);
  assert.equal(f.requests.length,0);
});

test("the summary counts a recurring check once per affected repository",async t=>{
  const f = setup(t,[repo,metadata(2,"other"),metadata(3,"bad-evidence")]);
  for (const id of [1,2,3]) f.commit(id,"checkout");
  const result = await organization([...org,"--all","--output",f.output],env,f.request,async input=>{
    const outcome = await f.analyze(input);
    if (input.repository==="sample/bad-evidence") {
      const path = join(input.output,"review.sarif");
      const sarif = json(path);
      sarif.runs[0].properties.behavior = "passed";
      writeFileSync(path,JSON.stringify(sarif));
    }
    return outcome;
  });
  const summary = json(join(f.output,"summary.json"));
  assert.equal(result.code,2);
  assert.equal(summary.repositories[2].error,"ci-bundle");
  assert.deepEqual(summary.priorities[0],{rule:"alchemi.quality.focused-test",repositories:2,findings:2,blockers:2});
});

test("refuse an unrelated commit even with a green review and preserve failed downloads",async t=>{
  const f = setup(t,[repo,metadata(2,"other")]);
  f.commit(1); f.commit(2);
  const result = await organization([...org,"--all","--output",f.output],env,f.request,async input=>{
    if (input.repository==="sample/other") return {error:"download"};
    const run = await f.analyze(input);
    const path = join(input.output,"review.json");
    writeFileSync(path,JSON.stringify({...json(path),headCommit:"0".repeat(40)}));
    return run;
  });
  assert.equal(result.code,2);
  assert.deepEqual(json(join(f.output,"summary.json")).repositories.map(r=>r.error),["ci-bundle","download"]);
});

test("missing contract cannot silently downgrade an execution request",async t=>{
  const f = setup(t);
  const result = await f.call("--repo","store","--contracts",f.parent,
    "--sandbox-image","sha256:"+"a".repeat(64),"--docker-socket","/tmp/unused");
  assert.equal(result.code,2);
  assert.equal(json(join(f.output,"summary.json")).repositories[0].error,"contract");
  assert.equal(f.snapshots.length,0);
});

test("nightly contract reproduces the $50 failure in two independent guests",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f = setup(t);
    f.commit(1,"audit-store");
    cpSync("fixtures/audit-store/alchemi.audit.json",join(f.parent,"store.json"));
    const {code} = await f.call("--repo","store","--contracts",f.parent,
      "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
    const row = json(join(f.output,"summary.json")).repositories[0];
    assert.equal(code,1,JSON.stringify(row));
    assert.equal(row.behavior,"failed");
    const pair = json(join(f.output,"repo-1/review.json")).comparison;
    assert.equal(pair.current.outcomes["POST-2 case 1"],"failed");
    assert.deepEqual(pair.current.outcomes,pair.baseline.outcomes);
  });
