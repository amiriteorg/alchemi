import {createHash} from "node:crypto";
import {checkProject,outcomes} from "./autopilot-checks.mjs";
import test from "node:test";
import assert from "node:assert/strict";
import {execFileSync,spawnSync} from "node:child_process";
import {chmodSync,cpSync,existsSync,mkdirSync,mkdtempSync,readFileSync,readlinkSync,
  realpathSync,renameSync,rmSync,statSync,symlinkSync,writeFileSync} from "node:fs";
import {createRequire} from "node:module";
import {join,resolve} from "node:path";
import {tmpdir} from "node:os";
import {item} from "./agent-brief.mjs";
import {organization} from "./github-org.mjs";
import {inspect,run} from "../crates/alchemi-cli/github-snapshot.mjs";

const env = {PATH:process.env.PATH,ALCHEMI_GITHUB_TOKEN:"fixture-only",GIT_DIR:"invalid"};
const org = ["--org","sample"];
const metadata = (id,name,flags={}) => ({
  id,name,full_name:"sample/"+name,archived:false,disabled:false,private:false,fork:false,...flags,
});
const repo = metadata(1,"store",{private:true});
const json = file=>JSON.parse(readFileSync(file,"utf8"));

function setup(t, repos=[repo], authenticated=true) {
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
    git(id,"init","--quiet","--template=","--object-format=sha1");
    git(id,"add",".");
    save(id);
    writeFileSync(join(dir,"uncommitted.js"),"test.only('ignored');");
  }
  function git(id,...args) {
    return execFileSync("git",args,{cwd:join(parent,String(id)),encoding:"utf8",
      env:{PATH:env.PATH,GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1"}}).trim();
  }
  function save(id) {
    git(id,"-c","user.name=Example","-c","user.email=demo@example.invalid","commit","-qm","fixture");
    commits.set(id,git(id,"rev-parse","HEAD"));
  }
  function change(id,file,source) {
    const path = join(parent,String(id),file);
    if (source===null) rmSync(path);
    else writeFileSync(path,source);
    git(id,"add","--",file);
    save(id);
  }
  async function request(url,options) {
    const u = new URL(url);
    assert.equal(u.origin,"https://api.github.com");
    assert.equal(options.method,"GET");
    assert.equal(options.redirect,"error");
    assert.equal(options.headers.Authorization,authenticated?"Bearer fixture-only":undefined);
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
  const analyze = input=>inspect(input,async(command,args,settings,timeout,stdout)=>{
    const {cwd,env:child} = settings;
    assert.equal(child.GIT_DIR,undefined);
    assert.equal(child.ALCHEMI_GITHUB_TOKEN,undefined);
    assert(!args.join(" ").includes(env.ALCHEMI_GITHUB_TOKEN));
    if (args.includes("fetch")) {
      assert.equal(command,"git");
      assert.equal(child.GIT_CONFIG_VALUE_0,authenticated?"Authorization: Basic "+
        Buffer.from("x-access-token:fixture-only").toString("base64"):undefined);
      assert(args.includes("--depth=1") && args.includes("--no-recurse-submodules"));
      assert.equal(args.at(-2),"https://github.com/"+input.repository+".git");
      assert([input.head,input.base].includes(args.at(-1)));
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
      assert.equal(args[args.indexOf("--head")+1],input.head);
      if (args.includes("--base")) {
        assert(input.base && !args.includes("--nightly"));
        assert.equal(args[args.indexOf("--base")+1],input.base);
      } else assert(args.includes("--nightly"));
    }
    return run(command,args,settings,timeout,stdout);
  });
  const call = (...flags)=>organization([...org,...flags,"--output",output],env,request,analyze);
  const prior = join(parent,"prior");
  const since = ["--since",join(prior,"summary.json")];
  const first = (...flags)=>organization([...org,...flags,"--output",prior],env,request,analyze);
  return {parent,output,requests,commits,commit,change,request,analyze,call,snapshots,first,since};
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

test("Rust guard advice keeps a conditional return separate from a runtime observation",async t=>{
  const f=setup(t);
  f.commit(1);
  await f.first("--repo","store");
  f.change(1,"device.rs",`#[test] fn PRIVATE_render() -> Result<(), Error> {
    let Some(device) = PRIVATE_device()? else { return Ok(()) };
    if render(device) != expected() { return Err(mismatch()); }
    Ok(())
  }`);
  const {code,text}=await f.call("--repo","store",...f.since);
  const brief=json(join(f.output,"agents/store.json"));
  assert.equal(code,1,text);
  assert.equal(brief.verdict,"review");
  assert.equal(brief.findings,1);
  assert.equal(brief.newFindings,1);
  assert.equal(brief.blockers,0);
  assert.equal(brief.behavior,"unverified");
  assert.equal(brief.verifiedPatch,false);
  assert.deepEqual(brief.tasks,[item({rule:"testing.early-success",priority:"review",file:"device.rs",line:2},"new")]);
  assert.match(brief.tasks[0].verify,/both paths/);
  assert.doesNotMatch(JSON.stringify({brief,text}),/PRIVATE_|return Ok|mismatch/);
});

test("Rust measurement warnings reach inventory and change briefs without test source",async t=>{
  const f=setup(t);
  f.commit(1);
  await f.first("--repo","store");
  f.change(1,"metric.rs",`#[test] fn PRIVATE_metric() {
    let a = read().expect("PRIVATE_error");
    change();
    let b = read().unwrap_or(0);
    assert!(a - b >= 2);
  }`);
  const {code,text}=await f.call("--repo","store",...f.since);
  const brief=json(join(f.output,"agents/store.json"));
  assert.equal(code,1,text);
  assert.equal(brief.verdict,"review");
  assert.equal(brief.comparison,"review");
  assert.equal(brief.findings,1);
  assert.equal(brief.newFindings,1);
  assert.equal(brief.blockers,0);
  assert.equal(brief.behavior,"unverified");
  assert.equal(brief.verifiedPatch,false);
  assert.deepEqual(brief.tasks,[item({rule:"testing.zero-fallback",priority:"review",file:"metric.rs",line:4},"new")]);
  assert.match(brief.tasks[0].verify,/second read/);
  assert.doesNotMatch(JSON.stringify({brief,text}),/PRIVATE_|unwrap_or/);
});

test("focused Jest aliases block both reviews and provide private agent guidance",async t=>{
  const f=setup(t);
  f.commit(1);
  await f.first("--repo","store");
  f.change(1,"prices.test.js",`import { fit as PRIVATE_run } from "@jest/globals";
PRIVATE_run.each([1])("PRIVATE_price", run);`);
  const {code,text}=await f.call("--repo","store",...f.since);
  const brief=json(join(f.output,"agents/store.json"));
  assert.equal(code,1,text);
  assert.equal(brief.verdict,"blocked");
  assert.equal(brief.comparison,"blocked");
  assert.equal(brief.blockers,1);
  assert.equal(brief.newFindings,1);
  assert.equal(brief.behavior,"unverified");
  assert.equal(brief.verifiedPatch,false);
  assert.deepEqual(brief.tasks,[item({rule:"alchemi.quality.focused-test",priority:"blocker",file:"prices.test.js",line:2},"new")]);
  assert.match(brief.tasks[0].suggestion,/fit and fdescribe/);
  assert.match(brief.tasks[0].verify,/complete suite/);
  assert.doesNotMatch(JSON.stringify({brief,text}),/PRIVATE_|@jest/);
});

test("web snapshot shortcuts reach both reviews with fixed agent guidance",async t=>{
  const f=setup(t);
  f.commit(1);
  await f.first("--repo","store");
  f.change(1,"save.test.ts",`function PRIVATE_check(oldText:string, newText:string) {
    if (newText === oldText) return "unchanged";
    const oldData=JSON.parse(oldText);
    const newData=JSON.parse(newText);
    return newData.version===oldData.version+1;
  }`);
  const {code,text}=await f.call("--repo","store",...f.since);
  const brief=json(join(f.output,"agents/store.json"));
  assert.equal(code,1,text);
  assert.equal(brief.verdict,"review");
  assert.equal(brief.comparison,"review");
  assert.equal(brief.findings,1);
  assert.equal(brief.newFindings,1);
  assert.equal(brief.blockers,0);
  assert.equal(brief.behavior,"unverified");
  assert.deepEqual(brief.tasks,[item({rule:"testing.unchecked-snapshot",priority:"review",file:"save.test.ts",line:2},"new")]);
  assert.match(brief.tasks[0].verify,/identically malformed/);
  assert.doesNotMatch(JSON.stringify({brief,text}),/PRIVATE_|oldText|newText|JSON\.parse/);
});

test("compare pinned commits even when the number of findings stays flat",async t=>{
  const f = setup(t);
  f.commit(1);
  f.change(1,"index.test.js","debugger;\nimport './index.js';\n");
  const base = f.commits.get(1);
  await f.first("--all");
  const prior = json(f.since[1]);
  assert.equal(prior.repositories[0].findings,1);
  // Saved totals are neither evidence nor instructions for the next run.
  prior.repositories[0].findings=500;
  prior.repositories[0].digest="/unused";
  writeFileSync(f.since[1],JSON.stringify(prior));
  f.change(1,"index.test.js","test.only('sample',run);\nimport './index.js';\n");
  const {code,text} = await f.call("--all",...f.since);
  const summary = json(join(f.output,"summary.json"));
  const [row] = summary.repositories;
  assert.equal(code,1,text);
  assert.equal(row.base,base);
  assert.equal(row.head,f.commits.get(1));
  assert.equal(row.findings,1);
  assert.equal(row.changes.verdict,"blocked");
  assert.equal(row.changes.findings,1);
  assert.equal(row.changes.blockers,1);
  assert.equal(row.changes.resolved,1);
  assert.equal(row.changes.behavior,"unverified");
  assert.equal(row.changes.digest,"repo-1/changes/digest.md");
  assert(text.includes(row.changes.digest));
  assert.doesNotMatch(text,/index.test|fixture-only|unused/);
  const detail = json(join(f.output,"repo-1/changes/review.json"));
  assert.equal(detail.baseCommit,base);
  assert.equal(detail.headCommit,row.head);
  assert.equal(detail.findings[0].rule,"alchemi.quality.focused-test");
  assert.equal(f.snapshots.length,3);
  assert(f.snapshots.every(p=>!existsSync(p)));
});

test("unchanged commits retain existing blockers and docs-only commits retain their inventory",async t=>{
  const f = setup(t,[repo,metadata(2,"docs")]);
  f.commit(1,"checkout"); f.commit(2,"checkout");
  await f.first("--all");
  f.change(2,"README.md","New documentation");
  const {code,text} = await f.call("--all",...f.since);
  const summary = json(join(f.output,"summary.json"));
  const [same,docs] = summary.repositories;
  assert.equal(code,1,text);
  assert.equal(summary.changes.exitCode,0);
  assert.equal(same.verdict,"blocked");
  assert.deepEqual(same.changes,{verdict:"unchanged"});
  assert.equal(docs.changes.inputs,0);
  assert.equal(docs.changes.existing,1);
  assert.equal(docs.changes.findings,0);
  assert.equal(docs.verdict,"blocked");
  assert.match(text,/1 unchanged/);
  assert.equal(f.snapshots.length,5);
});

test("deleted tests are reported even when the current snapshot has no blockers",async t=>{
  const f = setup(t);
  f.commit(1);
  await f.first("--repo","store");
  f.change(1,"index.test.js",null);
  const {code,text} = await f.call("--repo","STORE",...f.since);
  const [row] = json(join(f.output,"summary.json")).repositories;
  assert.equal(code,1,text);
  assert.equal(row.blockers,0);
  assert(row.changes.rules.some(r=>r.rule==="change.removed-test"));
  assert.equal(row.changes.inputs,1);
});

test("replaced, missing and newly visible projects cannot silently pass",async t=>{
  const repos=[repo,metadata(2,"gone")];
  const f = setup(t,repos);
  f.commit(1); f.commit(2);
  await f.first("--all");
  repos.splice(0,2,metadata(3,"store"),metadata(4,"new"));
  f.commit(3); f.commit(4);
  const {code} = await f.call("--all",...f.since);
  const summary = json(join(f.output,"summary.json"));
  assert.equal(code,2);
  assert.equal(summary.changes.missing,2);
  assert(summary.repositories.every(r=>!r.base && r.verdict==="no-new-findings" &&
    r.changes.error==="no-matching-pin"));
  assert.equal(f.snapshots.length,4);
});

test("both disposable Git fetches leave no background maintenance racing cleanup",async()=>{
  const head="a".repeat(40),base="b".repeat(40),fetches=[];
  let directory;
  const result=await inspect({repository:"sample/store",head,base,env:{PATH:process.env.PATH},
    selected:({cwd})=>{directory=cwd;return "planned";}},async(command,args)=>{
    assert.equal(command,"git");
    if (args.includes("fetch")) fetches.push(args);
    return 0;
  });
  assert.equal(result,"planned");
  assert.equal(existsSync(directory),false);
  assert.deepEqual(fetches.map(args=>args.at(-1)),[head,base]);
  for (const args of fetches) assert(args.includes("--no-auto-maintenance"));
});

test("invalid baseline metadata fails before transport",async t=>{
  const f = setup(t);
  const path = join(f.parent,"bad.json");
  const good = {version:1,org:"sample",selection:"named",repositories:[{name:"store",id:1,head:"a".repeat(40)}]};
  const row = good.repositories[0];
  for (const change of [{org:"other"},{version:2},{repositories:[]},
    {repositories:[{...row,head:"--upload-pack"}]}, {repositories:[{...row,head:"0".repeat(40)}]},
    {repositories:[row,{...row,id:2,name:"STORE"}]}, {repositories:[row,{...row,name:"second"}]}]) {
    writeFileSync(path,JSON.stringify({...good,...change}));
    await assert.rejects(f.call("--all","--since",path));
  }
  await assert.rejects(organization([...org,"--list","--since",path],env,assert.fail));
  assert.equal(f.requests.length,0);
  assert(!existsSync(f.output));
  await assert.rejects(inspect({repository:"sample/store",head:row.head,base:"--bad"},assert.fail),/Invalid snapshot/);
});

test("an unavailable base keeps the current findings and a failed comparison",async t=>{
  const f = setup(t);
  f.commit(1,"checkout");
  await f.first("--all");
  const summary=json(f.since[1]);
  summary.repositories[0].head="b".repeat(40);
  writeFileSync(f.since[1],JSON.stringify(summary));
  const {code} = await f.call("--all",...f.since);
  assert.equal(code,2);
  const [row] = json(join(f.output,"summary.json")).repositories;
  assert.equal(row.changes.error,"base-download");
  assert.equal(row.blockers,1);
  assert(existsSync(join(f.output,row.digest)));
});

test("reject mismatched comparison commits, scope and snapshot without losing the full review",async t=>{
  const f = setup(t);
  f.commit(1);
  await f.first("--all");
  f.change(1,"index.js","export const price = 6;\n");
  for (const [i,change] of [
    (r,s)=>s.runs[0].properties.baseCommit=r.headCommit,
    (r,s)=>s.runs[0].properties.scope="Nightly",
    r=>r.snapshotId="d".repeat(64),
    r=>r.headCommit=r.baseCommit,
  ].entries()) {
    const output = f.output+i;
    const result = await organization([...org,"--all",...f.since,"--output",output],env,f.request,async input=>{
      const outcome = await f.analyze(input);
      const path=join(input.output,"changes","review.");
      const r=json(path+"json"),s=json(path+"sarif");
      change(r,s);
      writeFileSync(path+"json",JSON.stringify(r));
      writeFileSync(path+"sarif",JSON.stringify(s));
      return outcome;
    });
    const [row] = json(join(output,"summary.json")).repositories;
    assert.equal(result.code,2);
    assert.equal(row.verdict,"no-new-findings");
    assert.equal(row.changes.error,"comparison-bundle");
  }
});

test("distinguish a fixed acceptance case in independent pinned guests",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f = setup(t);
    f.commit(1,"audit-store");
    await f.first("--repo","store");
    f.change(1,"src/postage.mjs","export function postage(subtotal) { return subtotal >= 50 ? 0 : 5; }\n");
    cpSync("fixtures/audit-store/alchemi.audit.json",join(f.parent,"store.json"));
    const {text} = await f.call("--repo","store",...f.since,"--contracts",f.parent,
      "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
    const [row] = json(join(f.output,"summary.json")).repositories;
    assert.equal(row.behavior,"passed",text);
    assert.equal(row.changes.behavior,"passed",text);
    assert.equal(row.changes.regressions,0);
    assert.equal(row.changes.fixed,1);
    const pair = json(join(f.output,"repo-1/changes/review.json")).comparison;
    assert.deepEqual(pair.fixed,["POST-2 case 1"]);
  });

test("user accounts select owned repositories and verify the owner on every response",async t=>{
  const f=setup(t);
  f.commit(1);
  const flags=["--user","sample","--list"];
  for (const [token,path] of [[undefined,"/users/sample/repos"],["operator","/user/repos"]]) {
    const {text}=await organization(flags,{ALCHEMI_GITHUB_TOKEN:token},async (url,options)=>{
      const u=new URL(url);
      assert.equal(u.pathname,path);
      assert.equal(u.searchParams.get(token?"affiliation":"type"),"owner");
      assert.equal(options.headers.Authorization,token?"Bearer operator":undefined);
      return Response.json([repo]);
    },assert.fail);
    assert.equal(JSON.parse(text).user,"sample");
  }
  await assert.rejects(organization([...flags,...org],env,assert.fail));
  await assert.rejects(organization(flags,env,async()=>Response.json([{...repo,full_name:"other/store"}])),/Unexpected/);
  const run=await organization(["--user","sample","--all","--output",f.output],env,
    (url,options)=>new URL(url).pathname==="/user/repos"?Response.json([repo]):f.request(url,options),f.analyze);
  assert.equal(run.code,0);
  assert.equal(json(join(f.output,"summary.json")).user,"sample");
  await assert.rejects(organization([...org,"--all","--since",join(f.output,"summary.json"),
    "--output",f.parent],env,assert.fail),/previous summary/);
});

test("inbox briefs are pinned to commits and stale or dirty checkouts are flagged",async t=>{
  const f=setup(t);
  f.commit(1,"checkout");
  await f.first("--all");
  f.change(1,"extra.js","debugger;\n");
  await f.call("--all",...f.since);
  const path=join(f.output,"agents/store.json");
  const b=json(path);
  assert.equal(b.head,f.commits.get(1));
  assert.equal(b.tasks[0].priority,"blocker");
  assert(b.tasks.some(f=>f.scope==="new" && f.file==="extra.js"));
  assert(b.tasks.some(f=>f.rule==="alchemi.quality.focused-test"));
  assert.equal(b.verifiedPatch,false);
  assert(!readFileSync(join(f.output,"agents/store.md"),"utf8").includes("fixture-only"));
  assert.equal(statSync(path).mode & 0o077,0);
  const cwd=join(f.parent,"1");
  execFileSync("git",["remote","add","origin","git@github.com:sample/store.git"],{cwd});
  const inbox=()=>execFileSync(resolve("tools/alchemi-inbox"),["--directory",f.output,"--json"],{cwd,encoding:"utf8"});
  assert.throws(inbox,e=>e.status===2 && /Local edits/.test(e.stdout));
  rmSync(join(cwd,"uncommitted.js"));
  assert.deepEqual(JSON.parse(inbox()).warnings,[]);
  for (const [field,value] of [["head","a".repeat(40)],["generatedAt","2020-01-01T10:00:00Z"]]) {
    writeFileSync(path,JSON.stringify({...b,[field]:value}));
    assert.throws(inbox,e=>e.status===2 && JSON.parse(e.stdout).warnings.length>0);
  }
  writeFileSync(path,JSON.stringify({...b,repository:"other/store"}));
  assert.throws(inbox,e=>e.status===1 && !e.stdout);
});

function scheduled(t) {
  const f=setup(t);
  const root=join(f.parent,".local/share/alchemi/sample");
  const report="scan-"+Date.now()+"-"+"a".repeat(36);
  const dir=join(root,report);
  mkdirSync(dir,{recursive:true,mode:0o700});
  symlinkSync(report,join(root,"latest"));
  const file=join(f.parent,".local/share/alchemi-tests/sample/store.json");
  const contract=resolve("fixtures/audit-store/alchemi.audit.json");
  const digest=createHash("sha256").update(readFileSync(contract)).digest("hex");
  const flags=["--repo","sample/store","--id","1","--contract",contract,"--sha256",digest,
    "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE??"sha256:"+"c".repeat(64),
    "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET??"/tmp/unused"];
  const pin=(row={},offset=0)=>{
    writeFileSync(join(root,"status.json"),JSON.stringify({state:"incomplete",report,
      finishedAt:new Date(Date.now()+offset).toISOString()}));
    writeFileSync(join(dir,"summary.json"),JSON.stringify({version:1,user:"Sample",
      repositories:[{name:"Store",id:1,head:f.commits.get(1)??"a".repeat(40),verdict:"review",...row}]}));
  };
  const inbox=()=>spawnSync("tools/alchemi-inbox",["--repo","sample/store","--tests","--json"],
    {env:{PATH:env.PATH,HOME:f.parent},encoding:"utf8"});
  pin();
  return {...f,file,flags,pin,inbox,dir,check:(run=assert.fail,args=flags)=>checkProject(args,f.parent,run)};
}

test("scheduled checks refuse missing, stale, incomplete and replaced targets before execution",async t=>{
  const f=scheduled(t);
  let calls=0;
  const unexpected=()=>{calls++; throw Error("must not run");};
  for (const [row,offset] of [[{id:2}],[{name:"another"}],[{verdict:"incomplete"}],[{head:"0".repeat(40)}],[{},-7201000]]) {
    f.pin(row,offset);
    assert.equal((await f.check(unexpected)).stage,"inventory");
  }
  f.pin();
  const wrong=[...f.flags];
  wrong[7]="b".repeat(64);
  writeFileSync(f.file,JSON.stringify({behavior:"passed"}));
  assert.equal((await f.check(unexpected,wrong)).stage,"contract");
  assert.equal(f.inbox().status,2);
  assert.equal(json(f.file).behavior,"unverified");
  assert.equal((await f.check(unexpected,[...f.flags,"--repo","sample/store"])).stage,"configuration");
  await assert.rejects(f.check(unexpected,[...f.flags,"--all"]));
  assert.equal(calls,0);
});

test("only matching, nonempty outcomes can pass and only safe labels reach agents",()=>{
  const snapshotId="a".repeat(64);
  const a={snapshotId,outcomes:{"A case 1":"passed"},checks:{}};
  const summarize=(b,base=a)=>outcomes({snapshotId,baselineId:snapshotId,behavior:"passed",
    comparison:{baseline:base,current:b,suiteChanged:false}});
  assert.equal(summarize(a).total,1);
  assert.throws(()=>summarize({...a,skippedTests:1}));
  assert.throws(()=>summarize({...a,outcomes:{"A case 1":"failed"}}));
  for (const values of [{},{"A case 1":"unverified"},{"A case 1":"failed"}]) {
    const b={...a,outcomes:values};
    assert.throws(()=>summarize(b,b));
  }
  const b={...a,outcomes:{"unsafe\nmessage":"passed"}};
  assert.deepEqual(summarize(b,b).passed,["other"]);
});

test("scheduled checks use one immutable snapshot and invalidate results during execution",async t=>{
  const f=scheduled(t);
  f.commit(1);
  f.pin();
  let calls=0;
  const simulate=async input=>{
    calls++;
    assert.deepEqual(input.env,{PATH:env.PATH});
    assert.equal(f.inbox().status,2);
    assert.equal(json(f.file).stage,"running");
    await assert.rejects(f.check(),{code:"EEXIST"});
    assert.notEqual(input.runtime.spec,f.flags[5]);
    assert.deepEqual(readFileSync(input.runtime.spec),readFileSync(f.flags[5]));
    const result=await f.analyze({...input,env,runtime:undefined});
    const report=join(input.output,"review.json"),sarif=join(input.output,"review.sarif");
    const r=json(report),s=json(sarif);
    const run={snapshotId:r.snapshotId,outcomes:{"A case 1":"passed"},checks:{}};
    r.comparison={baseline:run,current:run,image:input.runtime.image,suiteChanged:false};
    r.behavior=s.runs[0].properties.behavior="passed";
    writeFileSync(report,JSON.stringify(r));
    writeFileSync(sarif,JSON.stringify(s));
    return result;
  };
  assert.equal((await f.check(simulate)).behavior,"passed");
  assert.equal(calls,1);
  assert.equal(f.inbox().status,0);
  const record=json(f.file);
  const cwd=join(f.parent,"1");
  execFileSync("git",["remote","add","origin","https://github.com/sample/store"],{cwd});
  const local=()=>spawnSync(resolve("tools/alchemi-inbox"),["--tests","--json"],
    {cwd,env:{PATH:env.PATH,HOME:f.parent},encoding:"utf8"});
  assert.equal(local().status,2);
  rmSync(join(cwd,"uncommitted.js"));
  assert.equal(local().status,0);
  writeFileSync(f.file,JSON.stringify({...record,head:"b".repeat(40)}));
  assert.equal(local().status,2);
  writeFileSync(f.file,JSON.stringify({...record,reviewedAt:"2020-01-01T00:00:00Z"}));
  assert.equal(f.inbox().status,2);
  writeFileSync(f.file,JSON.stringify({...record,total:0}));
  assert.equal(f.inbox().status,1);
  const moved=await f.check(async input=>{
    const result=await simulate(input);
    f.pin({head:"b".repeat(40)});
    return result;
  });
  assert.equal(moved.stage,"evidence");
  assert.equal(f.inbox().status,2);
});

test("scheduled store failure reaches the test inbox independently of static advice",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=scheduled(t);
    f.commit(1,"audit-store");
    f.pin();
    const result=await f.check(input=>f.analyze({...input,env}));
    assert.equal(result.behavior,"failed",JSON.stringify(result));
    assert.deepEqual(result.failures,["POST-2 case 1"]);
    assert.equal(result.head,f.commits.get(1));
    const reply=f.inbox();
    assert.equal(reply.status,3);
    assert.deepEqual(JSON.parse(reply.stdout).failures,result.failures);
    assert.doesNotMatch(reply.stdout,/cart.mjs|fixture-only|Orders below/);
  });

test("nightly tool evidence requires matching failed scripts and preserves all failure counts",t=>{
  const f=scheduled(t);
  const snapshotId="a".repeat(64);
  const cases=Object.fromEntries(Array.from({length:14},(_,i)=>["A case "+(i+1),"failed"]));
  const run={snapshotId,outcomes:cases,checks:{typecheck:"failed",build:"passed"}};
  const result=missingTools=>outcomes({snapshotId,baselineId:snapshotId,behavior:"failed",missingTools,
    comparison:{baseline:run,current:run,suiteChanged:false}});
  const summary=result({typecheck:"tsc"});
  assert.equal(summary.total,16);
  assert.equal(summary.failed,15);
  assert.equal(summary.failures.length,12);
  assert.equal(summary.failures[0],"project typecheck");
  assert.deepEqual(summary.missingTools,{typecheck:"tsc"});
  for (const invalid of [{typecheck:"private"},{build:"vite"},{test:"vitest"},{},[]]) {
    assert.throws(()=>result(invalid));
  }
  const path=join(f.parent,".local/share/alchemi-tests/sample");
  mkdirSync(path,{recursive:true});
  const generatedAt=new Date().toISOString();
  const record={version:1,kind:"contract",repository:"sample/store",id:1,head:"a".repeat(40),
    image:"sha256:"+"b".repeat(64),contractSha256:"c".repeat(64),generatedAt,reviewedAt:generatedAt,
    ...summary,total:2,failed:1,failures:["project typecheck"]};
  writeFileSync(f.file,JSON.stringify(record));
  assert.equal(f.inbox().status,3);
  const text=spawnSync("tools/alchemi-inbox",["--repo","sample/store","--tests"],
    {env:{PATH:env.PATH,HOME:f.parent},encoding:"utf8"});
  assert.equal(text.status,3);
  assert.match(text.stdout,/tsc was absent from PATH in two clean guests/);
  assert.doesNotMatch(text.stdout,/failed contract cases/);
  writeFileSync(f.file,JSON.stringify({...record,missingTools:{build:"vite"}}));
  assert.equal(f.inbox().status,1);
});

test("workspace drift is scoped to the attempted scan and never substitutes for results",async t=>{
  const f=scheduled(t);
  const plan=join(f.parent,"plan.json"),bytes=JSON.stringify({files:[{},{}]});
  writeFileSync(plan,bytes);
  const flags=["--workspace",plan,"--workspace-sha256",createHash("sha256").update(bytes).digest("hex")];
  const run=(value,code=2,rotate=false)=>async ({runtime})=>{
    writeFileSync(runtime.diagnostics,JSON.stringify(value));
    if (rotate) f.pin({head:"b".repeat(40)});
    return {code};
  };
  const expected={workspaceDrift:{changed:1,total:2}};
  const check=fn=>f.check(fn,[...f.flags,...flags]);
  const result=await check(run(expected));
  assert.equal(result.workspaceDrift.attemptedHead,"a".repeat(40));
  assert.equal(result.head,null);
  assert.equal(f.inbox().status,2);
  assert.match(f.inbox().stdout,/1 of 2/);
  const drift=result.workspaceDrift;
  for (const change of [{stage:"running"},{behavior:"passed"},{foo:"PRIVATE"},...[
    {changed:0},{total:1001},{changed:3},{changed:true},{attemptedHead:"PRIVATE"},{workspaceSha256:null},
    {reviewedAt:"2026-01-01T00:00:00.000ZPRIVATE"},{pull:{}},{advice:"PRIVATE"}
  ].map(change=>({workspaceDrift:{...drift,...change}}))]) {
    writeFileSync(f.file,JSON.stringify({...result,...change}));
    const reply=f.inbox();
    assert.equal(reply.status,1);
    assert.equal(reply.stdout,"");
  }
  const tamper=async input=>{
    writeFileSync(input.runtime.workspace,JSON.stringify({files:[{},{}],extra:true}));
    return run(expected)(input);
  };
  for(const fn of [tamper,run({...expected,private:"PRIVATE"}),run({workspaceDrift:{changed:1,total:3}}),
    run({workspaceDrift:{...expected.workspaceDrift,advice:"PRIVATE"}}),run(expected,1),run(expected,null),
    async()=>{throw Error("PRIVATE");},run(expected,2,true)]) {
    const rejected=await check(fn);
    assert.equal(rejected.behavior,"unverified");
    assert.equal(rejected.workspaceDrift,undefined);
    assert.equal(f.inbox().status,2);
    assert.doesNotMatch(f.inbox().stdout,/PRIVATE/);
  }
  const pr=await scheduledPull(t);
  const failed=await pr.check(run(expected),[...pr.flags(),...flags]);
  assert.equal(failed.stage,"review");
  assert.equal(failed.workspaceDrift.pull.number,4);
  const read=()=>pr.inbox("--pr","4","--json");
  assert.equal(read().status,2);
  assert.match(read().stdout,/1 of 2/);
  writeFileSync(pr.brief,JSON.stringify({...json(pr.brief),generatedAt:"2001-01-01T00:00:00.000Z"}));
  assert.equal(read().status,1);
});

test("scheduled workspaces require an independent pin and matching report",async t=>{
  const f=scheduled(t);
  f.commit(1);
  f.pin();
  const file=join(f.parent,"plan.json"),bytes='{"version":1}';
  writeFileSync(file,bytes);
  const digest=createHash("sha256").update(bytes).digest("hex");
  const flags=[...f.flags,"--workspace",file,"--workspace-sha256",digest];
  let calls=0;
  const simulate=async input=>{
    calls++;
    assert.notEqual(input.runtime.workspace,file);
    assert.equal(readFileSync(input.runtime.workspace,"utf8"),bytes);
    assert.equal(statSync(input.runtime.workspace).mode & 0o777,0o600);
    const result=await f.analyze({...input,env,runtime:undefined});
    const report=join(input.output,"review.json"),sarif=join(input.output,"review.sarif");
    const r=json(report),s=json(sarif);
    const run={snapshotId:r.snapshotId,outcomes:{"A case 1":"passed"},checks:{test:"passed"}};
    r.comparison={baseline:run,current:run,image:input.runtime.image,suiteChanged:false};
    r.behavior=s.runs[0].properties.behavior="passed";
    if (calls===2) r.workspaceSha256=digest;
    writeFileSync(report,JSON.stringify(r));
    writeFileSync(sarif,JSON.stringify(s));
    return result;
  };
  assert.equal((await f.check(simulate,flags.slice(0,-2))).stage,"configuration");
  assert.equal((await f.check(simulate,[...flags.slice(0,-1),"a".repeat(64)])).stage,"workspace");
  assert.equal(f.inbox().status,2);
  assert.equal(calls,0);
  assert.equal((await f.check(simulate,flags)).stage,"evidence");
  const result=await f.check(simulate,flags);
  assert.equal(result.behavior,"passed");
  assert.equal(result.workspaceSha256,digest);
  assert.equal(JSON.parse(f.inbox().stdout).workspaceSha256,digest);
  writeFileSync(f.file,JSON.stringify({...result,workspaceSha256:"invalid"}));
  assert.equal(f.inbox().status,1);
});

test("nightly workspace stages see pinned Git inputs, cases retain the original snapshot",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=scheduled(t);
    f.commit(1,"audit-store");
    const root=join(f.parent,"1");
    const pkg=JSON.stringify({scripts:{
      test:"test -d node_modules && test -x /fixtures && grep -q PRIVATE_fixture data.sql && test -f nested/package.json",
      typecheck:"test -f bun.lock && test ! -f uncommitted.js && test ! -f unrelated.sql"
    }});
    const source=readFileSync(join(root,"src/cart.mjs"),"utf8");
    f.change(1,"src/cart.mjs",'import {existsSync} from "node:fs"; if (existsSync("data.sql")) throw Error();\n'+source);
    mkdirSync(join(root,"nested"));
    const inputs={"package.json":pkg,"nested/package.json":"{}","bun.lock":"{}","data.sql":"PRIVATE_fixture"};
    const files=Object.entries(inputs).map(([path,data])=>{
      f.change(1,path,data);
      return {path,sha256:createHash("sha256").update(data).digest("hex")};
    });
    f.change(1,"unrelated.sql","other");
    f.pin();
    writeFileSync(join(root,"data.sql"),"uncommitted");
    const file=join(f.parent,"workspace.json");
    const plan=JSON.stringify({version:1,image:process.env.ALCHEMI_SANDBOX_IMAGE,files});
    writeFileSync(file,plan);
    const digest=createHash("sha256").update(plan).digest("hex");
    const flags=[...f.flags,"--workspace",file,"--workspace-sha256",digest];
    const run=()=>f.check(input=>f.analyze({...input,env}),flags);
    const result=await run();
    assert.equal(result.workspaceSha256,digest,JSON.stringify(result));
    assert.deepEqual(result.failures,["POST-2 case 1"]);
    assert.ok(result.passed.includes("project test") && result.passed.includes("project typecheck"));
    assert.doesNotMatch(f.inbox().stdout,/PRIVATE_|data.sql|nested/);
    f.change(1,"bun.lock","changed");
    f.pin();
    const drift=await run();
    assert.equal(drift.behavior,"unverified");
    assert.equal(drift.head,null);
    assert.deepEqual(drift.workspaceDrift,{changed:1,total:4,attemptedHead:f.commits.get(1),
      reviewedAt:drift.workspaceDrift.reviewedAt,workspaceSha256:digest});
    const reply=f.inbox();
    assert.equal(reply.status,2);
    assert.match(reply.stdout,/1 of 4/);
    assert.doesNotMatch(reply.stdout,/PRIVATE_|bun.lock|data.sql|nested/);
  });

function pageJob(t) {
  const f=scheduled(t);
  f.commit(1);
  const template="review.js";
  f.change(1,template,"const state = @@STATE@@;");
  for (const path of ["render.py","page.html"]) f.change(1,path,readFileSync("fixtures/rendered-page/"+path));
  const baseline=f.commits.get(1);
  const plan={...json("fixtures/rendered-page/plan.json"),commit:baseline,script:"render.py",
    files:["render.py","page.html",template],followFiles:["page.html",template]};
  const file=join(f.parent,"page.json");
  writeFileSync(file,JSON.stringify(plan));
  const digest=createHash("sha256").update(readFileSync(file)).digest("hex");
  const python=process.env.ALCHEMI_PYTHON_IMAGE??"sha256:"+"b".repeat(64);
  const browser=process.env.ALCHEMI_BROWSER_IMAGE??"sha256:"+"c".repeat(64);
  const flags=["--repo","sample/store","--id","1","--plan",file,"--sha256",digest,
    "--python-image",python,"--browser-image",browser,"--docker-socket",f.flags.at(-1)];
  const output=join(f.parent,".local/share/alchemi-render/sample/store.json");
  const runPage=(analyze,args=flags)=>f.check(analyze,args);
  const acquire=input=>inspect(input,(command,args,settings,timeout,stdout)=>{
    assert.deepEqual(Object.keys(input.env),["PATH"]);
    assert.equal(settings.env.GIT_CONFIG_VALUE_0,undefined);
    assert(!existsSync(join(settings.cwd,"page.html")));
    if (args.includes("fetch")) {
      assert.equal(command,"git");
      assert.equal(args.at(-2),"https://github.com/sample/store.git");
      assert([input.head,baseline].includes(args.at(-1)));
      return run(command,[...args.slice(0,-2),join(f.parent,"1"),args.at(-1)],
        {cwd:settings.cwd,env:{PATH:env.PATH,GIT_ALLOW_PROTOCOL:"file"}},timeout);
    }
    if (command!=="git") {
      assert.equal(args[0],"render");
      assert(!args.includes("--spec"));
      assert.equal(args[args.indexOf("--head")+1],input.head);
    }
    return run(command,args,settings,timeout,stdout);
  });
  f.pin();
  const receipt=join(f.parent,".local/share/alchemi-render/sample/status/store.json");
  const readPage=(args=["--repo","sample/store"],cwd=f.parent)=>spawnSync(resolve("tools/alchemi-inbox"),
    ["--render","--json",...args],{cwd,env:{PATH:env.PATH,HOME:f.parent},encoding:"utf8"});
  return {...f,template,baseline,plan,digest,python,browser,output,runPage,acquire,pageFlags:flags,receipt,readPage};
}

test("scheduled render requires a reviewed plan, fresh project and the exact incomplete template",async t=>{
  const f=pageJob(t);
  const flags=[...f.pageFlags,"--template",f.template];
  let calls=0;
  const unexpected=()=>{calls++; throw Error("must not run");};
  const bad=[...flags]; bad[7]="a".repeat(64);
  assert.equal((await f.runPage(unexpected,bad)).stage,"plan");
  for (const extra of [["--contract","/extra"],["--repo","sample/store"],["--sandbox-image",f.python]]) {
    assert.equal((await f.runPage(unexpected,[...flags,...extra])).stage,"configuration");
  }
  for (const [row,offset] of [[{id:2}],[{name:"other"}],[{},-7201000],[{error:"snapshot"}],
    [{verdict:"incomplete",blockers:1}]]) {
    f.pin(row,offset);
    assert.equal((await f.runPage(unexpected,flags)).stage,"inventory");
  }
  const output=join(f.dir,"repo-1");
  const result=await f.analyze({repository:"sample/store",head:f.baseline,output,env});
  assert.equal(result.code,2);
  assert.deepEqual(json(join(output,"review.json")).unparsed,[f.template]);
  assert.equal((await f.runPage(unexpected)).stage,"inventory");
  assert.equal((await f.runPage(unexpected,[...f.pageFlags,"--template","page.html"])).stage,"inventory");
  assert.equal((await f.check(unexpected)).stage,"inventory");
  assert.equal(calls,0);
  const allowed=await f.runPage(async input=>{
    assert.equal(input.head,f.baseline);
    calls++;
    return {code:2};
  },flags);
  assert.equal(allowed.stage,"render");
  assert.equal(calls,1);
  const review=join(output,"review.json");
  writeFileSync(review,JSON.stringify({...json(review),unparsed:[f.template,"another.js"]}));
  assert.equal((await f.runPage(unexpected,flags)).stage,"inventory");
  assert.equal(calls,1);
  assert.equal(json(f.output).behavior,"unverified");
  assert.equal(json(f.file).kind,"contract");
});

test("scheduled render never reuses prior evidence or publishes mismatched attempts",async t=>{
  const f=pageJob(t);
  const result={page:"index.html",viewport:"mobile",status:"passed",blockedRequests:0,overflowPx:0,
    pageErrors:0,completedSteps:1,assertions:1,mismatches:[],accessibility:[]};
  const report={version:1,commit:f.baseline,planSha256:f.digest,pythonImage:f.python,browserImage:f.browser,
    inputs:3,pageSha256:"f".repeat(64),pageBytes:320,status:"passed",attempts:[[{result,issues:[]}],[{result,issues:[]}]]};
  const sample=(change=()=>{},code=0)=>f.runPage(async input=>{
    assert.equal(json(f.output).stage,"running");
    assert.equal(f.readPage().status,2);
    const r=JSON.parse(JSON.stringify(report));
    change(r);
    writeFileSync(input.output,JSON.stringify(r));
    return {code};
  });
  const first=await sample();
  assert.equal(first.behavior,"passed");
  assert.deepEqual(json(f.receipt),first);
  assert.equal(f.readPage().status,0);
  assert.equal(first.reportSha256,createHash("sha256").update(readFileSync(f.output)).digest("hex"));
  assert.equal(statSync(f.output).mode & 0o077,0);
  assert(!existsSync(f.file));
  for (const change of [r=>r.commit="b".repeat(40),r=>r.planSha256="b".repeat(64),r=>r.inputs=2,
    r=>r.pythonImage="latest",r=>r.browserImage="latest",r=>r.attempts.pop(),r=>r.attempts[1].pop(),
    r=>r.attempts[1][0].result.blockedRequests=1,r=>r.attempts[1][0].result.overflowPx=2,
    r=>r.attempts[1][0].result.mismatches=["PRIVATE"],r=>r.attempts[1][0].result.status="failed",
    r=>r.attempts[1][0].issues.push({priority:"review",rule:"private"}),
    ()=>f.pin({head:"b".repeat(40)})]) {
    const bad=await sample(change);
    assert.equal(bad.stage,"evidence");
    assert.equal(json(f.output).behavior,"unverified");
    assert(!("attempts" in json(f.output)));
  }
  f.pin();
  assert.equal((await sample(undefined,1)).stage,"evidence");
  mkdirSync(f.output+".lock");
  await assert.rejects(f.runPage(assert.fail),/EEXIST/);
});

test("scheduled render follows only selected web blobs in fresh offline guests",
  {skip:process.env.ALCHEMI_RENDER_RUNTIME!=="1"},async t=>{
    const f=pageJob(t);
    const run=()=>f.runPage(f.acquire);
    const original=await run();
    assert.equal(original.behavior,"passed",JSON.stringify(original));
    assert.equal(f.readPage().status,0);
    f.change(1,"page.html",readFileSync("fixtures/rendered-page/page.html","utf8").replace("@@PRICE@@","41"));
    f.pin();
    const wrong=await run();
    assert.equal(wrong.behavior,"failed",JSON.stringify(wrong));
    assert.equal(wrong.failed,1);
    assert.equal(wrong.head,f.commits.get(1));
    assert.equal(wrong.planSha256,f.digest);
    const failed=f.readPage();
    assert.equal(failed.status,3,failed.stderr);
    const view=JSON.parse(failed.stdout);
    assert.equal(view.reportSha256,wrong.reportSha256);
    assert.deepEqual(view.journeys[0].overflowPx,[0,0]);
    assert.equal(view.journeys[0].mismatches,1);
    assert.doesNotMatch(failed.stdout,/amount|PRIVATE|evidence|fixture-only/);
    assert.doesNotMatch(JSON.stringify(wrong),/evidence|amount|render.py|fixture-only/);
    for (const [visit] of json(f.output).attempts) assert.equal(visit.issues[0].rule,"browser.result");
    f.change(1,"render.py",readFileSync("fixtures/rendered-page/render.py","utf8")+"\n# new generator");
    f.pin();
    assert.equal((await run()).stage,"render");
    assert.equal(f.readPage().status,2);
    assert.equal(json(f.output).behavior,"unverified");
    assert(!("attempts" in json(f.output)));
  });

test("render inbox validates rotation, checkout, timestamps, counts, privacy and optional pin comparison", async t=>{
  const f=pageJob(t);
  const result={page:"index.html",viewport:"mobile",status:"failed",blockedRequests:0,overflowPx:23,
    pageErrors:0,completedSteps:1,assertions:1,mismatches:["PRIVATE_ID"],accessibility:[],evidence:"PRIVATE"};
  const issues=[{rule:"browser.overflow",priority:"blocker",action:"PRIVATE"}];
  const report={version:1,commit:f.baseline,planSha256:f.digest,pythonImage:f.python,browserImage:f.browser,
    inputs:3,pageSha256:"f".repeat(64),pageBytes:320,status:"failed",
    attempts:[[{result,issues}],[{result:{...result,overflowPx:25},issues}]]};
  const receipt=await f.runPage(async input=>{
    writeFileSync(input.output,JSON.stringify(report));
    return {code:1};
  });
  const dir=join(f.parent,".local/share/alchemi-render/sample");
  const args=["--repo","sample/store","--directory",dir];
  const compare=pin=>f.readPage([...args,"--compare-sha256",pin]);
  const match=compare(receipt.reportSha256);
  assert.equal(match.status,3,match.stderr);
  assert.equal(JSON.parse(match.stdout).sameReport,true);
  assert.equal(JSON.parse(match.stdout).checkoutChecked,false);
  assert.deepEqual(JSON.parse(match.stdout).journeys[0].overflowPx,[23,25]);
  assert.doesNotMatch(match.stdout,/PRIVATE|browser.overflow/);
  const changed=compare("e".repeat(64));
  assert.equal(changed.status,2);
  assert.equal(JSON.parse(changed.stdout).sameReport,false);
  assert.equal(compare("wrong").status,2);
  assert.equal(f.readPage([...args,"--tests"]).status,2);
  const cwd=join(f.parent,"1");
  execFileSync("git",["remote","add","origin","https://github.com/sample/store"],{cwd});
  assert.equal(f.readPage([],cwd).status,2);
  rmSync(join(cwd,"uncommitted.js"));
  assert.equal(f.readPage([],cwd).status,3);
  f.change(1,"page.html","changed");
  assert.equal(f.readPage([],cwd).status,2);

  const update=change=>writeFileSync(f.receipt,JSON.stringify({...receipt,...change}));
  for (const change of [{staticIncomplete:true},{reviewedAt:"2001-01-01T00:00:00Z"},
    {generatedAt:"2100-01-01T00:00:00Z"}]) {
    update(change);
    assert.equal(f.readPage().status,2);
  }
  const rejected=()=>{
    const r=f.readPage();
    assert.equal(r.status,1);
    assert.equal(r.stdout,"");
    assert.doesNotMatch(r.stderr,/PRIVATE/);
  };
  for (const change of [{head:null},{repository:"other/store"},{id:0},{total:2},{failed:false},
    {planSha256:"a".repeat(64)},{head:"c".repeat(40)},{advice:"PRIVATE"},{staticIncomplete:"PRIVATE"},
    {reportSha256:"1".repeat(64)},{generatedAt:"PRIVATE"},{behavior:"passed",failed:0}]) {
    update(change);
    rejected();
  }
  update({});
  writeFileSync(f.output,JSON.stringify(report)+"\n");
  rejected();
  for (const change of [r=>r.attempts.pop(),r=>r.attempts[1][0].result.mismatches=[],
    r=>r.attempts[1][0].result.blockedRequests=1,r=>r.attempts[0][0].result.viewport="PRIVATE",
    r=>r.attempts[0][0].issues[0].priority="review",r=>r.attempts[0][0].result.overflowPx=-1]) {
    const data=JSON.parse(JSON.stringify(report));
    change(data);
    writeFileSync(f.output,JSON.stringify(data));
    update({reportSha256:createHash("sha256").update(readFileSync(f.output)).digest("hex")});
    rejected();
  }
  rmSync(f.output);
  rejected();
});

// The forge supplies metadata only. Git and the Rust reviewer use the local
// fixture transport above, including the actual merge-base and head blobs.
function pullFixture(t,rust=false) {
  const f=setup(t);
  f.commit(1);
  if (rust) f.change(1,"guard.rs",'#[test] fn private_case(){ if true {return;} panic!("PRIVATE_FAILURE"); }');
  const base=f.commits.get(1);
  f.change(1,"index.js","export const price = 3; debugger; export function total(count) { return count * price; }");
  const head=f.commits.get(1);
  f.change(1,"another.js","export const later = true;");
  const target=f.commits.get(1);
  const pull={id:123,number:4,state:"open",draft:true,title:"PRIVATE",body:"PRIVATE",
    base:{repo,ref:"main",sha:base},head:{sha:head,repo:{id:99,clone_url:"https://private.invalid"}}};
  const trace=[];
  const path="/repos/sample/store";
  const request=async(url,options)=>{
    const u=new URL(url);
    if (!u.pathname.startsWith(path+"/")) return f.request(url,options);
    assert.equal(u.origin,"https://api.github.com");
    assert.equal(options.method,"GET");
    assert.equal(options.redirect,"error");
    assert.equal(options.headers.Authorization,"Bearer fixture-only");
    trace.push(u.pathname);
    if(u.pathname===path+"/pulls") {
      assert.equal(u.searchParams.get("state"),"open");
      return Response.json([pull]);
    }
    if(u.pathname===path+"/branches/main") return Response.json({name:"main",commit:{sha:target}});
    if(u.pathname===path+"/compare/"+target+"..."+head) return Response.json({
      url:u.origin+u.pathname,base_commit:{sha:target},merge_base_commit:{sha:base},status:"diverged",ahead_by:1,
    });
    throw Error("unexpected request");
  };
  const scan=(transport=request,analyze=f.analyze)=>organization([...org,"--repo","store","--pull-repo","STORE","--output",f.output],env,transport,analyze);
  return {...f,base,head,target,pull,trace,request,scan};
}

test("open PRs use the current target branch, compare from the merge base and write independent briefs",async t=>{
  const f=pullFixture(t);
  const {code,text}=await f.scan();
  const summary=json(join(f.output,"summary.json"));
  assert.equal(code,1);
  assert.equal(summary.repositories[0].head,f.target);
  assert.equal(summary.pulls.exitCode,1);
  const [project]=summary.pulls.projects;
  assert.equal(project.name,"store");
  const [pr]=project.requests;
  assert.equal(pr.number,4);
  assert.equal(pr.draft,true);
  assert.equal(pr.target,f.target);
  assert.equal(pr.head,f.head);
  assert.equal(pr.base,f.base);
  assert.equal(pr.changes.findings,1);
  assert.equal(pr.behavior,"unverified");
  assert(text.includes(pr.brief.replace(".json",".md")));
  assert(existsSync(join(f.output,pr.changes.digest)));
  const brief=json(join(f.output,pr.brief));
  assert.equal(brief.head,f.head);
  assert.equal(brief.base,f.base);
  assert.equal(brief.verifiedPatch,false);
  assert.equal(brief.tasks[0].scope,"new");
  assert.equal(brief.tasks[0].rule,"alchemi.quality.debugger");
  assert.equal(json(join(f.output,"agents/store.json")).head,f.target);
  assert(!JSON.stringify({summary,text,brief}).includes("PRIVATE"));
  assert.equal(f.trace.filter(s=>s.endsWith("/pulls")).length,2);
  assert.equal(f.trace.filter(s=>s.endsWith("/branches/main")).length,2);
});

test("standalone pull advice agrees with the MCP task builder",()=>{
  const guidance=JSON.parse(execFileSync("python3",["-c",
    'import runpy,json; print(json.dumps(runpy.run_path("tools/alchemi-inbox")["PR_GUIDANCE"]))']));
  assert(Object.hasOwn(guidance,"quality.partial-collection"));
  assert(Object.hasOwn(guidance,"testing.no-import"));
  assert(Object.hasOwn(guidance,"testing.early-success"));
  assert(Object.hasOwn(guidance,"testing.zero-fallback"));
  assert(Object.hasOwn(guidance,"testing.unchecked-snapshot"));
  const other=item({rule:"other"},"new");
  for (const rule of ["cargo.undeclared-feature","cargo.ungated-dependency","cargo.missing-feature","quality.panic-on-error",
    "quality.dropped-error","quality.unexplained-unsafe","quality.unsafe-contract"]) {
    assert(Object.hasOwn(guidance,rule),rule);
    assert.notEqual(item({rule},"new").suggestion,other.suggestion);
  }
  for (const [rule,pair] of Object.entries(guidance)) {
    const {suggestion,verify}=item({rule},"new");
    assert.deepEqual(pair,[suggestion,verify]);
  }
});

async function scheduledPull(t,rust=false) {
  const f=pullFixture(t,rust);
  await f.scan();
  const share=join(f.parent,".local/share"),root=join(share,"alchemi/sample");
  const report="scan-"+Date.now()+"-"+"a".repeat(36),dir=join(root,report);
  // Node 22 can create a new copy destination with the process default mode.
  mkdirSync(dir,{recursive:true,mode:0o700});
  cpSync(f.output,dir,{recursive:true});
  assert.equal(statSync(dir).mode&0o777,0o700);
  symlinkSync(report,join(root,"latest"));
  writeFileSync(join(root,"status.json"),JSON.stringify({state:"attention",report,pulls:1,finishedAt:new Date().toISOString()}));
  const summary=join(dir,"summary.json"),saved=json(summary);
  const edit=change=>{
    const data=structuredClone(saved);
    const p=data.pulls.projects[0];
    change(p.requests[0],p,data);
    writeFileSync(summary,JSON.stringify(data));
  };
  const branch=join(share,"alchemi-tests/sample");
  mkdirSync(branch,{recursive:true,mode:0o700});
  const file=join(branch,"pulls/tests/store/pr-4.json"),brief=join(dir,"pulls/inbox/store/pr-4.json");
  const contract=join(f.parent,"total.json");
  const flags=(expect=6)=>{
    const bytes=JSON.stringify({version:1,runtime:"node",requirements:[{id:"PRICE",title:"Two items",
      cases:[{module:"index.js",export:"total",args:[2],expect}]}]});
    writeFileSync(contract,bytes);
    return ["--repo","sample/store","--id","1","--pr","4","--contract",contract,
      "--sha256",createHash("sha256").update(bytes).digest("hex"),
      "--sandbox-image",process.env.ALCHEMI_SANDBOX_IMAGE??"sha256:"+"c".repeat(64),
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET??"/tmp/unused"];
  };
  const inbox=(...args)=>spawnSync("tools/alchemi-inbox",["--repo","sample/store","--tests",...args],
    {env:{PATH:f.parent+":"+env.PATH,HOME:f.parent},encoding:"utf8"});
  return {...f,edit,branch,file,brief,dir,flags,inbox,check:(run,args=flags())=>checkProject(args,f.parent,run)};
}

test("a PR contract needs a unique reviewed request, matching tips and complete static evidence",async t=>{
  const f=await scheduledPull(t);
  const branch=join(f.branch,"store.json");
  writeFileSync(branch,"unchanged");
  let calls=0;
  const unexpected=()=>{calls++; throw Error("unexpected execution");};
  for (const n of ["0","04","../1","9007199254740992"]) {
    const flags=f.flags();
    flags[5]=n;
    await assert.rejects(f.check(unexpected,flags));
  }
  for(const extra of [["--pr","4"],["--plan","/tmp/absent"]])
    await assert.rejects(f.check(unexpected,[...f.flags(),...extra]));
  for (const change of [
    (r,p)=>{p.requests=[];}, (r,p)=>p.requests.push(r), (r,p)=>{p.error="tips-changed";},
    (r,p)=>{p.id=2;}, r=>{r.target=r.head;}, r=>{r.id++;}, r=>{r.base=r.target;},
    r=>{r.inbox="../other";},r=>{r.verdict="incomplete";},r=>{r.changes.blockers++;},
    (r,p,data)=>{data.repositories[0].head=r.head; p.requests=[];},
  ]) {
    f.edit(change);
    assert.equal((await f.check(unexpected)).stage,"inventory");
  }
  f.edit(()=>{});
  const fresh=json(f.brief);
  writeFileSync(f.brief,JSON.stringify({...fresh,generatedAt:"2001-01-01T00:00:00.000Z"}));
  assert.equal((await f.check(unexpected)).stage,"inventory");
  writeFileSync(f.brief,JSON.stringify(fresh));
  const delta=join(f.dir,"pulls/repo-1/pr-4/repo-1/changes/review.json");
  writeFileSync(delta,JSON.stringify({...json(delta),snapshotId:"a".repeat(64)}));
  assert.equal((await f.check(unexpected)).stage,"inventory");
  assert.equal(calls,0);
  assert.equal(f.inbox("--pr","4","--target",f.target).status,2);
  assert.equal(readFileSync(branch,"utf8"),"unchanged");
});

test("scheduled Rust PRs run only the approved head and invalidate a changed target",
  {skip:process.env.ALCHEMI_RUST_MCP!=="1"},async t=>{
    const f=await scheduledPull(t,true);
    const image=process.env.ALCHEMI_RUST_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
    assert(image && socket);
    const binary=resolve("target/release/alchemi"),cwd=join(f.parent,"1");
    const plan=join(f.parent,"approval.json");
    const data=execFileSync(binary,["rust-test",cwd,"--head",f.head,"--standalone","guard.rs",
      "--probe-returns","guard.rs","--sandbox-image",image,"--plan"]);
    writeFileSync(plan,data);
    const args=["--repo","sample/store","--id","1","--pr","4","--rust-report",plan,
      "--sha256",createHash("sha256").update(data).digest("hex"),"--sandbox-image",image,"--docker-socket",socket];
    const file=join(f.parent,".local/share/alchemi-rust/sample/pulls/tests/store/pr-4.json");
    const execute=async input=>{
      assert.equal(input.head,f.head);
      assert.equal(input.base,f.head);
      assert.deepEqual(input.env,{PATH:env.PATH});
      return inspect(input,(command,argv,settings,timeout)=>{
        if (!argv.includes("fetch")) return run(command,argv,settings,timeout);
        assert.equal(command,"git");
        assert.equal(settings.env.GIT_CONFIG_VALUE_0,undefined);
        const local=[...argv];
        local[local.length-2]=cwd;
        return run(command,local,{cwd:settings.cwd,env:{PATH:env.PATH,GIT_ALLOW_PROTOCOL:"file"}},timeout);
      });
    };
    const summary=await f.check(execute,args);
    assert.equal(summary.reason,"earlyReturnObserved",JSON.stringify(summary));
    assert.equal(summary.behavior,"unverified");
    assert.equal(summary.earlyReturns,1);
    assert.doesNotMatch(JSON.stringify(summary),/guard.rs|PRIVATE|private_case/);
    const record=json(file);
    assert.equal(record.report.reason,summary.reason);
    assert.equal(record.pull.target,f.target);
    assert.deepEqual(record.report.returnProbe.returnedEarly,[1]);
    assert(!existsSync(f.file));
    const rotated=await f.check(async()=>{
      f.edit(r=>{r.target=r.base;});
      return {code:record.code,report:record.report};
    },args);
    assert.equal(rotated.stage,"evidence");
    assert.equal(json(file).head,null);
    assert(!json(file).report);
  });

test("PR contracts execute the reviewed head, reach only that inbox and fail closed on rotation",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=await scheduledPull(t);
    const read=(...args)=>f.inbox("--pr","4",...args);
    const run=async input=>{
      assert.equal(input.head,f.head);
      assert.deepEqual(input.env,{PATH:env.PATH});
      assert.equal(read().status,2);
      await assert.rejects(f.check(assert.fail),{code:"EEXIST"});
      return f.analyze({...input,env});
    };
    const failed=await f.check(run,f.flags(5));
    assert.deepEqual(failed.failures,["PRICE case 1"],JSON.stringify(failed));
    assert.equal(read().status,3);
    const result=await f.check(run);
    assert.equal(result.behavior,"passed",JSON.stringify(result));
    assert.deepEqual(result.pull,json(f.brief).pull);
    assert.equal(result.head,f.head);
    assert.equal(result.base,f.base);
    assert.equal(statSync(f.file).mode&0o777,0o600);
    assert.equal(read("--target",f.base).status,2);
    assert.equal(read("--target",f.target).status,0);
    assert.match(read().stdout,/PR #4.*draft/);
    writeFileSync(join(f.parent,"ssh"),'#!/bin/sh\nfor path do :; done\nhead -c 65537 "$HOME/$path"\n',{mode:0o700});
    assert.deepEqual(JSON.parse(read("--host","trusted","--json").stdout).pull,result.pull);
    cpSync(f.file,join(f.branch,"store.json"));
    assert.equal(f.inbox().status,1);
    for(const change of [{pull:undefined},{pull:{...result.pull,number:5}},{id:2},{base:f.target},
      {pull:{...result.pull,draft:1}},{briefAt:"2001-01-01T00:00:00Z"},{extra:"PRIVATE"}]) {
      writeFileSync(f.file,JSON.stringify({...result,...change}));
      const reply=read("--json");
      assert.equal(reply.status,1);
      assert.equal(reply.stdout,"");
    }
    const moved=await f.check(async input=>{
      const response=await run(input);
      f.edit(r=>{r.target=r.base;});
      writeFileSync(f.brief,JSON.stringify({...json(f.brief),pull:{...result.pull,target:f.base}}));
      return response;
    });
    assert.equal(moved.stage,"evidence");
    assert.equal(read().status,2);
    assert.equal(json(f.file).head,null);
  });

test("PR inbox reads just the selected PR and checks the checkout, target and task evidence",async t=>{
  const f=pullFixture(t);
  await f.scan();
  const record=json(join(f.output,"summary.json")).pulls.projects[0].requests[0];
  assert.equal(record.inbox,"pulls/inbox/store/pr-4.json");
  const file=join(f.output,record.inbox);
  const cwd=join(f.parent,"1");
  const git=(...args)=>execFileSync("git",args,{cwd,encoding:"utf8"});
  git("remote","add","origin","git@github.com:Sample/Store.git");
  const read=(flags=[],env=process.env)=>spawnSync(resolve("tools/alchemi-inbox"),
    ["--pr","4",...flags],{cwd,encoding:"utf8",env});
  const local=(...flags)=>read(["--directory",f.output,"--json",...flags]);
  assert.equal(local().status,2);
  assert.equal(JSON.parse(local().stdout).warnings.length,2);
  git("checkout","-q","--detach",f.head);
  rmSync(join(cwd,"uncommitted.js"));
  const clean=local("--target",f.target);
  assert.equal(clean.status,0,clean.stderr);
  const data=JSON.parse(clean.stdout);
  assert.equal(data.head,f.head);
  assert.deepEqual(data.pull,{number:4,id:123,repositoryId:1,target:f.target,draft:true,newBlockers:0});
  assert.equal(data.base,f.base);
  assert.equal(data.verifiedPatch,false);
  assert.equal(data.behavior,"unverified");
  assert.equal(data.checkoutChecked,true);
  assert.equal(statSync(file).mode&0o777,0o600);
  assert.match(read(["--directory",f.output]).stdout,/PR #4.*draft/);
  const moved=local("--target",f.base);
  assert.equal(moved.status,2);
  assert.match(moved.stdout,/target commit/);
  assert.equal(local("--tests").status,1);
  assert.equal(local("--render").status,2);
  assert.equal(local("--repo","sample/other").status,1);
  assert.equal(JSON.parse(local("--repo","sample/store").stdout).checkoutChecked,false);
  const script=resolve("tools/alchemi-inbox");
  for (const n of ["-1","0","04","../1","9007199254740992"]) {
    assert.equal(spawnSync(script,["--pr",n,"--directory",f.output],{cwd}).status,2);
  }
  assert.equal(spawnSync(script,["--target",f.target,"--directory",f.output],{cwd}).status,2);
  assert.equal(spawnSync(script,["--pr","5","--directory",f.output],{cwd}).status,1);
  const original=json(file);
  const save=value=>writeFileSync(file,JSON.stringify(value));
  const remote=join(f.parent,"ssh");
  writeFileSync(remote,'#!/bin/sh\n[ "$*" = "-a -oBatchMode=yes -oStrictHostKeyChecking=yes -oConnectTimeout=8 trusted head -c 65537 .local/share/alchemi/sample/latest/pulls/inbox/store/pr-4.json" ] || exit 1\ncat "$ONE_REPORT"\n',{mode:0o700});
  const ssh=read(["--host","trusted","--json"],{PATH:f.parent+":"+process.env.PATH,ONE_REPORT:file});
  assert.equal(ssh.status,0,ssh.stderr);
  assert.deepEqual(JSON.parse(ssh.stdout),data);
  save({...original,comparison:"blocked",pull:{...original.pull,newBlockers:1},
    tasks:[{...original.tasks[0],priority:"blocker"}]});
  assert.equal(JSON.parse(local().stdout).pull.newBlockers,1);
  save({...original,generatedAt:"2020-01-01T00:00:00Z"});
  assert.equal(local().status,2);
  for (const change of [{repository:"sample/other"},{pull:undefined},{behavior:"passed"},{verifiedPatch:true},
    {base:f.head},{base:null},{newFindings:0},{comparison:"unchanged"},{comparison:"incomplete"},
    {tasks:[{...original.tasks[0],file:"../PRIVATE"}]},{unexpected:"PRIVATE"},
    ...[{id:0},{repositoryId:true},{number:5},{draft:1},{target:f.head},{target:"PRIVATE"},{newBlockers:1}]
      .map(value=>({pull:{...original.pull,...value}}))]) {
    save({...original,...change});
    const result=local();
    assert.equal(result.status,1,JSON.stringify(change));
    assert.equal(result.stdout,"");
    assert(!result.stderr.includes("PRIVATE"));
  }
  save({...original,tasks:[{...original.tasks[0],suggestion:"PRIVATE",verify:"PRIVATE"}]});
  assert.deepEqual(JSON.parse(local().stdout),data);
  rmSync(file);
  assert.equal(local().status,1);
});

test("pull discovery never silently expands scope, accepts runtime flags or hides a missing project",async t=>{
  const f=setup(t);
  for(const args of [
    ["--list","--pull-repo","store"],["--repo","other","--pull-repo","store"],
    ["--repo","store","--pull-repo","store","--pull-repo","STORE"],
    ["--all","--pull-repo",".."],["--repo","store","--pull-repo","store","--contracts",f.parent,
      "--sandbox-image","sha256:"+"a".repeat(64),"--docker-socket","/no.sock"],
  ]) await assert.rejects(organization([...org,...args,...(args.includes("--list")?[]:["--output",f.output])],env,assert.fail,assert.fail));
  assert(!existsSync(f.output));
  f.commit(1);
  const result=await f.call("--all","--pull-repo","missing");
  assert.equal(result.code,2);
  assert.equal(json(join(f.output,"summary.json")).pulls.projects[0].error,"not-visible");
});

test("moved, closed, paginated and inconsistent PRs cannot publish a stale agent result",async t=>{
  for(const fault of ["head","target","closed","duplicate","owner","truncated","comparison","unavailable"]) {
    const f=pullFixture(t);
    let lists=0,branches=0;
    const result=await f.scan(async(url,opts)=>{
      const r=await f.request(url,opts);
      const path=new URL(url).pathname;
      if(path.endsWith("/pulls")) {
        lists++;
        if(fault==="owner") return Response.json([{...f.pull,base:{...f.pull.base,repo:{...repo,id:44}}}]);
        if(fault==="duplicate") return Response.json([f.pull,f.pull]);
        if(fault==="truncated") return Response.json([f.pull],{headers:{link:'<https://private.invalid>; rel="next"'}});
        if(fault==="unavailable") return new Response(null,{status:403});
        if(lists===2 && fault==="closed") return Response.json([]);
        if(lists===2 && fault==="head") return Response.json([{...f.pull,head:{sha:f.target}}]);
      }
      if(path.endsWith("/branches/main") && ++branches===2 && fault==="target")
        return Response.json({name:"main",commit:{sha:f.base}});
      if(path.includes("/compare/") && fault==="comparison")
        return Response.json({...await r.json(),base_commit:{sha:f.base}});
      return r;
    });
    const summary=json(join(f.output,"summary.json"));
    assert.equal(result.code,2,fault);
    assert.equal(summary.pulls.exitCode,2);
    const p=summary.pulls.projects[0];
    assert(p.error || p.requests[0].error);
    assert(!p.requests.some(r=>r.brief));
    assert(!existsSync(join(f.output,"pulls/repo-1/pr-4/agents/store.json")));
    assert(!existsSync(join(f.output,"pulls/inbox/store/pr-4.json")));
    assert.equal(json(join(f.output,"agents/store.json")).head,f.target);
  }
});

test("an empty pull listing is distinct from a limited or failed review",async t=>{
  for (const scenario of ["empty","limit","broken","replaced"]) {
    const f=pullFixture(t);
    const request=async(url,settings)=>{
      if (new URL(url).pathname.endsWith("/pulls")) {
        if (scenario==="empty") return Response.json([]);
        if (scenario==="limit") return Response.json(Array.from({length:11},(_,i)=>({...f.pull,id:i+1,number:i+1})));
      }
      return f.request(url,settings);
    };
    if (scenario==="replaced") {
      const file=join(f.parent,"pins.json");
      writeFileSync(file,JSON.stringify({version:1,org:"sample",selection:"named",
        repositories:[{name:"store",id:12345,head:f.base}]}));
      await organization([...org,"--all","--since",file,"--pull-repo","store","--output",f.output],env,request,f.analyze);
    } else await f.scan(request,async input=>{
      if (input.head===f.head) return {error:"download"};
      return f.analyze(input);
    });
    const pulls=json(join(f.output,"summary.json")).pulls;
    assert.equal(pulls.exitCode,scenario==="empty"?0:2,scenario);
    const [project]=pulls.projects;
    if (scenario==="broken") {
      assert.equal(project.requests[0].error,"review");
      assert(!project.requests[0].brief);
    } else {
      assert.deepEqual(project.requests,[]);
      assert.equal(project.error,({limit:"limit",replaced:"repository-changed"})[scenario]);
    }
  }
});

test("scheduled Node command checks pin both module commits and the current PR target",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=await scheduledPull(t);
    const image=process.env.ALCHEMI_SANDBOX_IMAGE,socket=process.env.ALCHEMI_DOCKER_SOCKET;
    const cwd=join(f.parent,"1"),plan=join(f.parent,"command.json"),spec=join(f.parent,"examples.json");
    const file=join(f.parent,".local/share/alchemi-command/sample/pulls/tests/store/pr-4.json");
    const contract={version:1,entry:"index.js",modules:[{path:"index.js",commit:f.base,target:"old.js"}],
      cases:[{id:"PRIVATE_ID",stdin:"PRIVATE_INPUT",stdout:"PRIVATE_EXPECTATION",exitCode:0}]};
    writeFileSync(spec,JSON.stringify(contract));
    const data=execFileSync(resolve("target/release/alchemi"),["command-test",cwd,"--head",f.head,
      "--spec",spec,"--sandbox-image",image,"--plan"]);
    writeFileSync(plan,data);
    const args=["--repo","sample/store","--id","1","--pr","4","--command-plan",plan,"--command-spec",spec,
      "--command-base",f.base,"--sha256",createHash("sha256").update(data).digest("hex"),
      "--sandbox-image",image,"--docker-socket",socket];
    const fetched=[];
    const execute=input=>inspect(input,(command,argv,settings,timeout)=>{
      if (!argv.includes("fetch")) return run(command,argv,settings,timeout);
      assert.equal(settings.env.GIT_CONFIG_VALUE_0,undefined);
      assert.equal(argv.at(-2),"https://github.com/sample/store.git");
      fetched.push(argv.at(-1));
      const local=[...argv];
      local[local.length-2]=cwd;
      return run(command,local,{cwd:settings.cwd,env:{PATH:env.PATH,GIT_ALLOW_PROTOCOL:"file"}},timeout);
    });
    const result=await f.check(execute,args);
    assert.deepEqual(fetched,[f.head,f.base]);
    assert.equal(result.behavior,"failed",JSON.stringify(result));
    assert.deepEqual([result.total,result.failed,result.unverified],[1,1,0]);
    assert.doesNotMatch(JSON.stringify(result),/PRIVATE|index.js|old.js/);
    const saved=json(file);
    assert.equal(saved.pull.target,f.target);
    assert.equal(saved.base,f.base);
    assert.deepEqual(saved.report.cases[0].mismatches,["stdout"]);
    assert.doesNotMatch(JSON.stringify(saved),/PRIVATE_INPUT|PRIVATE_EXPECTATION/);
    assert(!existsSync(f.file));
    contract.cases[0].stdout="";
    writeFileSync(spec,JSON.stringify(contract));
    assert.equal((await f.check(execute,args)).stage,"tests");
    assert.equal(json(file).head,null);
    assert(!json(file).report);
    const rotated=await f.check(async()=>{
      f.edit(r=>{r.target=r.base;});
      return {code:saved.code,report:saved.report};
    },args);
    assert.equal(rotated.stage,"evidence");
    assert(!json(file).report);
  });

function queueFixture(t){
  const dir=mkdtempSync(join(tmpdir(),"alchemi-queue-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  mkdirSync(join(dir,"agents"));
  const heads=join(dir,"heads.json"),pins={},time=new Date().toISOString();
  const head="a".repeat(40);
  function add(name,review={},tests={}) {
    const repository="sample/"+name;
    const id=pins[repository]?.id??Object.keys(pins).length+1;
    pins[repository]={id,head};
    const task={...item({rule:"testing.no-import",file:"a.ts",line:2},"inventory"),suggestion:"PRIVATE",verify:"PRIVATE"};
    const brief={version:1,repository,head,base:null,generatedAt:time,verdict:"review",behavior:"unverified",
      findings:1,blockers:0,verifiedPatch:false,tasks:[task],...review};
    const receipt={version:1,repository,kind:"contract",id,head,generatedAt:time,reviewedAt:time,contractSha256:"b".repeat(64),
      image:"sha256:"+"d".repeat(64),behavior:"passed",total:1,failed:0,passed:["TOTAL case 1"],failures:[],...tests};
    writeFileSync(join(dir,"agents",name+".json"),JSON.stringify(brief));
    writeFileSync(join(dir,name+".json"),JSON.stringify(receipt));
    writeFileSync(heads,JSON.stringify(pins));
  }
  const run=(...flags)=>spawnSync("tools/alchemi-inbox",["--queue","--heads",heads,"--directory",dir,...flags],{encoding:"utf8"});
  function read(code,...flags){
    const result=run("--json",...flags);
    assert.equal(result.status,code,result.stderr);
    assert.doesNotMatch(result.stdout,/PRIVATE/);
    const data=JSON.parse(result.stdout);
    assert.equal(data.verifiedPatch,false);
    assert.equal(data.exitCode,code);
    return data.repositories;
  }
  return {dir,heads,head,pins,time,add,read,run};
}

test("agent queue ranks repeated failures and blockers and withholds outdated results",t=>{
  const q=queueFixture(t);
  q.add("review");
  q.add("passed",{tasks:[],findings:0,verdict:"no-new-findings"});
  q.add("blocked",{verdict:"blocked",blockers:1,tasks:[item({rule:"testing.skipped",priority:"blocker"},"inventory")]});
  q.add("failed",{}, {behavior:"failed",failed:1,failures:["TOTAL case 1"],passed:[]});
  const rows=q.read(3,"--tests");
  assert.deepEqual(rows.map(x=>x.repository),["sample/failed","sample/blocked","sample/review","sample/passed"]);
  assert.equal(rows[0].action.reason,"test-failure");
  assert.equal(rows[1].action.reason,"blocker");
  assert.equal(rows[2].review.task.suggestion,item({rule:"testing.no-import"},"inventory").suggestion);
  assert.equal(rows[3].tests.behavior,"passed");
  assert.equal(rows[3].action,null);
  assert(q.read(0).every(r=>!r.tests));
  q.add("old",{head:"b".repeat(40)},{head:"b".repeat(40)});
  const mixed=q.read(2,"--tests");
  assert.equal(mixed[0].tests.failed,1);
  const old=mixed.find(r=>r.repository==="sample/old");
  assert.equal(old.reviewedCommit,"b".repeat(40));
  assert.equal(old.head,q.head);
  assert.equal(old.review,undefined);
  assert.equal(old.tests,undefined);
  assert(old.warnings.includes("review-behind"));
  assert.match(q.run("--tests").stdout,/sample\/failed/);
});

test("agent queue isolates malformed evidence, checks identity, scope and age, and ignores report prose",t=>{
  const q=queueFixture(t);
  q.add("good");
  q.add("badid",{},{id:999});
  q.add("foreign",{},{repository:"other/foreign"});
  q.add("duplicate",{}, {total:2,passed:["X case 1","X case 1"]});
  q.add("branch",{},{pr:3});
  q.add("badclock",{}, {reviewedAt:"2001-01-01T00:00:00Z"});
  q.add("before",{}, {reviewedAt:new Date(Date.parse(q.time)-1000).toISOString()});
  q.add("extra",{}, {prose:"PRIVATE"});
  q.add("pin",{},{head:"c".repeat(40)});
  q.add("old",{generatedAt:"2001-01-01T00:00:00Z"});
  q.add("pull",{pull:{number:1}});
  q.add("badcounts",{blockers:2});
  q.add("wrongtype",{version:true});
  q.add("unavailable");
  rmSync(join(q.dir,"agents/unavailable.json"));
  q.add("incomplete");
  writeFileSync(join(q.dir,"incomplete.json"),JSON.stringify({version:1,kind:"contract",repository:"sample/incomplete",
    generatedAt:q.time,head:null,stage:"review",behavior:"unverified"}));
  const rows=q.read(2,"--tests");
  assert.equal(rows.length,15);
  assert.deepEqual(rows.filter(r=>r.tests).map(r=>r.repository),["sample/good"]);
  for(const name of ["badid","foreign","before","extra","pin","branch","duplicate","badclock","incomplete"]){
    const row=rows.find(r=>r.repository==="sample/"+name);
    assert(row.review);
    assert(row.warnings.length);
  }
  assert.equal(rows.find(r=>r.repository==="sample/incomplete").action.reason,"refresh-tests");
  assert.equal(rows.filter(r=>r.review).length,10);
  const normal=execFileSync("tools/alchemi-inbox",["--repo","sample/good","--directory",q.dir,"--json"],{encoding:"utf8"});
  assert.doesNotMatch(normal,/PRIVATE/);
});

test("agent queue requires explicit, unique and well formed repository targets",t=>{
  const q=queueFixture(t);
  q.add("one");
  assert.equal(q.run("--pr","1").status,2);
  assert.equal(q.run("--github").status,2);
  assert.equal(q.run("--render").status,2);
  const pin=JSON.stringify(q.pins["sample/one"]);
  writeFileSync(q.heads,'{"sample/one":'+pin+',"sample/one":'+pin+'}');
  assert.equal(q.run("--json").status,1);
  assert.equal(q.run("--repo","sample/one").status,2);
  for(const data of [{},{"sample/one":{id:1,head:"HEAD"}},{"sample/..":{id:1,head:q.head}},
    {...q.pins,"foreign/other":{id:2,head:q.head}},
    Object.fromEntries(Array.from({length:21},(_,i)=>["sample/r"+i,{id:i+1,head:q.head}])),
    {...q.pins,"sample/duplicate":{id:1,head:q.head}},{...q.pins,"sample/ONE":{id:2,head:q.head}}]){
    writeFileSync(q.heads,JSON.stringify(data));
    const r=q.run("--json");assert(r.status!==0);assert.equal(r.stdout,"");
  }
});

test("agent queue separates workspace drift, missing tools and new changes",t=>{
  const q=queueFixture(t);
  const drift={attemptedHead:q.head,changed:2,total:5,workspaceSha256:"b".repeat(64),reviewedAt:q.time};
  for(const name of ["drift","unrelated"]){
    q.add(name);
    const workspaceDrift=name==="drift"?drift:{...drift,attemptedHead:"b".repeat(40)};
    writeFileSync(join(q.dir,name+".json"),JSON.stringify({version:1,kind:"contract",repository:"sample/"+name,
      generatedAt:q.time,head:null,stage:"review",behavior:"unverified",workspaceDrift}));
  }
  q.add("missing",{}, {behavior:"failed",failed:1,failures:["project build"],passed:[],missingTools:{build:"vite"}});
  q.add("inventory");
  q.add("new",{base:"b".repeat(40),comparison:"review",newFindings:1,tasks:[
    item({rule:"testing.no-import"},"inventory"),item({rule:"change.removed-test"},"new")]});
  const rows=q.read(2,"--tests");
  assert.deepEqual(rows.map(r=>r.action.reason),["test-failure","workspace-drift","refresh-tests","review","review"]);
  assert.deepEqual(rows[0].tests.missingTools,{build:"vite"});
  assert.deepEqual(rows[1].workspaceDrift,{changed:2,total:5});
  assert.equal(rows[2].workspaceDrift,undefined);
  assert.equal(rows[3].review.task.side,"base");
  assert.equal(rows[3].review.base,"b".repeat(40));
  assert.match(q.run("--tests").stdout,/Missing vite during build/);
  assert.equal(rows[3].repository,"sample/new");
});

test("agent queue resolves only selected public GitHub revisions by numeric ID without credentials",t=>{
  const q=queueFixture(t);
  for(const name of ["one","redirect","private","renamed","broken"])q.add(name);
  const program=`
import http.client, io, json, runpy, sys
class Connection:
    def __init__(self, host, timeout):
        assert host == "api.github.com" and timeout == 10
    def request(self, method, path, headers):
        assert method == "GET" and set(headers) == {"Accept","User-Agent"}
        self.path = path
    def getresponse(self):
        if self.path == "/repositories/1/commits/HEAD":
            body = b"a"*40
        elif self.path == "/repositories/5/commits/HEAD":
            body = b"a"*65
        else:
            assert self.path.startswith("/repos/sample/")
            repo = self.path[7:]
            # Use invalid IDs for unexpected second requests.
            body = json.dumps({"full_name": "sample/other" if repo=="sample/renamed" else repo,
                               "id": 1 if repo=="sample/one" else 5 if repo=="sample/broken" else 7,
                               "private": repo=="sample/private"}).encode()
        response = io.BytesIO(body)
        response.status = 302 if self.path.endswith("/redirect") else 200
        return response
    def close(self):
        pass
http.client.HTTPSConnection = Connection
runpy.run_path("tools/alchemi-inbox",run_name="__main__")
`;
  const run=spawnSync("python3",["-c",program,"--queue","--github","--directory",q.dir,"--tests","--json",
    ...Object.keys(q.pins).flatMap(name=>["--repo",name])],{encoding:"utf8"});
  assert.equal(run.status,2,run.stderr);
  const result=JSON.parse(run.stdout);
  assert.equal(result.source,"github");
  assert.deepEqual(result.repositories.filter(r=>r.tests).map(r=>r.repository),["sample/one"]);
  assert.equal(result.repositories.filter(r=>r.warnings.includes("head-unavailable")).length,4);
});

function batchFixture(t,names=["store"]){
  const f=setup(t,names.map((name,i)=>metadata(i+1,name)),false);
  const plan=join(f.parent,"plan.json"),dir=join(f.parent,"queue");
  const contract=resolve("fixtures/audit-store/alchemi.audit.json");
  const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
  const projects=names.map((name,i)=>({name,id:i+1,contract,sha256:hash(readFileSync(contract)),
    image:process.env.ALCHEMI_SANDBOX_IMAGE??"sha256:"+"c".repeat(64)}));
  const spec={version:1,org:"sample",projects};
  function flags(){
    const bytes=JSON.stringify(spec);
    writeFileSync(plan,bytes,{mode:0o600});
    return ["--plan",plan,"--sha256",hash(bytes),"--directory",dir,
      "--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET??"/tmp/unused"];
  }
  async function run(request=f.request,analyze=f.analyze,args=flags()){
    const {batch}=await import("./autopilot-batch.mjs");
    return batch(args,request,input=>{
      assert.deepEqual(Object.keys(input.env),["PATH"]);
      return analyze(input);
    },repo=>{
      assert(names.includes(repo.split("/")[1]));
      return f.commits.get(names.indexOf(repo.split("/")[1])+1);
    });
  }
  const latest=join(dir,"latest");
  const inbox=(...flags)=>spawnSync("tools/alchemi-inbox",["--queue","--heads",join(latest,"metadata/heads.json"),
    "--directory",latest,"--tests","--json",...flags],{encoding:"utf8"});
  return {...f,spec,projects,plan,dir,flags,run,latest,inbox};
}

test("contract batch rejects scope changes, unpinned plans and overlap before discovery",async t=>{
  const f=batchFixture(t);
  const {batch}=await import("./autopilot-batch.mjs");
  const never=()=>{throw Error("unexpected network");};
  const bad=f.flags();bad[3]="0".repeat(64);
  await assert.rejects(batch(bad,never),/plan/i);
  const p={...f.projects[0]};
  for(const change of [{name:".."},{name:"../foreign"},{id:0},{image:"latest"},{contract:"relative"},
    {workspace:"/tmp/plan"},{command:"PRIVATE"},{sha256:"bad"}]){
    f.spec.projects=[{...p,...change}];
    await assert.rejects(batch(f.flags(),never),/plan/i);
  }
  for(const change of [{name:"other"},{name:"STORE",id:2}]){
    f.spec.projects=[p,{...p,...change}];
    await assert.rejects(batch(f.flags(),never),/plan/i);
  }
  f.spec.projects=[p];
  mkdirSync(f.dir,{recursive:true,mode:0o700});
  mkdirSync(join(f.dir,".batch-lock"));
  await assert.rejects(batch(f.flags(),never),/EEXIST/);
  assert(!existsSync(f.latest));
});

test("contract batch never fetches a replacement repository and never exports a missing head",async t=>{
  const f=batchFixture(t);
  f.projects[0].id=77;
  let calls=0;
  const result=await f.run(f.request,()=>{calls++;throw Error("unexpected fetch");});
  assert.equal(calls,0);
  assert.equal(result.exitCode,2);
  assert.equal(result.repositories[0].reason,"identity");
  assert.deepEqual(json(join(f.latest,"metadata/heads.json")),{"sample/store":{id:77,unavailable:true}});
  const missing=f.inbox();
  assert.equal(missing.status,2);
  assert.deepEqual(JSON.parse(missing.stdout).repositories[0].warnings,["head-unavailable"]);
  assert(!existsSync(join(f.latest,"agents/store.json")));
  assert(!existsSync(join(f.latest,"store.json")));
});

test("contract batch invalidates old results, isolates one moving branch and rejects changed contracts",async t=>{
  const f=batchFixture(t,["store","shop"]);
  f.commit(1); f.commit(2);
  f.projects[0].sha256="0".repeat(64);
  f.projects[1].sha256="0".repeat(64);
  let discovery=0,calls=0;
  const result=await f.run(async(url,options)=>{
    if(url.includes("/orgs/") && ++discovery===2)f.commits.set(2,"e".repeat(40));
    return f.request(url,options);
  },input=>{calls++;assert(!input.runtime);return f.analyze(input);});
  assert.equal(calls,2);
  assert.equal(result.exitCode,2);
  assert.deepEqual(result.repositories.map(r=>r.reason),["contract","head-changed"]);
  assert(!existsSync(join(f.latest,"agents/shop.json")));
  assert(!existsSync(join(f.latest,"shop.json")));
  assert.equal(json(join(f.latest,"store.json")).behavior,"unverified");
  assert.equal(f.inbox().status,2);
  let invalidated=false;
  const fail=await f.run(async()=>{
    invalidated=!existsSync(f.latest);
    return new Response(null,{status:403});
  });
  assert.equal(fail.exitCode,2);
  assert(invalidated);
  assert(!existsSync(join(f.latest,"agents/store.json")));
  assert.equal(json(join(f.latest,"metadata/heads.json"))["sample/store"].unavailable,true);
});

test("contract batch delivers a repeated failure then a fresh pass to a real queue",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=batchFixture(t);
    f.commit(1,"audit-store");
    const result=await f.run(undefined,undefined,[...f.flags(),"--file-review"]);
    assert.equal(result.exitCode,1,JSON.stringify(result));
    assert.equal(result.repositories[0].failed,1);
    assert.doesNotMatch(JSON.stringify(result),/price|contract.json|fixture-only/);
    const failed=f.inbox();
    assert.equal(failed.status,3,failed.stderr);
    const [row]=JSON.parse(failed.stdout).repositories;
    assert.equal(row.action.reason,"test-failure");
    assert.deepEqual(row.tests.failures,["POST-2 case 1"]);
    assert.equal(row.head,f.commits.get(1));
    const detailed=f.inbox("--file-review");
    assert.equal(detailed.status,3,detailed.stderr);
    const [review]=JSON.parse(detailed.stdout).repositories;
    assert.equal(review.action.reason,"test-failure");
    assert.equal(review.fileReview.files[0].file,"src/cart.mjs");
    assert.deepEqual(review.fileReview.files[0].examples,{passed:2,failed:1});
    assert.equal(statSync(join(f.latest,"files/store.json")).mode&0o077,0);
    assert.doesNotMatch(readFileSync(join(f.latest,"files/store.json"),"utf8"),/Orders below|subtotal|fixture-only/);
    const file=join(f.parent,"1","src/postage.mjs");
    const source=readFileSync(file,"utf8");
    f.change(1,"src/postage.mjs",source.replace("> 50",">= 50"));
    const next=await f.run();
    assert.equal(next.repositories[0].behavior,"passed",JSON.stringify(next));
    const passed=f.inbox();
    assert.equal(passed.status,0,passed.stderr);
    assert(!existsSync(join(f.latest,"files/store.json")));
    assert.equal(f.inbox("--file-review").status,2);
    assert.equal(JSON.parse(passed.stdout).repositories[0].head,f.commits.get(1));
  });

test("contract batch keeps account identity and metadata separate from repository names",async t=>{
  const f=batchFixture(t,["heads","summary"]);
  delete f.spec.org;
  f.spec.user="Sample";
  for(const p of f.projects){
    f.commit(p.id);
    p.sha256="0".repeat(64);
  }
  const result=await f.run((url,options)=>{
    if(url.includes("/users/")){
      assert.equal(new URL(url).pathname,"/users/sample/repos");
      assert.equal(options.headers.Authorization,undefined);
      return Response.json(f.projects.map(p=>metadata(p.id,p.name)));
    }
    return f.request(url,options);
  });
  assert.equal(result.exitCode,2);
  assert.deepEqual(json(join(f.latest,"metadata/summary.json")),result);
  assert.deepEqual(Object.keys(json(join(f.latest,"metadata/heads.json"))),["sample/heads","sample/summary"]);
  for(const p of f.projects){
    const file=join(f.latest,p.name+".json");
    assert.equal(statSync(file).mode&0o077,0);
    assert.equal(json(file).stage,"contract");
  }
  assert.equal(f.inbox().status,2);
});

test("contract batch withholds even a completed review if final public discovery fails",async t=>{
  const f=batchFixture(t);
  f.commit(1);
  f.projects[0].sha256="0".repeat(64);
  let discovery=0;
  const result=await f.run((url,options)=>{
    if(url.includes("/orgs/") && ++discovery===2)return new Response(null,{status:403});
    return f.request(url,options);
  });
  assert.equal(discovery,2);
  assert.equal(result.repositories[0].reason,"head-unavailable");
  assert(!existsSync(join(f.latest,"agents/store.json")));
  assert(!existsSync(join(f.latest,"store.json")));
  assert.equal(json(join(f.latest,"metadata/heads.json"))["sample/store"].unavailable,true);
});

test("contract batch probes one public HEAD without credentials or repository-supplied URLs",async()=>{
  const {publicHead}=await import("./autopilot-batch.mjs");
  const head="a".repeat(40);
  assert.equal(publicHead("sample/store","/tmp",(command,args,options)=>{
    assert.equal(command,"git");
    assert.deepEqual(args.slice(-5),["ls-remote","--exit-code","--","https://github.com/sample/store.git","HEAD"]);
    assert(args.includes("http.followRedirects=false"));
    assert.deepEqual(Object.keys(options.env).sort(),["GIT_ALLOW_PROTOCOL","GIT_CEILING_DIRECTORIES","GIT_CONFIG_GLOBAL",
      "GIT_CONFIG_NOSYSTEM","GIT_TERMINAL_PROMPT","PATH"]);
    assert.equal(options.env.GIT_ALLOW_PROTOCOL,"https");
    assert.equal(options.env.GIT_TERMINAL_PROMPT,"0");
    assert.equal(options.cwd,"/tmp");
    return head+"\tHEAD\n";
  }),head);
  for(const output of ["",head+"\tmain\n",head+"\tHEAD\n"+head+"\tHEAD\n","0".repeat(40)+"\tHEAD\n"]){
    assert.throws(()=>publicHead("sample/store","/tmp",()=>output));
  }
  assert.throws(()=>publicHead("sample/../unsafe","/tmp",assert.fail),/plan/i);
});

test("agent queue preserves all selected projects when a batch cannot confirm one HEAD",t=>{
  const q=queueFixture(t);
  q.add("current");q.add("old");
  const old=q.pins["sample/old"];
  q.pins["sample/old"]={id:old.id,unavailable:true};
  writeFileSync(q.heads,JSON.stringify(q.pins));
  const rows=q.read(2,"--tests");
  assert.equal(rows[0].repository,"sample/old");
  assert.deepEqual(rows[0].warnings,["head-unavailable"]);
  assert(!rows[0].review && !rows[0].tests);
  assert.equal(rows[1].tests.behavior,"passed");
  for(const entry of [{...old,unavailable:true},{id:old.id,unavailable:false},{id:1,unavailable:true}]){
    writeFileSync(q.heads,JSON.stringify({...q.pins,"sample/old":entry}));
    assert.equal(q.run("--json").status,1);
  }
});

function fileReviewFixture(t){
  const q=queueFixture(t);
  const findings=[
    {file:"covered.py",rule:"testing.no-import",line:1},
    {file:"helper.py",rule:"quality.empty-catch",line:8},
    ...Array.from({length:14},(_,i)=>({file:"part"+i+".py",rule:"testing.no-import",line:1})),
    {file:"errors.py",rule:"quality.empty-catch",line:31},
    {file:"errors.py",rule:"quality.empty-catch",line:9},
    {file:"errors.py",rule:"testing.no-import",line:1},
    {file:"../PRIVATE",rule:"testing.no-import",line:1},
  ].map(f=>({...f,priority:"review",action:"PRIVATE"}));
  const spec={version:1,requirements:[{id:"TOTAL",cases:[{module:"covered.py",export:"PRIVATE",args:["PRIVATE"]}]}]};
  const bytes=Buffer.from(JSON.stringify(spec));
  const sha256=createHash("sha256").update(bytes).digest("hex");
  q.add("one",{tasks:[item(findings[0],"inventory")],findings:findings.length},{contractSha256:sha256});
  const brief=json(join(q.dir,"agents/one.json")),tests=json(join(q.dir,"one.json"));
  mkdirSync(join(q.dir,"files"));
  const file=join(q.dir,"files/one.json");
  const report={headCommit:q.head,scope:"nightly",behavior:"unverified",findings};
  mkdirSync(join(q.dir,"metadata"));
  function write(data){
    const raw=JSON.stringify(data);
    writeFileSync(file,raw);
    const filesSha256=createHash("sha256").update(raw).digest("hex");
    writeFileSync(join(q.dir,"metadata/summary.json"),JSON.stringify({version:1,repositories:[
      {repository:brief.repository,id:tests.id,head:tests.head,behavior:tests.behavior,total:tests.total,
        failed:tests.failed,filesSha256}]}));
  }
  return {...q,brief,tests,file,report,bytes,write};
}

test("file review ranks repeated silent failures beyond the brief and separates contract evidence",async t=>{
  const q=fileReviewFixture(t);
  const {fileReview}=await import("./autopilot-batch.mjs");
  const data=fileReview(q.brief,q.tests,q.report,q.bytes);
  assert.doesNotMatch(JSON.stringify(data),/PRIVATE|suggestion|verify/);
  q.write(data);
  const flags=["--tests","--file-review"];
  const [row]=q.read(0,...flags);
  assert.equal(row.review.findings,20);
  assert.equal(row.review.task.file,"errors.py");
  assert.equal(row.review.task.line,9);
  assert.match(row.action.suggestion,/fallback/);
  assert.equal(row.fileReview.files.length,5);
  assert.equal(row.fileReview.omittedFiles,12);
  assert.equal(row.fileReview.unlocated,1);
  assert.equal(row.fileReview.withoutImportPath,16);
  assert.equal(row.fileReview.emptyHandlersWithoutImportPath,2);
  assert.deepEqual(row.fileReview.files[0].rules.find(r=>r.rule==="quality.empty-catch").lines,[9,31]);
  const all=q.read(0,...flags,"--all-files")[0].fileReview;
  assert.equal(all.files.length,17);
  assert.equal(all.files.at(-1).file,"covered.py");
  assert.match(all.files.at(-1).rules[0].verify,/branch coverage/);
  assert.deepEqual(all.files.at(-1).examples,{passed:1,failed:0});
  assert.equal(all.files.reduce((n,f)=>n+f.findings,0)+all.unlocated,20);
  assert.doesNotMatch(q.run(...flags).stdout,/PRIVATE/);
  assert.match(q.run(...flags).stdout,/errors.py/);
  assert.match(q.run(...flags).stdout,/alchemi_trace_tests with embeddedPython/);
  assert.equal(q.read(0,"--tests")[0].fileReview,undefined);
});

test("file review checks report bytes, case identities, counts, flags and project scope",async t=>{
  const q=fileReviewFixture(t);
  const {fileReview}=await import("./autopilot-batch.mjs");
  const data=fileReview(q.brief,q.tests,q.report,q.bytes);
  assert.throws(()=>fileReview(q.brief,q.tests,q.report,Buffer.from("PRIVATE")));
  assert.throws(()=>fileReview(q.brief,q.tests,{...q.report,headCommit:"c".repeat(40)},q.bytes));
  const read=()=>q.read(2,"--tests","--file-review")[0];
  const check=()=>{
    const row=read();
    assert(row.warnings.includes("file-review-unavailable"));
    assert.equal(row.fileReview,undefined);
    assert.equal(row.tests.behavior,"passed");
    assert.equal(row.action.reason,"refresh-file-review");
  };
  check();
  for(const bad of [{version:true},{id:2},{head:"b".repeat(40)},{repository:"sample/other"},
    {briefSha256:"f".repeat(64)},{testsSha256:"e".repeat(64)},{prose:"PRIVATE"},
    {findings:data.findings.slice(1)},{examples:[...data.examples,...data.examples]},
    {examples:[{file:"other.py",label:"PRIVATE case 1"}]},
    {findings:[{...data.findings[0],file:"../PRIVATE"},...data.findings.slice(1)]}]){
    q.write({...data,...bad});
    check();
  }
  q.write(data);
  writeFileSync(q.file,JSON.stringify({...data,examples:[{...data.examples[0],file:"errors.py"}]}));
  check();
  q.write(data);
  writeFileSync(join(q.dir,"one.json"),JSON.stringify({...q.tests,contractSha256:"d".repeat(64)}));
  check();
  assert.equal(q.run("--file-review").status,2);
  assert.equal(q.run("--all-files").status,2);
});

test("embedded Python batch keeps static sites independent of test failures and file details",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=batchFixture(t);
    f.commit(1,"audit-store");
    f.change(1,"src/calc.py","def calc(): return 42");
    f.change(1,"test_calc.py",`import subprocess
from pathlib import Path
subprocess.run(["python", "-c", r"""
import sys
sys.path.insert(0,sys.argv[1])
import calc
raise Exception("PRIVATE_BODY")
""", str(Path(__file__).parent / "src")])
`);
    const args=["--file-review","--embedded-python"];
    const result=await f.run(undefined,undefined,[...f.flags(),...args]);
    assert.equal(result.exitCode,1,JSON.stringify(result));
    assert.equal(result.repositories[0].failed,1);
    const path=join(f.latest,"hints/store.json");
    assert.equal(statSync(path).mode&0o077,0);
    assert.doesNotMatch(readFileSync(path,"utf8"),/PRIVATE/);
    const full=f.inbox(...args,"--all-files");
    assert.equal(full.status,3,full.stderr);
    const [row]=JSON.parse(full.stdout).repositories;
    assert.equal(row.action.reason,"test-failure");
    assert.equal(row.fileReview.embeddedPython.sites,1);
    assert.deepEqual(row.fileReview.files.find(f=>f.file==="src/calc.py").embeddedPython.sites,
      [{test:"test_calc.py",callLine:3,launchLine:3,importLine:6}]);
    writeFileSync(path,readFileSync(path,"utf8")+" ");
    const bad=f.inbox(...args);
    assert.equal(bad.status,2);
    const [incomplete]=JSON.parse(bad.stdout).repositories;
    assert.equal(incomplete.action.reason,"test-failure");
    assert.equal(incomplete.tests.failed,1);
    assert(incomplete.fileReview.files.length);
    assert.deepEqual(incomplete.warnings,["python-hints-unavailable"]);
    assert.equal(f.inbox("--file-review").status,3);

    // Loss at the producer must preserve all independently valid evidence.
    const unavailable=await f.run(undefined,async input=>{
      const result=await f.analyze(input);
      if (!input.runtime) rmSync(join(input.output,"python-hints.json"));
      return result;
    },[...f.flags(),...args]);
    assert.equal(unavailable.exitCode,2);
    assert.equal(unavailable.repositories[0].reason,"python-hints-unavailable");
    assert.equal(unavailable.repositories[0].failed,1);
    assert(!existsSync(path));
    assert.equal(f.inbox(...args).status,2);
    assert.equal(f.inbox("--file-review").status,3);
  });

test("embedded Python flags only select static nightly inventories",async t=>{
  const f=batchFixture(t);
  const {batch}=await import("./autopilot-batch.mjs");
  const never=()=>{throw Error("unexpected network");};
  await assert.rejects(batch([...f.flags(),"--embedded-python"],never),/plan/i);
  await assert.rejects(batch([...f.flags(),"--file-review","--embedded-python","--embedded-python"],never),/plan/i);
  for (const extra of [{runtime:{}},{base:"a".repeat(40)},{render:{}},{selected:never}]) {
    await assert.rejects(inspect({repository:"sample/store",head:"b".repeat(40),env,embeddedPython:true,...extra},never),
      /static nightly inventory/);
  }
});

test("embedded Python hints reject drift, unsafe paths and invented coverage claims",async t=>{
  const q=fileReviewFixture(t);
  const {fileReview,pythonHints}=await import("./autopilot-batch.mjs");
  const files=fileReview(q.brief,q.tests,q.report,q.bytes);
  q.write(files);
  const path=join(q.dir,"hints/one.json"),summary=join(q.dir,"metadata/summary.json");
  mkdirSync(join(q.dir,"hints"));
  const sha=raw=>createHash("sha256").update(raw).digest("hex");
  const meta=json(summary),row=meta.repositories[0];
  const snapshotId="b".repeat(64),sites=[{test:"test_one.py",callLine:4,launchLine:1,importLine:7}];
  const modules=Object.fromEntries(files.findings.filter(f=>f.file&&f.file.endsWith(".py")&&f.rule==="testing.no-import")
    .map(f=>[f.file,{total:0,truncated:false,sites:[]}]));
  const hit=modules["errors.py"]={total:1,truncated:false,sites};
  const source={version:1,headCommit:q.head,snapshotId,behavior:"unverified",modules};
  const report={...q.report,snapshotId,impact:{tests:["test_one.py"]}};
  const record=pythonHints(source,report,files);
  assert.throws(()=>pythonHints({...source,snapshotId:"c".repeat(64)},report,files));
  assert.throws(()=>pythonHints({...source,headCommit:"1".repeat(40)},report,files));
  const flags=["--tests","--file-review","--embedded-python"];
  const save=data=>{
    const raw=JSON.stringify({...data,filesSha256:row.filesSha256});
    writeFileSync(path,raw);
    row.pythonHintsSha256=sha(raw);
    row.pythonSnapshotId=snapshotId;
    writeFileSync(summary,JSON.stringify(meta));
  };
  save(record);
  const [good]=q.read(0,...flags);
  assert.deepEqual(good.fileReview.files[0].embeddedPython,hit);
  assert.equal(good.fileReview.embeddedPython.behavior,"unverified");
  assert.match(q.run(...flags).stdout,/test_one.py.*7/);
  assert.equal(q.read(0,"--tests","--file-review")[0].fileReview.embeddedPython,undefined);
  assert.equal(q.run("--tests","--embedded-python").status,2);
  for(const bad of [{...hit,total:0},{...hit,truncated:true},{...hit,behavior:"passed"},
     {total:2,truncated:false,sites:[...sites,...sites]}, ...[{test:"../PRIVATE.py"},{test:"errors.py"},
     {test:"other.ts"},{importLine:4},{callLine:true},{launchLine:0},{body:"PRIVATE"}]
      .map(change=>({...hit,sites:[{...sites[0],...change}]}))]){
    const altered={...modules,"errors.py":bad};
    assert.throws(()=>pythonHints({...source,modules:altered},report,files));
    save({...record,modules:altered});
    const [item]=q.read(2,...flags);
    assert.deepEqual(item.warnings,["python-hints-unavailable"]);
    assert.equal(item.fileReview.embeddedPython,undefined);
    assert.equal(item.tests.behavior,"passed");
  }
  for(const change of [{modules:{}},{behavior:"passed"},{id:2},{snapshotId:"a".repeat(64)},
      {repository:"other/one"},{headCommit:"d".repeat(40)},{modules:{...modules,"unknown.py":hit}}]){
    save({...record,...change});
    assert.equal(q.read(2,...flags)[0].fileReview.embeddedPython,undefined);
  }
  save(record);
  row.reason="python-hints-unavailable";
  writeFileSync(summary,JSON.stringify(meta));
  const [missing]=q.read(2,...flags);
  assert.equal(missing.fileReview.files.length,5);
  assert.equal(missing.action.reason,"refresh-python-hints");
});

function handoffCheckout(f,id,name) {
  const cwd=join(f.parent,String(id));
  execFileSync("git",["config","--local","remote.origin.url","git@github.com:Sample/"+name+".git"],{cwd});
  return (...args)=>spawnSync(resolve("tools/alchemi-inbox"),["--handoff",join(f.latest,"handoffs",String(id)),
    "--json",...args],{cwd,encoding:"utf8"});
}

test("project handoffs isolate incomplete jobs and bind checkout origin, commit and generation",async t=>{
  const f=batchFixture(t,["heads","summary"]);
  for(const p of f.projects) {
    f.commit(p.id);
    p.sha256="0".repeat(64);
  }
  const read=handoffCheckout(f,1,"heads");
  const args=[...f.flags(),"--handoffs"];
  const result=await f.run(undefined,undefined,args);
  assert.equal(result.exitCode,2);
  const dir=join(f.latest,"handoffs/1");
  const meta=join(dir,"metadata/summary.json");
  const summary=json(meta);
  assert.equal(summary.planSha256,undefined);
  assert.deepEqual(summary.repositories,[result.repositories[0]]);
  assert.equal(summary.exitCode,2);
  assert.deepEqual(Object.keys(json(join(dir,"metadata/heads.json"))),["sample/heads"]);
  assert(!existsSync(join(dir,"agents/summary.json")));
  assert(!existsSync(join(dir,"summary.json")));
  assert.equal(statSync(dir).mode&0o077,0);
  assert.equal(statSync(meta).mode&0o077,0);
  assert.equal(statSync(join(dir,"agents/heads.json")).nlink,1);
  const current=read();
  assert.equal(current.status,2,current.stderr);
  const data=JSON.parse(current.stdout);
  assert.equal(data.source,"handoff");
  assert.equal(data.checkoutCommit,f.commits.get(1));
  assert.deepEqual(data.repositories,[JSON.parse(f.inbox().stdout).repositories.find(r=>r.id===1)]);
  assert.doesNotMatch(current.stdout,/sample\/summary/);
  function withheld(output){
    assert.equal(output.status,2,output.stderr);
    assert.equal(output.stdout,"");
  }
  withheld(read("--repo","sample/heads"));
  withheld(read("--github"));
  withheld(read("--queue"));
  withheld(read("--host","invalid"));
  withheld(read("--directory",dir));
  withheld(handoffCheckout(f,1,"summary")());
  handoffCheckout(f,1,"heads");
  writeFileSync(meta,JSON.stringify({...summary,repositories:result.repositories}));
  withheld(read());
  writeFileSync(meta,JSON.stringify({...summary,generatedAt:"2020-04-21T00:00:00Z"}));
  withheld(read());
  writeFileSync(meta,JSON.stringify(summary));
  const copy=join(f.parent,"1","inside");
  cpSync(dir,copy,{recursive:true});
  withheld(spawnSync(resolve("tools/alchemi-inbox"),["--handoff",copy],{cwd:join(f.parent,"1"),encoding:"utf8"}));
  f.change(1,"index.js","export const x=0;");
  withheld(read());
  await f.run(undefined,undefined,[...f.flags()]);
  assert(!existsSync(join(f.latest,"handoffs")));
  withheld(read());
});

test("project handoffs never deliver stale evidence after a branch change",async t=>{
  const f=batchFixture(t);
  f.commit(1);
  const read=handoffCheckout(f,1,"store");
  f.projects[0].sha256="0".repeat(64);
  let discovery=0;
  const result=await f.run(async(url,opts)=>{
    if(url.includes("/orgs/") && ++discovery===2)f.commits.set(1,"e".repeat(40));
    return f.request(url,opts);
  },undefined,[...f.flags(),"--handoffs"]);
  assert.equal(result.repositories[0].reason,"head-changed");
  assert(!existsSync(join(f.latest,"handoffs/1/agents/store.json")));
  assert(!existsSync(join(f.latest,"handoffs/1/store.json")));
  assert.equal(read().status,2);
  assert.equal(read().stdout,"");
});

test("project handoff carries isolated failures and hints, then refreshes on the corrected commit",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=batchFixture(t,["store","other"]);
    f.commit(1,"audit-store");
    f.commit(2);
    f.projects[1].sha256="0".repeat(64);
    const read=handoffCheckout(f,1,"store");
    const flags=[...f.flags(),"--handoffs","--embedded-python"];
    const first=await f.run(undefined,undefined,flags);
    assert.equal(first.exitCode,2);
    const dir=join(f.latest,"handoffs/1");
    assert.equal(json(join(dir,"metadata/summary.json")).exitCode,1);
    const current=read("--all-files");
    assert.equal(current.status,3,current.stderr);
    const [row]=JSON.parse(current.stdout).repositories;
    assert.equal(row.action.reason,"test-failure");
    assert.deepEqual(row.tests.failures,["POST-2 case 1"]);
    assert.deepEqual(row,JSON.parse(f.inbox("--file-review","--embedded-python","--all-files").stdout).repositories.find(r=>r.id===1));
    for (const suffix of ["store.json","agents/store.json","files/store.json","hints/store.json"]){
      assert.deepEqual(readFileSync(join(dir,suffix)),readFileSync(join(f.latest,suffix)));
      assert(!existsSync(join(dir,suffix.replace("store","other"))));
    }
    // A still-fresh receipt for the very same commit can be from a different run.
    const receipt=join(dir,"store.json"),bytes=readFileSync(receipt);
    writeFileSync(receipt,JSON.stringify({...json(receipt),generatedAt:new Date().toISOString()})+"\n");
    const mixed=read();
    assert.equal(mixed.status,2,mixed.stderr);
    const [stale]=JSON.parse(mixed.stdout).repositories;
    assert.equal(stale.tests,undefined);
    assert.equal(stale.review.findings,row.review.findings);
    assert.deepEqual(stale.warnings,["tests-unavailable"]);
    writeFileSync(receipt,bytes);
    const hints=join(dir,"hints/store.json");
    rmSync(hints);
    symlinkSync(join(f.latest,"hints/store.json"),hints);
    const broken=read();
    assert.equal(broken.status,2);
    const [retained]=JSON.parse(broken.stdout).repositories;
    assert.equal(retained.action.reason,"test-failure");
    assert.equal(retained.tests.failed,1);
    assert.deepEqual(retained.warnings,["python-hints-unavailable"]);
    const file=join(f.parent,"1","src/postage.mjs");
    f.change(1,"src/postage.mjs",readFileSync(file,"utf8").replace("> 50",">= 50"));
    assert.equal(read().stdout,"");
    await f.run(undefined,undefined,flags);
    const passed=read();
    assert.equal(passed.status,0,passed.stderr);
    assert.equal(JSON.parse(passed.stdout).repositories[0].tests.behavior,"passed");
    assert.equal(json(join(dir,"metadata/summary.json")).exitCode,0);
  });

test("Rust batch requires both opt-ins and a private pinned approval",async t=>{
  const f=batchFixture(t);
  const never=()=>assert.fail("unexpected discovery");
  const flags=()=>[...f.flags(),"--rust-suites"];
  await assert.rejects(f.run(never,never,flags()),/plan/i);
  const rust={report:join(f.parent,"rust.json"),sha256:"c".repeat(64),image:"sha256:"+"c".repeat(64)};
  const [p]=f.projects;
  p.rust=rust;
  await assert.rejects(f.run(never,never,f.flags()),/plan/i);
  await assert.rejects(f.run(never,never,[...flags(),"--rust-suites"]),/plan/i);
  for(const bad of [{report:"relative"},{sha256:"bad"},{image:"latest"},{socket:"extra"}]){
    p.rust={...rust,...bad};
    await assert.rejects(f.run(never,never,flags()),/plan/i);
  }
  const following=()=>[...flags(),"--rust-follow-inputs"];
  for (const followInputs of [false,null,1,"true",undefined]) {
    p.rust={...rust,followInputs};
    await assert.rejects(f.run(never,never,following()),/plan/i);
  }
  p.rust={...rust,followInputs:true};
  await assert.rejects(f.run(never,never,flags()),/plan/i);
  await assert.rejects(f.run(never,never,[...following(),"--rust-follow-inputs"]),/plan/i);
  const comparisons=()=>[...flags(),"--rust-comparisons"];
  p.rust=rust;
  await assert.rejects(f.run(never,never,comparisons()),/plan/i);
  for (const compareImage of [rust.image,"latest",null]) {
    p.rust={...rust,compareImage};
    await assert.rejects(f.run(never,never,comparisons()),/plan/i);
  }
  p.rust={...rust,compareImage:"sha256:"+"d".repeat(64)};
  await assert.rejects(f.run(never,never,flags()),/plan/i);
  await assert.rejects(f.run(never,never,[...comparisons(),"--rust-comparisons"]),/plan/i);
  p.rust=rust;
  p.sha256="0".repeat(64);
  f.commit(1);
  const result=await f.run(undefined,input=>{
    assert(!input.runtime && !input.selected);
    return f.analyze(input);
  },flags());
  assert.equal(result.exitCode,2);
  assert.deepEqual(result.repositories[0].rust,{behavior:"unverified"});
  const queue=f.inbox("--rust-suites");
  assert.equal(queue.status,2,queue.stderr);
  assert(JSON.parse(queue.stdout).repositories[0].warnings.includes("rust-unavailable"));
});

test("Rust batch preserves guard evidence, failures and passing contracts without renewing approval",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || process.env.ALCHEMI_RUST_MCP!=="1"},async t=>{
    const f=batchFixture(t);
    f.commit(1,"audit-store");
    const cwd=join(f.parent,"1"),report=join(f.parent,"rust.json"),image=process.env.ALCHEMI_RUST_IMAGE;
    const read=handoffCheckout(f,1,"store");
    const source=join(cwd,"src/postage.mjs");
    f.change(1,"src/postage.mjs",readFileSync(source,"utf8").replace("> 50",">= 50"));
    const digest=b=>createHash("sha256").update(b).digest("hex");
    const approve=(body,probe=false)=>{
      f.change(1,"guard.rs",'#[test] fn hidden_case(){ '+body+' }');
      const bytes=execFileSync(resolve("target/release/alchemi"),["rust-test",cwd,"--head",f.commits.get(1),
        "--standalone","guard.rs","--sandbox-image",image,"--plan",...(probe?["--probe-returns","guard.rs"]:[])]);
      writeFileSync(report,bytes,{mode:0o600});
      f.projects[0].rust={image,report,sha256:digest(bytes)};
    };
    const batch=analyze=>f.run(undefined,analyze,[...f.flags(),"--rust-suites","--handoffs"]);
    approve('if true {return;} panic!("PRIVATE_FAILURE");',true);
    const guarded=await batch();
    assert.equal(guarded.exitCode,2);
    const dir=join(f.latest,"handoffs/1"),path=join(dir,"rust/store.json"),meta=join(dir,"metadata/summary.json");
    const get=()=>JSON.parse(read().stdout).repositories[0];
    const saved=get();
    assert.equal(saved.tests.behavior,"passed");
    assert.equal(saved.rust.reason,"earlyReturnObserved");
    assert.equal(saved.rust.passed,1);
    assert.deepEqual(saved.rust.returnedEarly,[1]);
    assert.equal(saved.action.reason,"rust-guards");
    assert.deepEqual(JSON.parse(f.inbox("--rust-suites","--file-review").stdout).repositories[0],saved);
    const bytes=readFileSync(path,"utf8"),summary=json(meta);
    assert.doesNotMatch(bytes,/guard.rs|PRIVATE|hidden_case|fixtures|inputs|\/Users\//);
    const setup=()=>spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir,"--rust-report",report,
      "--rust-report-sha256",f.projects[0].rust.sha256],{cwd,encoding:"utf8"});
    const config=setup();
    assert.equal(config.status,0,config.stderr);
    assert.doesNotMatch(config.stdout,/socket|--rust-image/);
    // A missing contract image cannot grant access to the independent Rust suite.
    const contractPath=join(dir,"store.json"),contract=readFileSync(contractPath);
    const interrupted=structuredClone(summary),[entry]=interrupted.repositories;
    const stub=JSON.stringify({version:1,kind:"contract",repository:entry.repository,generatedAt:summary.generatedAt,
      head:null,stage:"review",behavior:"unverified"})+"\n";
    delete entry.total;
    delete entry.failed;
    Object.assign(entry,{behavior:"unverified",reason:"review",imageIssue:{status:"unlisted",roles:["contract"]}});
    interrupted.digests.tests=digest(stub);
    writeFileSync(contractPath,stub);
    writeFileSync(meta,JSON.stringify(interrupted)+"\n");
    assert.equal(spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir],{cwd}).status,2);
    const partial=setup();
    assert.equal(partial.status,0,partial.stderr);
    writeFileSync(contractPath,contract);
    writeFileSync(meta,JSON.stringify(summary)+"\n");
    const plain={stage:"buildUnavailable"},hit={...plain,oomLimitMiB:2048};
    const low={...plain,lowSpaceLimitMiB:1024},both={...hit,...low};
    const deadline={stage:"runnerDeadline",limitSeconds:60};
    for (const phase of ["original","returnProbe"]) {
      for (const attempts of [[hit,hit],[hit,plain],[plain,hit],[plain,plain],
        [low,low],[hit,low],[both,hit],[low,both],[both,both],[deadline,deadline],[deadline,plain]]) {
        const timed=attempts.every(a=>a===deadline);
        const r=JSON.parse(bytes);
        const probe=r.report.returnProbe;
        probe.returnedEarly=[];
        if (phase==="original") {
          r.report.reason=timed?"runnerDeadline":attempts.includes(deadline)?"inconsistentRuns":"buildUnavailable";
          r.report.attempts=attempts;
          probe.attempts=[];
        } else {
          r.report.reason="returnProbeIncomplete";
          probe.attempts=attempts;
        }
        const data=JSON.stringify(r)+"\n";
        const altered=structuredClone(summary);
        altered.repositories[0].rust.receiptSha256=digest(data);
        writeFileSync(path,data);
        writeFileSync(meta,JSON.stringify(altered)+"\n");
        const row=get();
        const repeated=attempts.every(a=>a.oomLimitMiB);
        const storage=attempts.every(a=>a.lowSpaceLimitMiB);
        assert.equal(row.rust.behavior,"unverified");
        assert.deepEqual(row.rust.buildOom,repeated?{phase,limitMiB:2048}:undefined);
        assert.deepEqual(row.rust.buildLowSpace,storage?{phase,limitMiB:1024}:undefined);
        assert.deepEqual(row.rust.runnerDeadline,timed?{phase,limitSeconds:60}:undefined);
        assert.equal(row.action.reason,repeated?"rust-memory":storage?"rust-storage":timed?"rust-deadline":"check-rust");
        assert.equal(row.action.suggestion.includes("60-second host deadline"),timed);
        assert.equal(row.action.suggestion.includes("2 GiB"),repeated);
        assert.equal(row.action.suggestion.includes("1% free"),storage);
        assert.equal(row.action.suggestion.includes("instrumented"),(repeated || storage || timed) && phase==="returnProbe");
        if ((repeated && storage) || timed) {
          const configured=setup();
          assert.equal(configured.status,0,configured.stderr);
          assert.doesNotMatch(configured.stdout,/socket|--rust-image|PRIVATE/);
        }
      }
    }
    for (const edit of [r=>r.head="f".repeat(40),r=>r.id=2,r=>r.report.attempts.pop(),
      r=>{r.report.reason="returnProbeIncomplete";r.report.returnProbe.returnedEarly=[];
        r.report.returnProbe.attempts=[deadline,{...deadline,limitSeconds:240}];},
      r=>{r.report.reason="buildUnavailable";r.report.attempts=[low,{...low,lowSpaceLimitMiB:3072}];
        r.report.returnProbe.attempts=[];r.report.returnProbe.returnedEarly=[];},
      r=>r.report.attempts[0].failed=1,r=>r.report.returnProbe.returnedEarly=[],
      r=>r.report.reason="repeatedPass",r=>r.report.private="PRIVATE",r=>r.generatedAt="2020-01-01T00:00:00Z"]){
      const r=JSON.parse(bytes);
      edit(r);
      const data=JSON.stringify(r)+"\n";
      writeFileSync(path,data);
      const altered=structuredClone(summary);
      altered.repositories[0].rust.receiptSha256=digest(data);
      writeFileSync(meta,JSON.stringify(altered)+"\n");
      const row=get();
      assert(!row.rust && row.warnings.includes("rust-unavailable"));
      assert.equal(row.tests.behavior,"passed");
    }
    writeFileSync(meta,JSON.stringify(summary)+"\n");
    writeFileSync(path,bytes);
    f.change(1,"other.txt","new branch tip");
    const moved=await batch(input=>{assert(!input.selected);return f.analyze(input);});
    assert.equal(moved.exitCode,2);
    assert(!existsSync(path));
    assert(get().warnings.includes("rust-approval-required"));
    assert.equal(setup().status,2,"an obsolete approval must not become a launch binding");
    const pending=spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir],{cwd,encoding:"utf8"});
    assert.equal(pending.status,0,pending.stderr);
    assert.match(pending.stderr,/Rust approval/);
    assert.doesNotMatch(pending.stdout,/--rust-|socket/);
    const follow=()=>f.run(undefined,undefined,[...f.flags(),"--rust-suites","--handoffs","--rust-follow-inputs"]);
    const approval=json(report);
    f.projects[0].rust.followInputs=true;
    assert.equal((await follow()).exitCode,2);
    assert.equal(get().rust.approvedHead,approval.headCommit);
    assert.equal(json(path).head,f.commits.get(1));
    assert.notEqual(json(path).report.snapshotId,approval.snapshotId);
    assert.equal(get().rust.reason,"earlyReturnObserved");
    const followed=setup();
    assert.equal(followed.status,0,followed.stderr);
    const changed=json(meta);
    changed.repositories[0].rust.approvedHead=f.commits.get(1);
    writeFileSync(meta,JSON.stringify(changed)+"\n");
    assert(get().warnings.includes("rust-unavailable"));
    f.change(1,"guard.rs","#[test] fn changed() {}");
    assert.equal((await follow()).exitCode,2);
    assert(!existsSync(path));
    assert(get().warnings.includes("rust-approval-required"));
    assert.equal(get().tests.behavior,"passed");
    assert.deepEqual(json(report),approval);
    approve('panic!("PRIVATE_FAILURE");');
    assert.equal((await batch()).exitCode,1);
    assert.equal(get().action.reason,"rust-failure");
    assert.equal(read().status,3);
    approve("assert_eq!(3,3);");
    assert.equal((await batch()).exitCode,0);
    assert.equal(get().rust.behavior,"passed");
    assert.equal(read().status,0);
  });

test("Rust batch keeps ignored tests visible and reports an expanded failure separately",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || process.env.ALCHEMI_RUST_MCP!=="1"},async t=>{
    const f=batchFixture(t),image=process.env.ALCHEMI_RUST_IMAGE;
    f.commit(1,"audit-store");
    const cwd=join(f.parent,"1"),report=join(f.parent,"release.json");
    const read=handoffCheckout(f,1,"store");
    f.change(1,"src/postage.mjs",readFileSync(join(cwd,"src/postage.mjs"),"utf8").replace("> 50",">= 50"));
    f.change(1,"Cargo.toml",'[package]\nname="shop"\nversion="0.1.0"\nedition="2024"\n');
    f.change(1,"Cargo.lock",'version=4\n[[package]]\nname="shop"\nversion="0.1.0"\n');
    const digest=b=>createHash("sha256").update(b).digest("hex");
    for (const fail of [false,true]) {
      f.change(1,"src/lib.rs",`#[test] fn regular(){assert!(!cfg!(debug_assertions));}
        #[test] #[ignore] fn private_case(){assert!(!${fail});}`);
      const plan=execFileSync(resolve("target/release/alchemi"),["rust-test",cwd,"--head",f.commits.get(1),
        "--package","shop","--release-build","--check-ignored","--min-tests","2","--sandbox-image",image,"--plan"]);
      writeFileSync(report,plan,{mode:0o600});
      f.projects[0].rust={image,report,sha256:digest(plan)};
      const result=await f.run(undefined,undefined,[...f.flags(),"--rust-suites","--handoffs"]);
      assert.equal(result.exitCode,fail?1:2);
      const dir=join(f.latest,"handoffs/1"),path=join(dir,"rust/store.json");
      assert.equal(json(path).report.buildProfile,"release");
      assert.doesNotMatch(readFileSync(path,"utf8"),/private_case|signature|control|lib\.rs/);
      const row=JSON.parse(read().stdout).repositories[0];
      assert.equal(row.rust.ignored,1);
      assert.equal(row.rust.behavior,fail?"failed":"unverified");
      assert.deepEqual(row.rust.ignoredReplay,{status:fail?"failed":"passed",passed:fail?1:2,failed:fail?1:0});
      assert.equal(row.action.reason,fail?"rust-replay-failure":"rust-ignored");
      assert.deepEqual(JSON.parse(f.inbox("--rust-suites","--file-review").stdout).repositories[0],row);
      const configured=spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir,"--rust-report",report,
        "--rust-report-sha256",digest(plan)],{cwd,encoding:"utf8"});
      assert.equal(configured.status,0,configured.stderr);
      assert.doesNotMatch(configured.stdout,/socket|--rust-image|private_case/);
    }
  });

test("Rust memory advice separates the type check from running tests",()=>{
  const advice=(phase,profile)=>execFileSync("python3",["-c",
    'import runpy,json,sys; print(runpy.run_path("tools/alchemi-inbox")["queue_action"](json.load(sys.stdin))[2])'],
    {encoding:"utf8",input:JSON.stringify({review:{blockers:0},rust:{behavior:"unverified",buildProfile:profile,
      buildOom:{limitMiB:6144,phase}}})});
  assert.match(advice("original","lean"),/rust-check --plan.*still needs rust-test/);
  assert.doesNotMatch(advice("returnProbe","lean"),/rust-check/);
  assert.doesNotMatch(advice("original","large"),/rust-check/);
});

test("Rust batch reconstructs a lean Cargo plan and keeps the selected budget across handoff",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || process.env.ALCHEMI_RUST_MCP!=="1"},async t=>{
    const f=batchFixture(t),image=process.env.ALCHEMI_RUST_IMAGE;
    f.commit(1,"audit-store");
    const cwd=join(f.parent,"1"),report=join(f.parent,"lean.json");
    const read=handoffCheckout(f,1,"store");
    f.change(1,"src/postage.mjs",readFileSync(join(cwd,"src/postage.mjs"),"utf8").replace("> 50",">= 50"));
    f.change(1,"Cargo.toml",'[package]\nname="shop"\nversion="0.1.0"\nedition="2024"\n');
    f.change(1,"Cargo.lock",'version=4\n[[package]]\nname="shop"\nversion="0.1.0"\n');
    f.change(1,"src/lib.rs",`#[test] fn check_budget() {
      assert_eq!(std::env::var("CARGO_BUILD_JOBS").unwrap(),"1");
      assert_eq!(std::env::var("CARGO_PROFILE_TEST_CODEGEN_UNITS").unwrap(),"512");
    }`);
    const digest=b=>createHash("sha256").update(b).digest("hex");
    const plan=execFileSync(resolve("target/release/alchemi"),["rust-test",cwd,"--head",f.commits.get(1),
      "--package","shop","--lean-build","--sandbox-image",image,"--plan"]);
    writeFileSync(report,plan,{mode:0o600});
    f.projects[0].rust={image,report,sha256:digest(plan)};
    const result=await f.run(undefined,undefined,[...f.flags(),"--rust-suites","--handoffs"]);
    assert.equal(result.exitCode,0);
    const dir=join(f.latest,"handoffs/1"),path=join(dir,"rust/store.json");
    assert.equal(json(path).report.buildProfile,"lean");
    assert.equal(JSON.parse(read().stdout).repositories[0].rust.passed,1);
    const configured=spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir,"--rust-report",report,
      "--rust-report-sha256",digest(plan)],{cwd,encoding:"utf8"});
    assert.equal(configured.status,0,configured.stderr);
    assert.doesNotMatch(configured.stdout,/socket|--rust-image/);
  });

test("Rust batch binds both approved images and delivers only reproducible guard differences",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_RUST_COMPARE_IMAGE},async t=>{
    const f=batchFixture(t),image=process.env.ALCHEMI_RUST_IMAGE,compareImage=process.env.ALCHEMI_RUST_COMPARE_IMAGE;
    f.commit(1,"audit-store");
    const cwd=join(f.parent,"1"),report=join(f.parent,"pair.json");
    const read=handoffCheckout(f,1,"store");
    const source=join(cwd,"src/postage.mjs");
    f.change(1,"src/postage.mjs",readFileSync(source,"utf8").replace("> 50",">= 50"));
    const digest=b=>createHash("sha256").update(b).digest("hex");
    const dir=join(f.latest,"handoffs/1"),path=join(dir,"rust/store.json"),meta=join(dir,"metadata/summary.json");
    const approve=body=>{
      f.change(1,"private_guard.rs",body);
      const bytes=execFileSync(resolve("target/release/alchemi"),["rust-test",cwd,"--head",f.commits.get(1),
        "--standalone","private_guard.rs","--probe-returns","private_guard.rs","--sandbox-image",image,
        "--compare-image",compareImage,"--plan"]);
      writeFileSync(report,bytes,{mode:0o600});
      f.projects[0].rust={image,compareImage,report,sha256:digest(bytes)};
    };
    const batch=analyze=>f.run(undefined,analyze,[...f.flags(),"--rust-suites","--rust-comparisons","--handoffs"]);
    const setup=()=>spawnSync(resolve("tools/alchemi-agent"),["--handoff",dir,"--rust-report",report,
      "--rust-report-sha256",f.projects[0].rust.sha256],{cwd,encoding:"utf8"});
    const get=()=>JSON.parse(read().stdout).repositories[0];
    approve(`#[test] fn private_a(){if option_env!("ALCHEMI_FIXTURE_GUARD").is_none(){return;} assert!(true);}
#[test] fn private_b(){if option_env!("ALCHEMI_FIXTURE_GUARD").is_some(){return;} assert!(true);}
#[test] fn private_c(){if true{return;} panic!("PRIVATE_FAILURE");}`);
    const pin=f.projects[0].rust;
    pin.compareImage="sha256:"+"d".repeat(64);
    const invalid=await batch(input=>{assert(!input.selected);return f.analyze(input);});
    assert.equal(invalid.exitCode,2);
    assert(!existsSync(path));
    pin.compareImage=compareImage;
    assert.equal((await batch()).exitCode,2);
    const row=get();
    assert.equal(row.tests.behavior,"passed");
    assert.deepEqual(row.rust.comparison,{status:"matched",newlyReached:[1],newlySkipped:[2],stillSkipped:[3]});
    assert.equal(row.rust.original.passed,3);
    assert.equal(row.rust.alternative.passed,3);
    assert.equal(row.action.reason,"rust-guards");
    assert.deepEqual(JSON.parse(f.inbox("--rust-suites","--file-review").stdout).repositories[0],row);
    const config=setup();
    assert.equal(config.status,0,config.stderr);
    assert.doesNotMatch(config.stdout,/socket|--rust-image/);
    const bytes=readFileSync(path,"utf8"),summary=json(meta);
    assert.doesNotMatch(bytes,/private_|PRIVATE|inputs|fixtures|sha256:|ALCHEMI_FIXTURE_GUARD/);
    const plain={stage:"buildUnavailable"},hit={...plain,oomLimitMiB:2048};
    for (const repeated of [false,true]) {
      const r=JSON.parse(bytes);
      r.report.comparison={status:"inconclusive"};
      for (const side of ["original","alternative"]) {
        const item=r.report[side];
        item.reason="buildUnavailable";
        item.returnProbe.returnedEarly=[];
        item.returnProbe.attempts=[];
        item.attempts=[hit,repeated && side==="alternative"?hit:plain];
      }
      const data=JSON.stringify(r)+"\n";
      summary.repositories[0].rust.receiptSha256=digest(data);
      writeFileSync(path,data);
      writeFileSync(meta,JSON.stringify(summary)+"\n");
      const actual=get();
      assert.equal(actual.rust.original.buildOom,undefined);
      assert.equal(actual.action.reason,repeated?"rust-memory":"check-rust");
      if (repeated) assert.match(actual.action.suggestion,/alternative image.*2 GiB/);
      const verified=setup();
      assert.equal(verified.status,0,verified.stderr);
    }
    for (const edit of [r=>delete r.alternative,r=>r.alternative.snapshotId=r.original.snapshotId,
      r=>r.comparison.newlyReached=[true],r=>r.comparison.newlySkipped=[],r=>r.comparison.status="differentSuite",
      r=>r.alternative.returnProbe.lines=[1,2,4],r=>r.alternative.minTests++,
      r=>r.original.behavior="passed",r=>r.original.attempts.pop(),r=>r.alternative.image=image]){
      const r=JSON.parse(bytes);
      edit(r.report);
      const data=JSON.stringify(r)+"\n";
      writeFileSync(path,data);
      summary.repositories[0].rust.receiptSha256=digest(data);
      writeFileSync(meta,JSON.stringify(summary)+"\n");
      const bad=get();
      assert(!bad.rust && bad.warnings.includes("rust-unavailable"));
      assert.equal(bad.tests.behavior,"passed");
    }
    f.change(1,"other.txt","another commit");
    await batch(input=>{assert(!input.selected);return f.analyze(input);});
    assert(!existsSync(path));
    assert(get().warnings.includes("rust-approval-required"));
    pin.followInputs=true;
    const follow=()=>f.run(undefined,undefined,[...f.flags(),"--rust-suites","--rust-comparisons","--rust-follow-inputs","--handoffs"]);
    assert.equal((await follow()).exitCode,2);
    const original=json(report),receipt=json(path);
    assert.equal(receipt.approvedHead,original.original.headCommit);
    assert.equal(receipt.head,f.commits.get(1));
    for (const key of ["original","alternative"]) {
      assert.notEqual(receipt.report[key].snapshotId,original[key].snapshotId);
    }
    assert.deepEqual(get().rust.comparison,row.rust.comparison);
    const followed=setup();
    assert.equal(followed.status,0,followed.stderr);
    f.change(1,"private_guard.rs","#[test] fn changed(){if true{return;}}");
    assert.equal((await follow()).exitCode,2);
    assert(!existsSync(path));
    assert(get().warnings.includes("rust-approval-required"));
    approve('#[test] fn private_a(){if false{return;} assert!(option_env!("ALCHEMI_FIXTURE_GUARD").is_none());}');
    assert.equal((await batch()).exitCode,1);
    assert.equal(read().status,3);
    assert.equal(get().rust.alternative.failed,1);
    assert.match(get().action.suggestion,/alternative image/);
    assert.equal(setup().status,0);
    approve('#[test] fn private_a(){if false{return;} assert!(true);}');
    assert.equal((await batch()).exitCode,0);
    assert.equal(get().rust.behavior,"passed");
    assert.equal(read().status,0);
  });

test("selected Python batch requires explicit approval and never reads selections from a checkout",async t=>{
  const f=batchFixture(t);
  const {batch}=await import("./autopilot-batch.mjs");
  const never=()=>{throw Error("unexpected request")};
  const flags=()=>[...f.flags(),"--py-suites"];
  await assert.rejects(batch(flags(),never),/plan/i);
  const selection={report:join(f.parent,"suite.json"),sha256:"c".repeat(64),image:"sha256:"+"c".repeat(64)};
  f.projects[0].selection=selection;
  await assert.rejects(batch(f.flags(),never),/plan/i);
  await assert.rejects(batch([...flags(),"--py-suites"],never),/plan/i);
  await assert.rejects(batch([...f.flags(),"--compare-cases"],never),/plan/i);
  await assert.rejects(batch([...flags(),"--compare-cases","--compare-cases"],never),/plan/i);
  for(const bad of [{report:"relative"},{sha256:"bad"},{image:"latest"},{cmd:"extra"}]){
    f.projects[0].selection={...selection,...bad};
    await assert.rejects(batch(flags(),never),/plan/i);
  }
  f.projects[0].selection=selection;
  f.projects[0].sha256="0".repeat(64);
  f.commit(1);
  const result=await f.run(undefined,input=>{
    assert(!input.runtime && !input.selected);
    return f.analyze(input);
  },flags());
  assert.equal(result.exitCode,2);
  assert.equal(result.repositories[0].selection.behavior,"unverified");
  assert(!existsSync(join(f.latest,"selected/store.json")));
  const queue=f.inbox("--py-suites");
  assert.equal(queue.status,2,queue.stderr);
  assert(JSON.parse(queue.stdout).repositories[0].warnings.includes("selection-unavailable"));
});

test("selected Python batch keeps contracts independent and replays weakened tests in fresh guests",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTHON_IMAGE},async t=>{
    const f=batchFixture(t);
    f.commit(1,"audit-store");
    const dir=join(f.parent,"1"), image=process.env.ALCHEMI_PYTHON_IMAGE;
    const read=handoffCheckout(f,1,"store");
    const test="test_value.py";
    const source="import unittest\nfrom value import price\nclass Test(unittest.TestCase):\n    def test_price(self): self.assertEqual(price, 3)\n";
    f.change(1,"value.py","price = 3");
    f.change(1,"sample.txt","approved");
    f.change(1,test,source);
    const head=f.commits.get(1);
    const cli=(...args)=>execFileSync(resolve("target/release/alchemi"),args,{encoding:"utf8"});
    const plan=JSON.parse(cli("test-plan",dir,"--head",head,"--focus",test));
    const bytes=cli("run-tests",dir,"--test",test,"--head",head,"--diagnose","--failure-lines","--framework","unittest",
      "--fixture","sample.txt="+createHash("sha256").update("approved").digest("hex"),
      "--snapshot-id",plan.snapshotId,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
    const report=join(f.parent,"approved.json");
    writeFileSync(report,bytes,{mode:0o600});
    f.projects[0].selection={report,image,sha256:createHash("sha256").update(bytes).digest("hex")};
    const run=(...extra)=>f.run(undefined,undefined,[...f.flags(),"--handoffs","--py-suites",...extra]);
    const contract=await run();
    assert.equal(contract.exitCode,1,JSON.stringify(contract));
    assert.equal(contract.repositories[0].selection.behavior,"passed");
    const failed=JSON.parse(read().stdout).repositories[0];
    assert.equal(failed.action.reason,"test-failure");
    assert.equal(failed.selected.passed,1);
    const meta=join(f.latest,"metadata/summary.json");
    const valid=json(meta);
    const selected=join(f.latest,"selected/store.json");
    const original=json(selected);
    for (const edit of [
      r=>{r.briefAt="2020-03-04T00:00:00.000Z";},
      r=>{r.id++;},
      r=>{r.report.tests[0].second.skipped=1;},
      r=>{r.report.minTests=100;},
      r=>{r.report.headCommit="e".repeat(40);},
    ]) {
      const current=structuredClone(original);
      edit(current);
      const data=JSON.stringify(current)+"\n";
      valid.repositories[0].selection.receiptSha256=createHash("sha256").update(data).digest("hex");
      writeFileSync(meta,JSON.stringify(valid));
      writeFileSync(selected,data);
      const bad=f.inbox("--py-suites");
      assert.equal(bad.status,2,bad.stderr);
      const [retained]=JSON.parse(bad.stdout).repositories;
      assert.equal(retained.action.reason,"test-failure");
      assert(!retained.selected);
    }
    rmSync(meta);
    const absent=f.inbox("--py-suites");
    assert.equal(absent.status,2,absent.stderr);
    assert.equal(JSON.parse(absent.stdout).repositories[0].action.reason,"test-failure");
    const file=join(dir,"src/postage.mjs");
    f.change(1,"src/postage.mjs",readFileSync(file,"utf8").replace("> 50",">= 50"));
    f.change(1,"value.py","price = 4");
    const regression=await run();
    assert.equal(regression.exitCode,1,JSON.stringify(regression));
    assert.equal(regression.repositories[0].behavior,"passed");
    assert.equal(regression.repositories[0].selection.behavior,"failed");
    const broken=read();
    assert.equal(broken.status,3,broken.stderr);
    const [row]=JSON.parse(broken.stdout).repositories;
    assert.equal(row.action.reason,"selected-failure");
    assert.equal(row.selected.failed,1);
    assert.deepEqual(row,JSON.parse(f.inbox("--file-review","--py-suites").stdout).repositories[0]);
    assert.doesNotMatch(broken.stdout,/test_price|approved.json|fixture-only/);
    const path=join(f.latest,"handoffs/1/selected/store.json");
    assert.deepEqual(readFileSync(path),readFileSync(join(f.latest,"selected/store.json")));
    assert.equal(statSync(path).mode&0o077,0);
    writeFileSync(path,readFileSync(path,"utf8")+" ");
    const tampered=read();
    assert.equal(tampered.status,2);
    const [missing]=JSON.parse(tampered.stdout).repositories;
    assert.deepEqual(missing.warnings,["selection-unavailable"]);
    assert.equal(missing.tests.behavior,"passed");
    assert(!missing.selected);
    f.change(1,test,source.replace("price, 3","price, 4"));
    const weakened=await run("--compare-cases");
    assert.equal(weakened.exitCode,1,JSON.stringify(weakened));
    const replay=JSON.parse(read().stdout).repositories[0];
    assert.equal(replay.selected.passed,1);
    assert.equal(replay.selected.original.failed,1);
    assert.deepEqual(replay.selected.caseChanges,{nowFailing:1,nowPassing:0,stillFailing:0,comparedFiles:1,incomparableFiles:0});
    const [diagnosis]=replay.selected.triage;
    assert.equal(diagnosis.test,test);
    assert.equal(diagnosis.current.commit,f.commits.get(1));
    assert.equal(diagnosis.original.commit,head);
    assert.equal(diagnosis.original.failures[0].kind,"assertion");
    assert.deepEqual(diagnosis.original.failures[0].lines,[{line:4,count:1}]);
    assert.deepEqual(diagnosis.current.failures,[]);
    assert.equal(replay.selected.behavior,"failed");
    assert.equal(replay.selected.changedTestFiles,1);
    assert.equal(replay.action.reason,"selected-failure");
    f.change(1,"value.py","price = 3");
    f.change(1,test,source+"\n");
    const drift=await run();
    assert.equal(drift.exitCode,2);
    assert.equal(drift.repositories[0].selection.behavior,"unverified");
    const stale=read();
    assert.equal(stale.status,2);
    assert.deepEqual(JSON.parse(stale.stdout).repositories[0].warnings,["selection-unverified"]);
    f.change(1,test,source);
    assert.equal((await run()).exitCode,0);
    assert.equal(read().status,0);
    f.change(1,"sample.txt","revised");
    assert.equal((await run()).exitCode,2);
    const changed=read();
    assert.equal(changed.status,2);
    const [diagnostic]=JSON.parse(changed.stdout).repositories;
    assert.equal(diagnostic.action.reason,"selection-inputs");
    assert.deepEqual(diagnostic.selected.inputChanges,{changed:1,total:1,baselineCommit:head});
    assert.equal(diagnostic.tests.behavior,"passed");
    assert.doesNotMatch(changed.stdout,/sample.txt|revised/);
    writeFileSync(report,bytes+" ");
    assert.equal((await run()).exitCode,2);
    assert(!existsSync(path));
    assert.equal(JSON.parse(read().stdout).repositories[0].tests.behavior,"passed");
  });

test("selected Python triage distinguishes exchanged failures and withholds unsafe evidence",t=>{
  const q=queueFixture(t);
  q.add("store");
  mkdirSync(join(q.dir,"metadata"));
  mkdirSync(join(q.dir,"selected"));
  const file="tests/test_price.py";
  const sample=(id,lines)=>{
    const trial={suiteId:"7".repeat(64),collected:4,failed:2,skipped:0,failureId:id.repeat(64)};
    return {test:file,status:"failed",first:trial,second:structuredClone(trial),
      diagnostics:{state:"repeated",failures:{assertion:2},next:["PRIVATE_RUNNER_TEXT"],
        lines:lines.map(line=>({kind:"assertion",line,count:1}))}};
  };
  const delta={nowFailing:1,nowPassing:1,stillFailing:1};
  const replay={baseCommit:"b".repeat(40),baseSnapshotId:"6".repeat(64),files:[],
    control:{selectionId:"8".repeat(64),tests:[sample("1",[3,5])]},caseChanges:[delta]};
  const report={version:1,headCommit:q.head,diagnose:true,failureLines:true,backend:"docker",
    snapshotId:"5".repeat(64),selectionId:"4".repeat(64),status:"failed",minTests:1,
    tests:[sample("2",[5,8])],testReplay:replay};
  const record={version:1,repository:"sample/store",head:q.head,id:1,kind:"selection",code:1,behavior:"failed",
    reviewedAt:q.time,generatedAt:q.time,briefAt:q.time,approvalSha256:"3".repeat(64),
    replayOriginal:true,compareCases:true,report,changedTests:[]};
  const publish=update=>{
    const value=structuredClone(record);
    update(value);
    const raw=JSON.stringify(value)+"\n";
    writeFileSync(join(q.dir,"selected/store.json"),raw);
    const selection={behavior:value.behavior,approvalSha256:value.approvalSha256,files:1,changedTestFiles:0,
      compareCases:true,receiptSha256:createHash("sha256").update(raw).digest("hex")};
    const row={repository:"sample/store",id:1,head:q.head,selection};
    writeFileSync(join(q.dir,"metadata/summary.json"),JSON.stringify({version:1,generatedAt:q.time,repositories:[row]}));
  };
  publish(()=>{});
  const flags=["--tests","--py-suites"];
  const [plain]=q.read(3,...flags);
  assert.deepEqual(plain.selected.caseChanges,{...delta,comparedFiles:1,incomparableFiles:0});
  assert.equal(plain.selected.triage,undefined);
  assert.doesNotMatch(q.run(...flags).stdout,/test_price|PRIVATE/);
  // This fixture intentionally omits the independent static file export.
  const detailed=()=>q.read(2,...flags,"--file-review")[0];
  const row=detailed();
  assert.equal(row.action.reason,"selected-failure");
  const [detail]=row.selected.triage;
  assert.equal(detail.test,file);
  assert.deepEqual(detail.caseChange,delta);
  assert.deepEqual(detail.current.failures[0].lines,[{line:5,count:1},{line:8,count:1}]);
  assert.match(detail.current.failures[0].suggestion,/contract/);
  const text=q.run(...flags,"--file-review").stdout;
  assert.match(text,/1 newly failing/);
  assert.match(text,/test_price\.py/);
  assert.doesNotMatch(text,/PRIVATE/);
  publish(r=>{r.report.testReplay.caseChanges=[null];r.report.status=r.behavior="unverified";r.code=2;});
  const unknown=detailed().selected;
  assert.equal(unknown.caseChanges.incomparableFiles,1);
  assert.equal(unknown.triage[0].caseChange,null);
  assert.match(q.run(...flags,"--file-review").stdout,/Cases incomparable/);
  publish(r=>{
    r.report.status=r.behavior="unverified";
    r.code=2;
    r.report.tests[0].diagnostics={state:"incomplete",failures:{},next:["PRIVATE"]};
    r.report.tests[0].second=null;
    r.report.tests[0].status="unverified";
    r.report.testReplay.caseChanges=[null];
  });
  const uncertain=detailed().selected;
  assert.equal(uncertain.observedFiles,0);
  assert.deepEqual(uncertain.triage[0].current.failures,[]);
  assert.equal(uncertain.triage[0].current.skipped,null);
  for (const edit of [
    r=>{r.report.testReplay.caseChanges=[null];},
    r=>{r.report.testReplay.caseChanges[0].nowPassing=0;},
    r=>{r.report.testReplay.control.tests[0].status="unverified";
        r.report.testReplay.control.tests[0].first.skipped=r.report.testReplay.control.tests[0].second.skipped=1;},
    r=>{r.report.tests[0].second.skipped=false;},
    r=>{r.report.testReplay.caseChanges[0].nowFailing=true;},
    r=>{r.report.testReplay.caseChanges[0].extra="PRIVATE";},
    r=>{r.report.testReplay.control.tests[0].second.suiteId="c".repeat(64);},
    r=>{r.report.testReplay.control.tests[0].test="other.py";},
    r=>{r.report.testReplay.control.tests[0].first.failureId=r.report.testReplay.control.tests[0].second.failureId="2".repeat(64);},
    r=>{r.report.tests[0].diagnostics.lines[0].line=0;},
    r=>{r.report.tests[0].diagnostics.lines[0].count=3;},
    r=>{r.report.tests[0].diagnostics.failures={PRIVATE:2};},
    r=>{r.report.tests[0].test="../PRIVATE.py";},
    r=>{delete r.compareCases;},
  ]){
    publish(edit);
    const bad=detailed();
    assert.equal(bad.selected,undefined);
    assert.ok(bad.warnings.includes("selection-unavailable"));
    assert.equal(bad.tests.behavior,"passed");
  }
});

test("batch challenges require an explicit operator target and execution flag",async t=>{
  const f=batchFixture(t);
  const {batch}=await import("./autopilot-batch.mjs");
  const project=f.projects[0],args=()=>[...f.flags(),"--py-suites","--py-challenges"];
  let network=0;
  const never=()=>{ network++; throw Error("unexpected request"); };
  project.challenge={at:"price.py:2",limit:1};
  await assert.rejects(batch(args(),never),/plan/i);
  project.selection={report:join(f.parent,"suite.json"),sha256:"c".repeat(64),image:"sha256:"+"c".repeat(64)};
  await assert.rejects(batch([...f.flags(),"--py-suites"],never),/plan/i);
  await assert.rejects(batch([...args(),"--py-challenges"],never),/plan/i);
  await assert.rejects(batch([...args(),"--py-regressions"],never),/plan/i);
  for (const directory of ["","/tests","tests/","../tests","tests/../x",".git","a//b","tests;exit","a".repeat(33),"a/".repeat(8)+"b",1,null,["tests"]]) {
    project.regression={directory};
    await assert.rejects(batch([...args(),"--py-regressions"],never),/plan/i);
  }
  const discover=()=>[...args(),"--py-regressions","--py-proposal-discovery"];
  for (const bad of [true,{}, {directory:"tests"}, {pytestDiscovery:false}, {pytestDiscovery:1},
    {pytestDiscovery:true,extra:true}, {directory:"../test",pytestDiscovery:true}]) {
    project.regression=bad;
    await assert.rejects(batch(discover(),never),/plan/i);
  }
  for (const bad of [{pytestSuite:true},{pytestDiscovery:true,pytestSuite:false},
    {pytestDiscovery:true,pytestSuite:1},{pytestDiscovery:true}]) {
    project.regression=bad;
    await assert.rejects(batch([...discover(),"--py-proposal-suite"],never),/plan/i);
  }
  project.regression={pytestDiscovery:true,pytestSuite:true};
  await assert.rejects(batch(discover(),never),/plan/i);
  await assert.rejects(batch([...discover(),"--py-proposal-suite","--py-proposal-suite"],never),/plan/i);
  project.regression={directory:"tests",pytestDiscovery:true};
  await assert.rejects(batch([...args(),"--py-regressions"],never),/plan/i);
  await assert.rejects(batch([...discover(),"--py-proposal-discovery"],never),/plan/i);
  project.regression=true;
  await assert.rejects(batch(args(),never),/plan/i);
  await assert.rejects(batch([...args(),"--py-regressions","--py-regressions"],never),/plan/i);
  delete project.challenge;
  await assert.rejects(batch([...f.flags(),"--py-suites","--py-regressions"],never),/plan/i);
  delete project.regression;
  for (const bad of [{limit:0},{limit:7},{limit:true},{at:"../price.py:2"},{at:"price.py:0"},
    {firstAppendOnly:false},{firstAppendOnly:true,limit:2},{firstAppendOnly:true,at:undefined},
    {at:"test.js:4"},{command:"test"},{image:"latest"}]) {
    project.challenge={limit:1,at:"price.py:2",...bad};
    await assert.rejects(batch(args(),never),/plan/i);
  }
  delete project.challenge;
  await assert.rejects(batch(args(),never),/plan/i);
  assert.equal(network,0);
  f.commit(1);
  project.challenge={limit:1};
  project.sha256="0".repeat(64);
  const result=await f.run(undefined,undefined,args());
  assert.equal(result.exitCode,2);
  assert.deepEqual(result.repositories[0].challenge,{status:"unverified"});
  assert(!existsSync(join(f.latest,"challenges/store.json")));
});

function pytestProposal(t,extra,append=false) {
    const f=batchFixture(t),image=process.env.ALCHEMI_PYTEST_IMAGE;
    f.commit(1);
    const dir=join(f.parent,"1"),project=f.projects[0],read=handoffCheckout(f,1,"store");
    const contract=join(f.parent,"contract.json"),report=join(f.parent,"approval.json");
    const digest=bytes=>createHash("sha256").update(bytes).digest("hex");
    const cli=(...args)=>execFileSync(resolve("target/release/alchemi"),args,{encoding:"utf8"});
    mkdirSync(join(dir,"tests"));
    if (append) {
      f.change(1,"price.py","def free(rows):\n    out = []\n    for row in rows:\n        try:\n            out.append(row)\n        except Exception:\n            pass\n    return out\n");
      f.change(1,"tests/test_price.py","from price import free\ndef test_free(): assert free([1,2])\n");
    } else {
      f.change(1,"price.py","def free(x):\n    return x >= 50\n");
      f.change(1,"tests/test_price.py","from price import free\ndef test_free(): assert free(51)\n");
    }
    f.change(1,"pytest.ini","[pytest]\ntestpaths = tests\n");
    if (extra) f.change(1,"tests/test_extra.py",extra);
    const spec=JSON.stringify({version:1,runtime:"python",requirements:[{id:"BOUNDARY",title:"Private threshold",
      cases:[{module:"price.py",export:"free",args:append?[[1,2]]:[50],expect:append?[1,2]:true}]}]});
    writeFileSync(contract,spec,{mode:0o600});
    const head=f.commits.get(1),file="tests/test_price.py";
    const plan=JSON.parse(cli("test-plan",dir,"--head",head,"--focus",file));
    const bytes=cli("run-tests",dir,"--test",file,"--head",head,"--diagnose","--framework","pytest",
      "--snapshot-id",plan.snapshotId,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
    writeFileSync(report,bytes,{mode:0o600});
    Object.assign(project,{contract,sha256:digest(spec),image,
      challenge:append?{at:"price.py:5",limit:1,firstAppendOnly:true}:{at:"price.py:2",limit:1},
      selection:{report,image,sha256:digest(bytes)},regression:{pytestDiscovery:true}});
    return {f,dir,project,read,report,digest};
}

test("pytest proposals require discovery before the patch reaches the operator",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTEST_IMAGE},async t=>{
    const {f,dir,project,read,report,digest}=pytestProposal(t);
    const run=()=>f.run(undefined,undefined,[...f.flags(),"--handoffs","--py-suites","--py-challenges",
      "--py-regressions","--py-proposal-discovery"]);
    const patch=join(f.latest,"private-patches/store.patch"),scope=join(f.latest,"handoffs/1");
    const missed=await run();
    assert.equal(missed.exitCode,2);
    assert.deepEqual(missed.repositories[0].challenge.regression,{status:"unverified"});
    assert(!existsSync(patch));
    assert.equal(JSON.parse(read().stdout).repositories[0].challenge.gaps,1);
    project.regression.directory="tests";
    const proven=await run();
    assert.equal(proven.exitCode,1,JSON.stringify(proven));
    assert.equal(proven.repositories[0].challenge.regression.pytestDiscovery,true);
    assert.equal(statSync(patch).mode&0o777,0o600);
    assert(!existsSync(join(scope,"private-patches")));
    const get=()=>JSON.parse(read().stdout).repositories[0];
    const row=get();
    const d=row.challenge.regression.pytestDiscovery;
    assert.equal(d.beforeCollected,1);
    assert.equal(d.afterCollected,2);
    assert.equal(d.otherTestsExecuted,false);
    assert.match(row.action.suggestion,/Only the new case ran/);
    assert.doesNotMatch(JSON.stringify(row),/beforeSuiteId|afterSuiteId|Private threshold|diff --git/);
    const configured=spawnSync(resolve("tools/alchemi-agent"),["--root",dir,"--handoff",scope,
      "--test-report",report,"--test-report-sha256",project.selection.sha256],{encoding:"utf8"});
    assert.equal(configured.status,0,configured.stderr);
    const filePath=join(scope,"regressions/store.json"),meta=join(scope,"metadata/summary.json");
    const proof=json(filePath),summary=json(meta);
    for(const edit of [r=>delete r.pytestDiscovery,r=>r.pytestDiscovery.afterCollected++,
      r=>r.pytestDiscovery.beforeSuiteId=r.pytestDiscovery.afterSuiteId,r=>r.pytestDiscovery.otherTestsExecuted=true,
      r=>r.pytestDiscovery.attemptsPerSnapshot=1,r=>r.pytestDiscovery.extra="PRIVATE"]) {
      const bad=structuredClone(proof);
      edit(bad);
      const contents=JSON.stringify(bad);
      writeFileSync(filePath,contents);
      summary.repositories[0].challenge.regression.receiptSha256=digest(contents);
      writeFileSync(meta,JSON.stringify(summary));
      const retained=get();
      assert.equal(retained.challenge.gaps,1);
      assert(!retained.challenge.regression && retained.warnings.includes("regression-unavailable"));
    }
  });

for (const [verdict,extra,code,append] of [
  ["passed","def test_other(): assert True\n",1,true],
  ["passed","def test_other(): assert True\n",1],
  ["failed","from pathlib import Path\ndef test_other(): assert not list(Path(__file__).parent.glob('test_alchemi_*.py')), 'PRIVATE_ERROR'\n",1],
  ["unverified","import pytest\ndef test_other(): pytest.skip('PRIVATE_SKIP')\n",2],
]) test((append?"first append ":"")+"pytest proposal suite reports "+verdict+" to the operator and agent",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTEST_IMAGE},async t=>{
    const {f,dir,project,read,report,digest}=pytestProposal(t,extra,append);
    Object.assign(project.regression,{directory:"tests",pytestSuite:true});
    const result=await f.run(undefined,undefined,[...f.flags(),"--handoffs","--py-suites","--py-challenges",
      "--py-regressions","--py-proposal-discovery","--py-proposal-suite"]);
    const pass=verdict==="passed",scope=join(f.latest,"handoffs/1");
    assert.equal(result.exitCode,code,JSON.stringify(result));
    const pin=result.repositories[0].challenge.regression;
    assert.equal(pin.status,pass?"proven":"withheld");
    assert.equal(pin.pytestSuite,verdict);
    assert.equal(existsSync(join(f.latest,"private-patches/store.patch")),pass);
    assert(!existsSync(join(scope,"private-patches")));
    const file=join(scope,"regressions/store.json"),meta=join(scope,"metadata/summary.json");
    const proof=json(file),summary=json(meta);
    assert.equal(proof.verifiedPatch,pass);
    const s=proof.pytestSuite;
    assert.equal(s.verdict,verdict);
    assert.equal(s.addedTest,"passed");
    assert.equal(s.after.failed,Number(verdict==="failed"));
    assert.equal(s.after.skipped,Number(verdict==="unverified"));
    assert.equal(s.originalOutcomesPreserved,verdict!=="failed");
    const get=()=>JSON.parse(read().stdout).repositories[0];
    const row=get();
    assert.equal(row.challenge.gaps,1);
    assert.deepEqual(row.challenge.regression.pytestSuite,s);
    assert.match(row.action.suggestion,pass?/passed twice/:/Patch withheld/);
    const config=JSON.parse(execFileSync(resolve("tools/alchemi-agent"),["--root",dir,"--handoff",scope,
      "--test-report",report,"--test-report-sha256",project.selection.sha256]));
    const sdk=createRequire(new URL("../packages/alchemi-mcp/package.json",import.meta.url));
    const {Client}=sdk("@modelcontextprotocol/sdk/client/index.js");
    const {StdioClientTransport}=sdk("@modelcontextprotocol/sdk/client/stdio.js");
    const client=new Client({name:"proposal-test",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({...config.mcpServers.alchemi,cwd:dir,env:{PATH:process.env.PATH},stderr:"pipe"}));
    const next=async()=>{
      const reply=await client.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}});
      assert(!reply.isError && reply.structuredContent,JSON.stringify(reply.content).slice(0,200));
      return reply.structuredContent;
    };
    const actions=await next(),action=actions.actions.find(a=>a.reason==="test-gap");
    assert.deepEqual(action.regression,row.challenge.regression);
    if (append) {
      const [gap]=row.challenge.trials;
      assert.equal(gap.kind,"firstOnly");
      assert.equal(gap.line,5);
      assert.match(gap.suggestion,/last item/);
      assert(action.suggestion.startsWith(gap.suggestion));
      for (const text of [action.verify,row.action.suggestion]) assert.match(text,/--first-append-only --at/);
      assert.equal(action.mutationId,proof.mutationId);
    }
    assert.match(action.suggestion,pass?/passed twice/:/Patch withheld/);
    if (!pass) {
      assert.doesNotMatch(action.verify+row.action.suggestion,/adopted-head|review the private/i);
      for (const advice of [action.verify,row.action.suggestion])
        assert.match(advice,verdict==="failed"?/shared fixtures/:/Review skips/);
    }
    assert.doesNotMatch(JSON.stringify([proof,row,actions]),/PRIVATE_|Private threshold|test_other|test_extra|diff --git|failureChanges/);
    for (const edit of [r=>delete r.pytestSuite,r=>r.pytestSuite.after.passed++,r=>r.pytestSuite.after.failed=true,
      r=>r.pytestSuite.attemptsPerSnapshot=1,r=>r.pytestSuite.addedTest="xfailed",
      r=>r.pytestSuite.failureChanges={},r=>r.verifiedPatch=!pass,
      r=>r.pytestSuite.verdict=pass?"failed":"passed",
      ...(verdict==="unverified"?[]:[r=>r.pytestSuite.originalOutcomesPreserved=verdict==="failed"])]) {
      const bad=structuredClone(proof);
      edit(bad);
      // Preserve the wire format and digest so both readers check the altered fields.
      const bytes=JSON.stringify(bad)+"\n";
      writeFileSync(file,bytes);
      summary.repositories[0].challenge.regression.receiptSha256=digest(bytes);
      writeFileSync(meta,JSON.stringify(summary)+"\n");
      const retained=get();
      assert.equal(retained.challenge.gaps,1);
      assert(!retained.challenge.regression && retained.warnings.includes("regression-unavailable"));
      const updated=await next();
      assert(updated.warnings.includes("regression-unavailable") && !updated.actions.some(a=>a.regression));
    }
  });

test("private challenge receipts distinguish missed answers, detected changes and stale approvals",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTHON_IMAGE},async t=>{
    const f=batchFixture(t);
    f.commit(1);
    const dir=join(f.parent,"1"), image=process.env.ALCHEMI_PYTHON_IMAGE;
    const read=handoffCheckout(f,1,"store");
    const test="test_price.py",project=f.projects[0];
    const contract=join(f.parent,"contract.json"),report=join(f.parent,"approval.json");
    const digest=bytes=>createHash("sha256").update(bytes).digest("hex");
    const cli=(...args)=>execFileSync(resolve("target/release/alchemi"),args,{encoding:"utf8"});
    f.change(1,"price.py","def free(x):\n    return x >= 50\n");
    const body=x=>"import unittest\nfrom price import free\nclass Test(unittest.TestCase):\n    def test_free(self): self.assertTrue(free("+x+"))\n";
    f.change(1,test,body(51));
    function examples(x) {
      const spec=JSON.stringify({version:1,runtime:"python",requirements:[{id:"BOUNDARY",title:"Private threshold",
        cases:[{module:"price.py",export:"free",args:[x],expect:true}]}]});
      writeFileSync(contract,spec,{mode:0o600});
      Object.assign(project,{contract,sha256:digest(spec),image,challenge:{at:"price.py:2",limit:1}});
    }
    function approve(file=test) {
      const head=f.commits.get(1);
      const plan=JSON.parse(cli("test-plan",dir,"--head",head,"--focus",file));
      const bytes=cli("run-tests",dir,"--test",file,"--head",head,"--diagnose","--framework","unittest",
        "--snapshot-id",plan.snapshotId,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET);
      writeFileSync(report,bytes,{mode:0o600});
      project.selection={report,image,sha256:digest(bytes)};
    }
    const run=(...options)=>f.run(undefined,undefined,[...f.flags(),"--handoffs","--py-suites","--py-challenges",...options]);
    examples(50);
    approve();
    const missed=await run("--compare-cases");
    assert.equal(missed.exitCode,1,JSON.stringify(missed));
    assert.equal(missed.repositories[0].challenge.status,"gap");
    const handoff=read();
    assert.equal(handoff.status,3,handoff.stderr);
    const [row]=JSON.parse(handoff.stdout).repositories;
    assert.equal(row.selected.behavior,"passed");
    assert.equal(row.tests.behavior,"passed");
    assert.equal(row.action.reason,"test-gap");
    assert.equal(row.challenge.gaps,1);
    const [gap]=row.challenge.trials;
    assert.equal(gap.file,"price.py");
    assert.equal(gap.line,2);
    assert.deepEqual(gap.witnesses,[{requirement:1,case:1}]);
    assert.match(gap.suggestion,/boundary/);
    assert.deepEqual(row,JSON.parse(f.inbox("--file-review","--py-suites").stdout).repositories[0]);
    assert.doesNotMatch(handoff.stdout,/Private threshold|return x|approval.json|contract.json|assertTrue/);
    const scoped=join(f.latest,"handoffs/1"),path=join(scoped,"challenges/store.json");
    const text=spawnSync(resolve("tools/alchemi-inbox"),["--handoff",scoped],{cwd:dir,encoding:"utf8"});
    assert.equal(text.status,3,text.stderr);
    assert.match(text.stdout,/price\.py:2/);
    assert.match(text.stdout,/requirement 1.*case 1/i);
    assert.equal(statSync(path).mode&0o077,0);
    const meta=join(scoped,"metadata/summary.json");
    const result=json(path),summary=json(meta);
    const invalid=()=>{
      const bad=read();
      assert.equal(bad.status,2,bad.stderr);
      const [retained]=JSON.parse(bad.stdout).repositories;
      assert(!retained.challenge);
      assert.equal(retained.selected.behavior,"passed");
      assert.equal(retained.tests.behavior,"passed");
      assert.doesNotMatch(bad.stdout,/untrusted/);
    };
    writeFileSync(path,"{}");
    invalid();
    for (const edit of [
      r=>r.report.headCommit="e".repeat(40),
      r=>r.report.selectionId="a".repeat(64),
      r=>r.report.image="sha256:"+"a".repeat(64),
      r=>r.report.specSha256="a".repeat(64),
      r=>r.report.reportSha256="b".repeat(64),
      r=>r.report.summary.gaps=0,
      r=>r.report.baseline.collected++,
      r=>r.report.trials[0].witnesses=[],
      r=>r.report.trials[0].witnesses[0].case=true,
      r=>r.report.trials[0].file="../untrusted.py",
      r=>r.report.trials[0].testAttemptsPerFile=1,
      r=>r.report.trials[0].kind="untrusted",
      r=>r.report.verifiedPatch=true,
      r=>r.selectionSha256="f".repeat(64),
    ]) {
      const changed=structuredClone(result);
      edit(changed);
      const bytes=JSON.stringify(changed)+"\n";
      summary.repositories[0].challenge.receiptSha256=digest(bytes);
      writeFileSync(meta,JSON.stringify(summary));
      writeFileSync(path,bytes);
      invalid();
    }
    project.regression=true;
    const delivery=join(f.parent,"delivery");
    const generated=await run("--py-regressions","--agent-directory",delivery);
    assert.equal(generated.exitCode,1,JSON.stringify(generated));
    const regression=generated.repositories[0].challenge.regression;
    assert.equal(regression.status,"proven");
    const patch=join(f.latest,"private-patches/store.patch");
    assert.equal(statSync(patch).mode&0o777,0o600);
    assert(!existsSync(join(scoped,"private-patches")));
    const published=join(delivery,"1/current");
    assert(!existsSync(join(published,"private-patches")));
    assert.deepEqual(json(join(published,"regressions/store.json")),json(join(scoped,"regressions/store.json")));
    execFileSync("git",["apply","--check",patch],{cwd:dir});
    const setup=()=>spawnSync(resolve("tools/alchemi-agent"),["--root",dir,"--handoff",scoped,
      "--test-report",report,"--test-report-sha256",project.selection.sha256],{encoding:"utf8"});
    const connection=setup();
    assert.equal(connection.status,0,connection.stderr);
    assert.doesNotMatch(connection.stdout,/private-patches|diff --git/);
    const proofPath=join(scoped,"regressions/store.json");
    const proof=json(proofPath);
    assert.equal(proof.mutationId,gap.id);
    assert.equal(proof.diffId,generated.repositories[0].challenge.regression.diffId);
    assert.doesNotMatch(readFileSync(proofPath,"utf8"),/Private threshold|assertEqual|diff --git/);
    const proven=read();
    assert.equal(proven.status,3,proven.stderr);
    const [proposal]=JSON.parse(proven.stdout).repositories;
    assert.equal(proposal.challenge.regression.diffId,proof.diffId);
    assert.equal(proposal.challenge.regression.testFile,proof.testFile);
    assert.match(proposal.action.suggestion,/private regression/);
    assert.match(proposal.action.suggestion,/--verify-pytest-discovery after reviewing the full tracked tree/);
    assert.match(proposal.action.suggestion,/test-strengthen --adopted-head .*--diff-id/);
    assert.deepEqual(proposal,JSON.parse(f.inbox("--file-review","--py-suites").stdout).repositories[0]);
    const update=json(meta);
    for(const edit of [r=>r.controls.mutant="passed",r=>r.reportSha256=digest("wrong"),r=>r.attemptsPerControl=1,
      r=>r.witness.case=true,r=>r.mutationId=digest("wrong"),r=>r.testFile="../untrusted.py",r=>r.patch="untrusted"]) {
      const bad=structuredClone(proof);
      edit(bad);
      const bytes=JSON.stringify(bad);
      writeFileSync(proofPath,bytes);
      update.repositories[0].challenge.regression.receiptSha256=digest(bytes);
      writeFileSync(meta,JSON.stringify(update));
      const response=read();
      assert.equal(response.status,2);
      const [retained]=JSON.parse(response.stdout).repositories;
      assert.equal(retained.challenge.gaps,1);
      assert(!retained.challenge.regression);
      assert(retained.warnings.includes("regression-unavailable"));
      assert.doesNotMatch(response.stdout,/untrusted/);
    }
    assert.equal(setup().status,2);
    // Keep the original root-level proof and rejection cases. Opt in to
    // a second destination only after approving a test in that directory.
    mkdirSync(join(dir,"tests/unit"),{recursive:true});
    f.change(1,"tests/unit/test_price.py",body(51));
    project.regression={directory:"tests/unit"};
    approve();
    const wrongFolder=await run("--py-regressions");
    assert.equal(wrongFolder.exitCode,2);
    assert.equal(wrongFolder.repositories[0].challenge.status,"gap");
    assert(!existsSync(patch));
    approve("tests/unit/test_price.py");
    const nested=await run("--py-regressions");
    assert.equal(nested.exitCode,1,JSON.stringify(nested));
    const nestedProof=json(proofPath);
    assert.equal(nestedProof.testFile,"tests/unit/"+proof.testFile);
    assert.notEqual(nestedProof.diffId,proof.diffId);
    execFileSync("git",["apply","--check",patch],{cwd:dir});
    const nestedRow=JSON.parse(read().stdout).repositories[0];
    assert.equal(nestedRow.challenge.regression.testFile,nestedProof.testFile);
    assert(nestedRow.action.suggestion.includes("--test-directory tests/unit "));
    assert.equal(setup().status,0);
    const git=(...args)=>execFileSync("git",args,{cwd:dir,encoding:"utf8",
      env:{PATH:env.PATH,GIT_INDEX_FILE:join(f.parent,"adoption.index"),GIT_CONFIG_GLOBAL:"/dev/null",GIT_CONFIG_NOSYSTEM:"1"}}).trim();
    const base=f.commits.get(1);
    git("read-tree",base);
    git("apply","--cached",patch);
    const child=git("-c","user.name=Tests","-c","user.email=test@example.invalid",
      "commit-tree",git("write-tree"),"-p",base,"-m","test-only");
    const adopted=JSON.parse(cli("test-strengthen",dir,"--head",base,
      "--report",report,"--report-sha256",project.selection.sha256,"--spec",contract,
      "--spec-sha256",project.sha256,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--at",project.challenge.at,"--limit","1","--mutation-id",nestedProof.mutationId,
      "--adopted-head",child,"--diff-id",nestedProof.diffId,"--test-directory","tests/unit"));
    assert.equal(adopted.adoption.headCommit,child);
    assert.equal(adopted.adoption.mutation,"detected");
    assert.equal(adopted.adoption.afterCollected,2);
    assert.equal(adopted.verifiedPatch,false);
    assert(!existsSync(join(dir,nestedProof.testFile)));
    f.change(1,"tests/unit/test_price.py",null);
    approve();
    delete project.regression;
    examples(51);
    assert.equal((await run()).exitCode,2);
    const incomplete=read();
    assert.equal(incomplete.status,2);
    assert.equal(JSON.parse(incomplete.stdout).repositories[0].challenge.unverified,1);
    examples(50);
    f.change(1,test,body(50));
    assert.equal((await run()).exitCode,2);
    assert(!existsSync(path));
    const stale=JSON.parse(read().stdout).repositories[0];
    assert(!stale.challenge);
    assert(stale.warnings.includes("challenge-behind"));
    approve();
    project.regression=true;
    const caught=await run("--py-regressions");
    assert.equal(caught.exitCode,0,JSON.stringify(caught));
    assert(!caught.repositories[0].challenge.regression);
    assert(!existsSync(patch));
    const next=read();
    assert.equal(next.status,0,next.stderr);
    const [strong]=JSON.parse(next.stdout).repositories;
    assert.equal(strong.challenge.detected,1);
    assert.equal(strong.challenge.trials[0].id,gap.id);
    assert.notEqual(strong.action?.reason,"test-gap");
    delete project.regression;
    examples(49);
    assert.equal((await run()).exitCode,2);
    const failed=JSON.parse(read().stdout).repositories[0];
    assert.equal(failed.action.reason,"test-failure");
    assert(!failed.challenge);
    assert.equal(failed.selected.behavior,"passed");
    // An existing test notices the generated file. Preserve the observed
    // gap, but withhold the patch when the original suite no longer passes.
    examples(50);
    f.change(1,test,body(51)+"    def test_isolated(self): self.assertFalse(list(__import__('pathlib').Path('.').glob('test_alchemi_*.py')))\n");
    approve();
    project.regression=true;
    const rejected=await run("--py-regressions");
    assert.equal(rejected.exitCode,2);
    assert.equal(rejected.repositories[0].challenge.status,"gap");
    assert.deepEqual(rejected.repositories[0].challenge.regression,{status:"unverified"});
    assert(!existsSync(patch));
    assert(!existsSync(proofPath));
    const retained=read();
    assert.equal(retained.status,2,retained.stderr);
    const [remaining]=JSON.parse(retained.stdout).repositories;
    assert(remaining.warnings.includes("regression-unverified"));
    const partial=setup();
    assert.equal(partial.status,0,partial.stderr);
    assert.equal(remaining.challenge.gaps,1);
    assert.equal(remaining.selected.behavior,"passed");
  });

test("integration batch requires explicit grants and cannot fall back to a normal selection",async t=>{
  const f=batchFixture(t);
  const {batch}=await import("./autopilot-batch.mjs");
  const never=()=>assert.fail("Unexpected discovery");
  const args=()=>[...f.flags(),"--py-integrations"];
  await assert.rejects(batch(args(),never),/plan/i);
  const p=f.projects[0],job={plan:join(f.parent,"missing.json"),sha256:"c".repeat(64),image:p.image,
    generatedHelpers:true,packageFiles:true};
  p.integration=job;
  const grants=["--generated-helpers","--package-files"];
  for (const flags of [f.flags(),args(),[...args(),grants[0]],[...args(),grants[1]],[...args(),...grants,grants[1]]])
    await assert.rejects(batch(flags,never),/plan/i);
  for (const change of [{plan:"relative"},{image:"latest"},{generatedHelpers:1},{report:"private"},{sha256:"bad"}]){
    p.integration={...job,...change};
    await assert.rejects(batch([...args(),...grants],never),/plan/i);
  }
  p.integration=job;
  p.sha256="0".repeat(64);
  f.commit(1);
  const result=await f.run(undefined,input=>{
    assert(!input.runtime && !input.selected);
    return f.analyze(input);
  },[...args(),...grants]);
  assert.equal(result.exitCode,2);
  assert.deepEqual(result.repositories[0].integration,{behavior:"unverified"});
  assert(!existsSync(join(f.latest,"integrations/store.json")));
  const row=JSON.parse(f.inbox("--py-suites").stdout).repositories[0];
  assert(row.warnings.includes("integration-unavailable"));
  assert(!row.warnings.includes("selection-unavailable"));
});

test("integration batch isolates projects and preserves independent results in the queue and handoff",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTHON_IMAGE},async t=>{
    const f=batchFixture(t,["store","other"]);
    f.commit(1,"audit-store");
    f.commit(2,"audit-store");
    const dir=join(f.parent,"1"),image=process.env.ALCHEMI_PYTHON_IMAGE;
    for (const id of [1,2]) {
      const source=readFileSync(join(f.parent,String(id),"src/postage.mjs"),"utf8");
      f.change(id,"src/postage.mjs",source.replace("> 50",">= 50"));
    }
    const read=handoffCheckout(f,1,"store"),test="tests/test_price.py";
    const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
    const plan=join(f.parent,"PRIVATE_OPERATOR.json");
    mkdirSync(join(dir,"tests"));
    f.change(1,test,"import unittest\nclass Test(unittest.TestCase):\n    def test_price(self): self.assertEqual(1,2,'PRIVATE_TEXT')\n");
    f.change(1,"PRIVATE_SETTINGS.txt","private");
    const head=f.commits.get(1);
    const cli=resolve("target/release/alchemi");
    const {snapshotId}=JSON.parse(execFileSync(cli,["test-plan",dir,"--head",head,"--focus",test]));
    const manifest={version:1,pythonPaths:["tests"],fixtures:{"PRIVATE_SETTINGS.txt":hash("private")}};
    const trial=spawnSync(cli,["run-tests",dir,"--test",test,"--head",head,"--diagnose","--framework","unittest",
      "--snapshot-id",snapshotId,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--generated-helpers","--input-manifest"],{input:JSON.stringify(manifest),encoding:"utf8"});
    assert.equal(trial.status,1,trial.stderr);
    const {collected,suiteId}=JSON.parse(trial.stdout).tests[0].first;
    const bytes=JSON.stringify({version:1,repository:"sample/store",id:1,headCommit:head,snapshotId,image,framework:"unittest",
      generatedHelpers:true,manifest,tests:[{test,collected,suiteId}]})+"\n";
    writeFileSync(plan,bytes,{mode:0o600});
    f.projects[0].integration={plan,image,sha256:hash(bytes),generatedHelpers:true,packageFiles:false};
    const run=()=>f.run(undefined,undefined,[...f.flags(),"--py-integrations","--generated-helpers","--handoffs"]);
    const summary=await run();
    const [entry]=summary.repositories;
    assert.equal(entry.integration.behavior,"failed",JSON.stringify(entry));
    assert.equal(entry.behavior,"passed");
    assert.equal(summary.exitCode,1);
    assert.equal(f.inbox("--py-suites").status,3);
    assert.equal(read().status,3);
    assert(!JSON.stringify(summary).includes("PRIVATE_"));
    const path=join(f.latest,"integrations/store.json"),raw=readFileSync(path,"utf8");
    assert(!raw.includes("PRIVATE_") && !raw.includes("manifest") && !raw.includes('"plan"'));
    assert.equal(hash(raw),entry.integration.receiptSha256);
    assert(!existsSync(join(f.latest,"handoffs/2/integrations/store.json")));
    const queue=()=>JSON.parse(f.inbox("--file-review","--py-suites").stdout).repositories.find(r=>r.id===1);
    const row=queue();
    assert.equal(row.integration.failed,1);
    assert.equal(row.action.reason,"integration-failure");
    assert.equal(row.integration.triage[0].current.failures[0].kind,"assertion");
    assert.deepEqual(row,JSON.parse(read().stdout).repositories[0]);
    const meta=join(f.latest,"metadata/summary.json");
    for(const edit of [r=>r.id++,r=>r.head="f".repeat(40),r=>r.files[0].second.skipped++,
      r=>r.files[0].diagnostics.failures={},r=>r.behavior="passed",r=>r.briefAt="2020-03-04T00:00:00.000Z"]){
      const changed=JSON.parse(raw);
      edit(changed);
      const data=JSON.stringify(changed)+"\n";
      entry.integration.receiptSha256=hash(data);
      writeFileSync(meta,JSON.stringify(summary));
      writeFileSync(path,data);
      const bad=queue();
      assert.equal(bad.integration,undefined);
      assert(bad.warnings.includes("integration-unavailable"));
      assert.deepEqual(bad.tests,row.tests);
    }
    const changed=JSON.parse(bytes);
    changed.tests[0].suiteId=hash("different collection");
    const rotated=JSON.stringify(changed)+"\n";
    writeFileSync(plan,rotated);
    f.projects[0].integration.sha256=hash(rotated);
    assert.equal((await run()).exitCode,2);
    assert.equal(queue().integration.changedCollections,1);
    assert.equal(queue().integration.failed,1);
    assert.equal(read().status,2);
    // An integration authorized for the first tip must disappear on a recheck.
    writeFileSync(plan,bytes);
    f.projects[0].integration.sha256=hash(bytes);
    let pass=0;
    const rechecked=await f.run(async(url,opts)=>{
      if(++pass===2)f.change(1,"README.md","new revision");
      return f.request(url,opts);
    },undefined,[...f.flags(),"--py-integrations","--generated-helpers","--handoffs","--recheck-moved"]);
    assert.equal(rechecked.exitCode,2);
    assert.equal(rechecked.repositories[0].head,f.commits.get(1));
    assert.equal(rechecked.repositories[0].behavior,"passed");
    assert.equal(rechecked.repositories[0].integration.behavior,"unverified");
    assert(!existsSync(join(f.latest,"handoffs/1/integrations/store.json")));
    assert(queue().warnings.includes("integration-unavailable"));
    f.change(1,test,"# moved");
    const moved=await run();
    assert.equal(moved.repositories[0].integration.behavior,"unverified");
    assert(!existsSync(join(f.latest,"integrations/store.json")));
    assert(queue().warnings.includes("integration-unavailable"));
  });

test("one-setting probes require explicit integration scope and operator opt-in before discovery",async t=>{
  const {batch}=await import("./autopilot-batch.mjs");
  const f=batchFixture(t),p=f.projects[0],flag="--py-isolation";
  const never=()=>assert.fail("Unexpected discovery");
  const args=()=>[...f.flags(),"--py-integrations",flag];
  p.isolation={withoutHelpers:true};
  await assert.rejects(batch([...f.flags(),flag],never),/plan/i);
  p.integration={plan:join(f.parent,"plan"),sha256:"c".repeat(64),image:p.image,generatedHelpers:false,packageFiles:false};
  for (const bad of [{},{withoutHelpers:true},{withoutPackages:true},{image:p.image},{image:"latest"},
    {omitFixtures:[]},{omitFixtures:["x","x"]},{omitFixtures:["../x"]},{command:"anything"},{withoutHelpers:false}]) {
    p.isolation=bad;
    await assert.rejects(batch(args(),never),/plan/i);
  }
  const priorInput={path:"data.txt",commit:"1".repeat(40),sha256:"a".repeat(64)};
  p.isolation={priorInput};
  await assert.rejects(batch(args(),never),/plan/i);
  for (const change of [{path:"../data.txt"},{commit:"HEAD"},{commit:"0".repeat(40)},{sha256:"wrong"},{extra:true}]) {
    p.isolation={priorInput:{...priorInput,...change}};
    await assert.rejects(batch([...args(),"--py-prior-input"],never),/plan/i);
  }
  p.isolation={omitFixtures:["data.txt"]};
  await assert.rejects(batch([...args(),"--py-prior-input"],never),/plan/i);
  await assert.rejects(batch([...f.flags(),"--py-integrations"],never),/plan/i);
  await assert.rejects(batch([...args(),flag],never),/plan/i);
  delete p.isolation;
  await assert.rejects(batch(args(),never),/plan/i);
});

test("one setting at a time reaches both readers without changing the passing integration",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1" || !process.env.ALCHEMI_PYTHON_IMAGE},async t=>{
    const f=batchFixture(t),p=f.projects[0],image=process.env.ALCHEMI_PYTHON_IMAGE;
    f.commit(1,"audit-store");
    const dir=join(f.parent,"1"),test="test_env.py",read=handoffCheckout(f,1,"store");
    const source=readFileSync(join(dir,"src/postage.mjs"),"utf8");
    f.change(1,"src/postage.mjs",source.replace("> 50",">= 50"));
    f.change(1,test,`import unittest, tempfile
from pathlib import Path
class Test(unittest.TestCase):
    def test_helpers(self): self.assertEqual(tempfile.gettempdir(), "/fixtures")
    def test_data(self): self.assertEqual(Path("PRIVATE_.txt").read_text(), "PRIVATE_TEXT")
    if Path("PRIVATE_DISCOVERY.txt").exists():
        def test_conditional(self): self.assertTrue(True)
`);
    f.change(1,"PRIVATE_.txt","PRIVATE_PRIOR");
    const priorCommit=f.commits.get(1);
    f.change(1,"PRIVATE_.txt","PRIVATE_TEXT");
    f.change(1,"PRIVATE_DISCOVERY.txt","PRIVATE_TEXT");
    const head=f.commits.get(1),hash=b=>createHash("sha256").update(b).digest("hex");
    const cli=resolve("target/release/alchemi");
    const {snapshotId}=JSON.parse(execFileSync(cli,["test-plan",dir,"--head",head,"--focus",test]));
    const manifest={version:1,pythonPaths:[test],fixtures:{
      "PRIVATE_.txt":hash("PRIVATE_TEXT"),"PRIVATE_DISCOVERY.txt":hash("PRIVATE_TEXT")}};
    const trial=JSON.parse(execFileSync(cli,["run-tests",dir,"--test",test,"--head",head,"--diagnose","--framework","unittest",
      "--snapshot-id",snapshotId,"--sandbox-image",image,"--docker-socket",process.env.ALCHEMI_DOCKER_SOCKET,
      "--generated-helpers","--input-manifest"],{input:JSON.stringify(manifest)}));
    const {collected,suiteId}=trial.tests[0].first;
    const plan=join(f.parent,"operator.json");
    const bytes=JSON.stringify({version:1,repository:"sample/store",id:1,headCommit:head,snapshotId,image,framework:"unittest",
      generatedHelpers:true,manifest,tests:[{test,collected,suiteId}]})+"\n";
    writeFileSync(plan,bytes,{mode:0o600});
    p.integration={plan,image,sha256:hash(bytes),generatedHelpers:true,packageFiles:false};
    const priorInput={path:"PRIVATE_.txt",commit:priorCommit,sha256:hash("PRIVATE_PRIOR")};
    p.isolation={withoutHelpers:true,omitFixtures:["PRIVATE_.txt"],priorInput};
    const run=()=>f.run(undefined,undefined,[...f.flags(),"--py-integrations","--generated-helpers","--handoffs","--py-isolation",
      ...(p.isolation.priorInput?["--py-prior-input"]:[])]);
    const summary=await run();
    assert.equal(summary.exitCode,0,JSON.stringify(summary));
    const queue=()=>JSON.parse(f.inbox("--file-review","--py-suites").stdout).repositories[0];
    const row=queue();
    assert.equal(row.integration.behavior,"passed");
    assert.equal(row.integration.passed,3);
    assert.equal(row.integration.isolation.status,"observed");
    assert.deepEqual(row.integration.isolation.trials.map(t=>[t.factor,t.failed,t.skipped,t.lines[0].line]),
      [["generatedHelpers",1,0,4],["fixture1",1,0,5],["priorFixture",1,0,5]]);
    assert.equal(row.integration.isolation.trials[2].sourceCommit,priorCommit);
    assert(row.action.suggestion.includes(priorCommit.slice(0,12)));
    assert.equal(row.action.reason,"integration-sensitivity");
    assert.deepEqual(row,JSON.parse(read().stdout).repositories[0]);
    const file=join(f.latest,"isolation/store.json"),raw=readFileSync(file,"utf8");
    assert.doesNotMatch(JSON.stringify([row,summary,raw]),/PRIVATE_|"manifest"|missingInputs/);
    assert(!JSON.stringify([row,summary,raw]).includes(priorInput.sha256));
    const setup=()=>spawnSync(resolve("tools/alchemi-agent"),["--root",dir,"--handoff",join(f.latest,"handoffs/1")],{encoding:"utf8"});
    const verified=setup();
    assert.equal(verified.status,0,verified.stderr);
    for(const edit of [r=>r.referenceId=hash("wrong"),r=>r.integrationSha256=hash("wrong"),
      r=>r.trials.reverse(),r=>r.trials[0].result.second.failed++,r=>r.trials[0].result.status="passed",
      r=>r.trials[0].result.diagnostics.next=["PRIVATE_"],r=>r.trials[0].result.first.skipped=true,
      r=>r.trials[2].sourceCommit=head,r=>delete r.trials[2].sourceCommit,r=>r.trials[0].sourceCommit=priorCommit,
      r=>r.trials[0].result.reportSha256=r.trials[1].result.reportSha256]) {
      const bad=JSON.parse(raw);
      edit(bad);
      const data=JSON.stringify(bad)+"\n";
      writeFileSync(file,data);
      summary.repositories[0].isolation.receiptSha256=hash(data);
      writeFileSync(join(f.latest,"metadata/summary.json"),JSON.stringify(summary));
      const rejected=queue();
      assert.equal(rejected.integration.passed,3);
      assert(!rejected.integration.isolation);
      assert(rejected.warnings.includes("isolation-unavailable"));
    }
    p.isolation={test,withoutHelpers:true,omitFixtures:["PRIVATE_DISCOVERY.txt"],
      priorInput:{...priorInput,sha256:hash("wrong")}};
    assert.equal((await run()).exitCode,2);
    const partial=queue();
    assert.equal(partial.integration.passed,3);
    assert.deepEqual(partial.integration.isolation.unavailable,["fixture1","priorFixture"]);
    assert.equal(partial.integration.isolation.trials.length,1);
    assert.equal(partial.integration.isolation.trials[0].failed,1);
    assert(partial.warnings.includes("isolation-unverified"));
    assert.deepEqual(partial,JSON.parse(read().stdout).repositories[0]);
    const counts=JSON.parse(f.inbox("--py-suites").stdout).repositories[0].integration.isolation;
    assert(!counts.test && !counts.trials[0].lines);
    const connection=setup();
    assert.equal(connection.status,0,connection.stderr);
    p.isolation={omitFixtures:["absent.txt"]};
    assert.equal((await run()).exitCode,2);
    assert(!existsSync(file));
    assert.equal(queue().integration.passed,3);
    assert(queue().warnings.includes("isolation-unavailable"));
    assert.equal(setup().status,2);
    const meta=join(f.latest,"handoffs/1/metadata/summary.json");
    const interrupted=json(meta);
    interrupted.repositories[0].imageIssue={status:"unlisted",roles:["isolation"]};
    writeFileSync(meta,JSON.stringify(interrupted)+"\n");
    const connected=setup();
    assert.equal(connected.status,0,connected.stderr);
  });

test("recurring delivery keeps scoped files separate and replaces a result when the tip moves",async t=>{
  const f=batchFixture(t,["heads","other"]);
  for (const p of f.projects) {
    f.commit(p.id);
    p.sha256="0".repeat(64);
  }
  const root=join(f.parent,"delivery"),current=join(root,"1/current");
  const flags=()=>[...f.flags(),"--handoffs","--agent-directory",root];
  const first=await f.run(undefined,undefined,flags());
  const original=realpathSync(current);
  const old=join(original,"agents/heads.json");
  assert.equal(first.exitCode,2);
  assert.equal(statSync(root).mode&0o077,0);
  assert.equal(statSync(join(root,"1")).mode&0o077,0);
  assert.equal(statSync(old).mode&0o077,0);
  assert.equal(statSync(old).nlink,1);
  assert.equal(join(realpathSync(root),"1",readlinkSync(current)),original);
  assert(!existsSync(join(current,"agents/other.json")));
  assert(!existsSync(join(current,"private-patches")));
  const summary=json(join(current,"metadata/summary.json"));
  assert.deepEqual(summary.repositories,[first.repositories[0]]);
  assert.equal(summary.planSha256,undefined);
  assert.deepEqual(Object.keys(json(join(current,"metadata/heads.json"))),["sample/heads"]);
  const bytes=readFileSync(old);
  writeFileSync(join(f.latest,"handoffs/1/agents/heads.json"),"unrelated edit");
  assert.deepEqual(readFileSync(old),bytes);
  let discovery=0;
  const next=await f.run(async(url,opts)=>{
    assert.equal(realpathSync(current),original);
    if(url.includes("/orgs/") && ++discovery===2)f.commits.set(1,"e".repeat(40));
    return f.request(url,opts);
  },undefined,flags());
  assert.equal(next.repositories[0].reason,"head-changed");
  assert.notEqual(realpathSync(current),original);
  assert.deepEqual(readFileSync(old),bytes);
  assert(!existsSync(join(current,"agents/heads.json")));
  assert(!existsSync(join(current,"heads.json")));
  assert.deepEqual(json(join(current,"metadata/summary.json")).repositories,[next.repositories[0]]);
  assert(existsSync(join(root,"2/current/agents/other.json")));
  const missing=await f.run(async()=>new Response(null,{status:403}),undefined,flags());
  assert.equal(missing.exitCode,2);
  assert(!existsSync(join(root,"2/current/agents/other.json")));
  assert.equal(json(join(root,"2/current/metadata/heads.json"))["sample/other"].unavailable,true);
});

test("recurring delivery rejects conflicting roots, scope changes, symlinks and overlapping writers",async t=>{
  const f=batchFixture(t);
  f.commit(1);
  f.projects[0].sha256="0".repeat(64);
  const root=join(f.parent,"delivery"),current=join(root,"1/current");
  const flags=(path=root)=>[...f.flags(),"--handoffs","--agent-directory",path];
  let calls=0;
  const never=async()=>{calls++;throw Error("unexpected network");};
  const reject=async args=>{await assert.rejects(f.run(never,undefined,args));assert.equal(calls,0);};
  await reject([...f.flags(),"--agent-directory",root]);
  await reject(flags("relative"));
  await reject([...flags(),"--agent-directory",root]);
  await reject(flags(f.dir));
  await reject(flags(join(f.dir,"nested")));
  await reject(flags(join(f.parent,"1","private")));
  const alias=join(f.parent,"alias");
  symlinkSync(f.dir,alias);
  await reject(flags(alias));
  const other=join(f.parent,"private");
  mkdirSync(other,{mode:0o700});
  writeFileSync(join(other,"keep"),"existing");
  await reject(flags(other));
  assert.equal(readFileSync(join(other,"keep"),"utf8"),"existing");
  const open=join(f.parent,"shared");
  mkdirSync(open);
  chmodSync(open,0o755);
  await reject(flags(open));
  await f.run(undefined,undefined,flags());
  const first=realpathSync(current);
  f.projects[0].name="replacement";
  await reject(flags());
  f.projects[0].name="store";
  f.projects[0].id=22;
  await reject(flags());
  f.projects[0].id=1;
  const different=flags();
  different[different.indexOf("--directory")+1]=join(f.parent,"other-batch");
  await reject(different);
  mkdirSync(join(root,".delivery-lock"));
  await reject(flags());
  rmSync(join(root,".delivery-lock"),{recursive:true});
  assert.equal(realpathSync(current),first);
  rmSync(current);
  writeFileSync(current,"keep");
  await reject(flags());
  assert.equal(readFileSync(current,"utf8"),"keep");
  rmSync(current);
  symlinkSync(other,current);
  await reject(flags());
  assert.equal(realpathSync(current),realpathSync(other));
  renameSync(join(root,"1"),join(root,"moved"));
  symlinkSync(other,join(root,"1"));
  await reject(flags());
  assert(!existsSync(join(other,"current")));
});

test("recurring delivery updates a live read-only agent after a failing contract and withdraws a lost tip",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const sdk=createRequire(new URL("../packages/alchemi-mcp/package.json",import.meta.url));
    const {Client}=sdk("@modelcontextprotocol/sdk/client/index.js");
    const {StdioClientTransport}=sdk("@modelcontextprotocol/sdk/client/stdio.js");
    const f=batchFixture(t),root=join(f.parent,"delivery"),current=join(root,"1/current");
    f.commit(1,"audit-store");
    handoffCheckout(f,1,"store");
    const checkout=join(f.parent,"1");
    const flags=[...f.flags(),"--handoffs","--embedded-python","--agent-directory",root];
    const run=request=>f.run(request,undefined,flags);
    const first=await run();
    assert.equal(first.exitCode,1);
    const original=realpathSync(current);
    const config=JSON.parse(execFileSync(resolve("tools/alchemi-agent"),["--handoff",current],{cwd:checkout}));
    const options=config.mcpServers.alchemi;
    assert(options.args.includes(current));
    assert(!JSON.stringify(config).includes(original));
    const client=new Client({name:"recurring-test",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({...options,cwd:checkout,env:{PATH:process.env.PATH},stderr:"pipe"}));
    assert((await client.listTools()).tools.every(tool=>tool.annotations.readOnlyHint));
    const call=(name="alchemi_inbox")=>client.callTool({name,arguments:name==="alchemi_next"?{focus:"reviewed"}:{}});
    const failed=(await call()).structuredContent;
    assert.equal(failed.reviewedCommit,first.repositories[0].head);
    assert.equal(failed.scheduled.failed,1);
    const file=join(checkout,"src/postage.mjs");
    f.change(1,"src/postage.mjs",readFileSync(file,"utf8").replace("> 50",">= 50"));
    const next=await run();
    assert.equal(next.exitCode,0);
    assert.notEqual(realpathSync(current),original);
    assert.equal(json(join(original,"store.json")).failed,1);
    const corrected=(await call()).structuredContent;
    assert.equal(corrected.reviewedCommit,next.repositories[0].head);
    assert.equal(corrected.scheduled.failed,0);
    assert.equal(corrected.verifiedPatch,false);
    assert.equal((await call("alchemi_next")).structuredContent.reviewedCommit,corrected.reviewedCommit);
    assert.equal((await run(async()=>new Response(null,{status:403}))).exitCode,2);
    for(const name of ["alchemi_next","alchemi_inbox"]) assert.equal((await call(name)).isError,true);
    assert.equal((await run()).exitCode,0);
    assert.equal((await call()).structuredContent.scheduled.failed,0);
  });

test("recurring delivery detects a changed destination before switching any project",async t=>{
  const f=batchFixture(t,["store","other"]);
  for (const p of f.projects) {
    f.commit(p.id);
    p.sha256="0".repeat(64);
  }
  const root=join(f.parent,"delivery");
  const flags=()=>[...f.flags(),"--handoffs","--agent-directory",root];
  await f.run(undefined,undefined,flags());
  const first=join(root,"1/current"),second=join(root,"2/current");
  const before=realpathSync(first);
  let changed=false;
  await assert.rejects(f.run(async(url,opts)=>{
    if (!changed) {
      changed=true;
      rmSync(second);
      writeFileSync(second,"operator file");
    }
    return f.request(url,opts);
  },undefined,flags()),/delivery scope/);
  assert(changed);
  assert.equal(readFileSync(second,"utf8"),"operator file");
  assert.equal(realpathSync(first),before);
  assert(!existsSync(f.latest));
  assert(!existsSync(join(root,".delivery-lock")));
  assert(!existsSync(join(f.dir,".batch-lock")));
  rmSync(second);
  renameSync(join(root,"2"),join(root,"temp"));
  renameSync(join(root,"1"),join(root,"2"));
  renameSync(join(root,"temp"),join(root,"1"));
  await assert.rejects(f.run(undefined,undefined,flags()),/delivery scope/);
});

test("recheck moved heads requires explicit opt-in and does no extra work on stable branches",async t=>{
  const f=batchFixture(t),flag="--recheck-moved";
  f.commit(1);
  f.projects[0].sha256="0".repeat(64);
  await assert.rejects(f.run(undefined,undefined,[...f.flags(),flag,flag]),/plan/);
  assert.equal(f.requests.length,0);
  const old=await f.run();
  assert(!existsSync(join(f.latest,"metadata/rechecks.json")));
  const next=await f.run(undefined,undefined,[...f.flags(),flag]);
  assert.deepEqual(next.repositories,old.repositories);
  assert.equal(next.exitCode,2);
  assert.equal(f.requests.length,4);
  assert.equal(f.snapshots.length,2);
  assert.deepEqual(json(join(f.latest,"metadata/rechecks.json")).projects,[]);
  const rolledBack=await f.run();
  assert.deepEqual(rolledBack.repositories,old.repositories);
  assert(!existsSync(join(f.latest,"metadata/rechecks.json")));
});

test("recheck moved heads requires a complete initial inventory even if a newer commit is available",async t=>{
  const f=batchFixture(t,["missing","broken"]);
  f.commit(1);
  f.commit(2);
  let pass=0,calls=0;
  const result=await f.run(async(url,opts)=>{
    if (++pass===1) return Response.json([metadata(2,"broken")]);
    if (pass===2) f.change(2,"index.js","export const x=1;");
    return f.request(url,opts);
  },()=>{calls++;return {error:"download"};},[...f.flags(),"--recheck-moved"]);
  assert.equal(pass,2);
  assert.equal(calls,1);
  assert.deepEqual(result.repositories.map(r=>r.reason),["inventory","inventory"]);
  assert.deepEqual(json(join(f.latest,"metadata/rechecks.json")).projects,[]);
});

test("recheck moved heads replaces only changed inventories and revalidates the whole batch",async t=>{
  const f=batchFixture(t,["one","stable","late","again","lost"]);
  for (const p of f.projects) {
    f.commit(p.id);
    p.sha256="0".repeat(64);
  }
  const old=new Map(f.commits),sampled=new Map(),seen=[];
  let pass=0;
  const result=await f.run(async(url,opts)=>{
    pass++;
    if(pass===2) {
      for (const id of [1,4]) {
        f.change(id,"index.js","export const x=1;");
        sampled.set(id,f.commits.get(id));
      }
      return Response.json(f.projects.map(p=>metadata(p.id,p.name,{private:p.id===5})));
    }
    if(pass===4) {
      f.change(3,"index.js","export const y=2;");
      f.commits.set(4,old.get(4)); // Never revive the first result on a rewind.
    }
    return f.request(url,opts);
  },input=>{seen.push([input.repository,input.head]);return f.analyze(input);},
  [...f.flags(),"--recheck-moved","--handoffs"]);
  assert.equal(pass,4);
  assert.equal(result.exitCode,2);
  assert.deepEqual(seen,[...f.projects.map(p=>["sample/"+p.name,old.get(p.id)]),
    ["sample/one",sampled.get(1)],["sample/again",sampled.get(4)]]);
  assert.deepEqual(result.repositories.map(r=>r.reason),["contract","contract","head-changed","head-changed","identity"]);
  const log=json(join(f.latest,"metadata/rechecks.json"));
  assert.deepEqual(log,{version:1,planSha256:result.planSha256,generatedAt:result.generatedAt,
    projects:[1,4].map(id=>({repository:"sample/"+f.projects[id-1].name,id,previous:old.get(id),requested:sampled.get(id)}))});
  assert.equal(json(join(f.latest,"agents/one.json")).head,sampled.get(1));
  assert.equal(json(join(f.latest,"agents/stable.json")).head,old.get(2));
  assert(!existsSync(join(f.latest,"handoffs/1/metadata/rechecks.json")));
  for (const name of ["late","again","lost"]) {
    assert(!existsSync(join(f.latest,"agents",name+".json")));
    assert(!existsSync(join(f.latest,name+".json")));
  }
});

test("recheck moved heads cannot follow a replacement, a second move or a failed lookup",async t=>{
  const f=batchFixture(t);
  f.commit(1);
  f.projects[0].sha256="0".repeat(64);
  for (const mode of ["replacement","moved","lost","snapshot","discovery","final"]) {
    let calls=0,pass=0;
    if(!f.commits.has(1))f.change(1,"index.js","export const x=0;");
    const result=await f.run(async(url,opts)=>{
      pass++;
      if(pass===2) f.change(1,"index.js","export const x='"+mode+"';");
      if(pass===3) {
        if(mode==="replacement")return Response.json([metadata(2,"store")]);
        if(mode==="moved")f.change(1,"index.js","export const other=1;");
        if(mode==="lost")f.commits.delete(1);
        if(mode==="discovery")return new Response(null,{status:403});
      }
      if(pass===4 && mode==="final")return new Response(null,{status:403});
      return f.request(url,opts);
    },input=>{
      calls++;
      if(calls===2 && mode==="snapshot")return {error:"download"};
      return f.analyze(input);
    },[...f.flags(),"--recheck-moved","--handoffs"]);
    assert.equal(pass,4,mode);
    assert.equal(calls,["snapshot","final"].includes(mode)?2:1,mode);
    assert.equal(result.exitCode,2);
    assert(!existsSync(join(f.latest,"handoffs/1/agents/store.json")),mode);
    assert(!existsSync(join(f.latest,"store.json")),mode);
  }
});

test("recheck moved heads delivers only the corrected contract to the queue and recurring agent",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=batchFixture(t),root=join(f.parent,"delivery");
    f.commit(1,"audit-store");
    const old=f.commits.get(1),runs=[],read=handoffCheckout(f,1,"store");
    let pass=0;
    const result=await f.run(async(url,opts)=>{
      if(++pass===2){
        const path="src/postage.mjs";
        f.change(1,path,readFileSync(join(f.parent,"1",path),"utf8").replace("> 50",">= 50"));
      }
      return f.request(url,opts);
    },async input=>{
      const output=await f.analyze(input);
      if(input.runtime)runs.push([input.head,output.code]);
      return output;
    },[...f.flags(),"--handoffs","--agent-directory",root,"--embedded-python","--recheck-moved"]);
    const head=f.commits.get(1),current=join(root,"1/current");
    assert.deepEqual(runs,[[old,1],[head,0]]);
    assert.equal(result.exitCode,0);
    assert.equal(result.repositories[0].head,head);
    const queue=f.inbox("--file-review","--embedded-python");
    assert.equal(queue.status,0,queue.stderr);
    const row=JSON.parse(queue.stdout).repositories[0];
    assert.equal(row.tests.behavior,"passed");
    assert.deepEqual(JSON.parse(read().stdout).repositories[0],row);
    assert.equal(json(join(current,"agents/store.json")).head,head);
    assert.equal(json(join(current,"store.json")).head,head);
    assert(!existsSync(join(current,"metadata/rechecks.json")));
    assert(!JSON.stringify(row).includes(old));
  });

// Watch keeps only scheduling metadata. Every published receipt comes from a new batch.
function watchFixture(t,names) {
  const f=batchFixture(t,names),agents=join(f.parent,"agents");
  const args=()=>["--",...f.flags(),"--handoffs","--agent-directory",agents];
  const head=repo=>f.commits.get(f.projects.find(p=>repo.endsWith("/"+p.name)).id);
  const review=id=>join(agents,String(id),"current");
  const events=[];
  const run=async(cycles,options={},argv=args())=>{
    const {watch}=await import("./autopilot-watch.mjs");
    return watch(["--cycles",String(cycles),...argv],{request:f.request,analyze:f.analyze,head,
      sleep:async()=>{},emit:event=>events.push(event),...options});
  };
  return {...f,agents,args,head,review,events,watch:run};
}

test("watch validates scope and cadence before discovery and drains on shutdown",async t=>{
  const f=watchFixture(t);
  const flags=f.args();
  const fail=()=>assert.fail("unexpected discovery");
  for (const extra of [["--interval-minutes","0"],["--interval-minutes","2"],["--interval-minutes","61"],
    ["--cycles","1"],["--token","secret"],["--interval-minutes","05"]])
    await assert.rejects(f.watch(1,{request:fail},[...extra,...flags]));
  await assert.rejects(f.watch(1,{request:fail},flags.slice(1)));
  await assert.rejects(f.watch(1,{request:fail},["--",...f.flags()]));
  assert(!existsSync(f.dir));
  const stop=new AbortController();
  const finished=await f.watch(3,{signal:stop.signal,request:async()=>{stop.abort();throw Error("offline");}});
  assert.equal(finished.exitCode,2);
  assert.equal(f.events.length,1);
  assert.equal(f.events[0].projects[0].reason,"head-unavailable");
  assert(!existsSync(join(f.dir,".batch-lock")));
  assert(!existsSync(join(f.agents,".delivery-lock")));
});

test("watch retries discovery, refuses swapped IDs and never reuses prior state after restart",async t=>{
  const f=watchFixture(t),[p]=f.projects;
  p.id=77;
  let requests=0;
  const result=await f.watch(2,{request:(...args)=>{requests++;return f.request(...args);},
    head:assert.fail,analyze:assert.fail,sleep:async ms=>{
      assert.equal(ms,600000);
      await assert.rejects(f.watch(1,{request:assert.fail}),/EEXIST/);
    }});
  assert.equal(requests,2);
  assert.equal(result.exitCode,2);
  assert.equal(result.projects[0].reason,"identity");
  assert.equal(result.refreshed,0);
  assert.equal(f.events[0].refreshed,1);
  const first=readlinkSync(f.review(77));
  const restarted=await f.watch(1,{head:assert.fail,analyze:assert.fail});
  assert.equal(restarted.refreshed,1);
  assert.notEqual(readlinkSync(f.review(77)),first);
  assert.deepEqual(json(join(f.dir,"status.json")),restarted);
  assert.equal(statSync(join(f.dir,"status.json")).mode&0o777,0o600);
  assert.doesNotMatch(JSON.stringify(restarted),/socket|contract|\/Users\/|report\.json/);
  await assert.rejects(f.run(),/watch/i);
});

test("watch rejects a changed plan before the next request and releases both locks",async t=>{
  const f=watchFixture(t);
  let discovery=0;
  await assert.rejects(f.watch(2,{request:async()=>{discovery++;throw Error("offline");},
    sleep:async()=>writeFileSync(f.plan,"{}")}),/plan/);
  assert.equal(discovery,1);
  assert.equal(json(join(f.dir,"status.json")).state,"failed");
  assert(!existsSync(join(f.dir,".batch-lock")));
  assert(!existsSync(join(f.agents,".delivery-lock")));
});

test("watch follows one moving branch, expires unchanged reviews and invalidates lost access",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t,["store","shop"]);
    for (const i of [1,2]) f.commit(i,"audit-store");
    let time=Date.now(),offline=false;
    const tests=[],links=[];
    const result=await f.watch(6,{
      now:()=>time,request:(...args)=>offline?Promise.reject(Error("offline")):f.request(...args),
      analyze:input=>{
        if (input.runtime) tests.push(input.repository);
        return f.analyze(input);
      },
      sleep:async()=>{
        links.push([readlinkSync(f.review(1)),readlinkSync(f.review(2))]);
        switch (links.length) {
          case 1:break;
          case 2:f.change(1,"notes.txt","new");break;
          case 3:time+=3600001;break;
          case 4:offline=true;break;
          case 5:
            for (const i of [1,2]) {
              const dir=f.review(i);
              assert.equal(json(join(dir,"metadata/summary.json")).exitCode,2);
              assert(!existsSync(join(dir,"agents",i===1?"store.json":"shop.json")));
            }
            offline=false;
        }
      },
    });
    assert.deepEqual(f.events.map(e=>e.refreshed),[2,0,1,2,2,2]);
    assert.deepEqual(links[0],links[1]);
    assert.notEqual(links[2][0],links[1][0]);
    assert.equal(links[2][1],links[1][1]);
    assert.notEqual(links[2][1],links[3][1]);
    assert.deepEqual(tests.map(repo=>repo.split("/")[1]),["store","shop","store","store","shop","store","shop"]);
    assert.equal(result.exitCode,1);
    for(const row of result.projects) {
      assert.equal(row.head,f.commits.get(row.id));
      assert.equal(row.exitCode,1);
      const review=json(join(f.review(row.id),"metadata/summary.json"));
      assert.equal(review.generatedAt,row.generatedAt);
      assert.equal(review.repositories[0].behavior,"failed");
      assert.deepEqual(json(join(f.dir,"updates",row.batch,"handoffs",String(row.id),"metadata/summary.json")),review);
    }
  });

test("watch refuses unsafe roots and preserves unrelated files",async t=>{
  const f=watchFixture(t);
  const never={request:assert.fail,analyze:assert.fail};
  mkdirSync(f.dir,{mode:0o700});
  const keep=join(f.dir,"status.json");
  writeFileSync(keep,"do not replace");
  await assert.rejects(f.watch(1,never),/scope/);
  assert.equal(readFileSync(keep,"utf8"),"do not replace");
  rmSync(keep);
  mkdirSync(join(f.dir,".git"));
  await assert.rejects(f.watch(1,never),/scope/);
  assert(!existsSync(join(f.dir,".batch-lock")));
});

test("watch keeps a connected agent current and withdraws a rotated contract even on an idle branch",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t);
    const checkout=join(f.parent,"1"),current=f.review(1);
    f.commit(1,"audit-store");
    handoffCheckout(f,1,"store");
    const [p]=f.projects;
    const bytes=readFileSync(p.contract);
    p.contract=join(f.parent,"operator.json");
    writeFileSync(p.contract,bytes,{mode:0o600});
    const sdk=createRequire(new URL("../packages/alchemi-mcp/package.json",import.meta.url));
    const {Client}=sdk("@modelcontextprotocol/sdk/client/index.js");
    const {StdioClientTransport}=sdk("@modelcontextprotocol/sdk/client/stdio.js");
    const client=new Client({name:"watch-test",version:"1"});
    t.after(()=>client.close());
    const next=()=>client.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}});
    let executions=0;
    await f.watch(4,{analyze:input=>{
      if (input.runtime) executions++;
      return f.analyze(input);
    },sleep:async()=>{
      switch (f.events.length) {
        case 1:{
          const {mcpServers}=JSON.parse(execFileSync(resolve("tools/alchemi-agent"),["--handoff",current],{cwd:checkout}));
          await client.connect(new StdioClientTransport({...mcpServers.alchemi,cwd:checkout,env:{PATH:process.env.PATH},stderr:"pipe"}));
          assert((await client.listTools()).tools.every(tool=>tool.annotations.readOnlyHint));
          assert.equal((await next()).structuredContent.contract,"failed");
          const file="src/postage.mjs";
          f.change(1,file,readFileSync(join(checkout,file),"utf8").replace("> 50",">= 50"));
          break;
        }
        case 2:
          assert.equal((await next()).structuredContent.contract,"passed");
          writeFileSync(p.contract,"{}");
          break;
        case 3:
          assert.equal((await next()).isError,true);
          assert.equal(f.events.at(-1).projects[0].reason,"approval-changed");
          writeFileSync(p.contract,bytes);
      }
    }});
    assert.equal(executions,3);
    assert.deepEqual(f.events.map(e=>e.exitCode),[1,0,2,0]);
    const currentAction=(await next()).structuredContent;
    assert.equal(currentAction.reviewedCommit,f.commits.get(1));
    assert.equal(currentAction.contract,"passed");
    assert.equal(currentAction.verifiedPatch,false);
  });

test("watch withdraws an idle project moving during a sibling's review and checks it next",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t,["store","shop"]);
    for (const i of [1,2]) f.commit(i,"audit-store");
    const executed=[];
    await f.watch(3,{analyze:input=>{
      if (input.runtime) {
        executed.push(input.repository);
        if (f.events.length===1) f.change(2,"other.txt","second tip");
      }
      return f.analyze(input);
    },sleep:async()=>{
      if (f.events.length===1) f.change(1,"notes.txt","first tip");
      else {
        const idle=f.events.at(-1).projects[1];
        assert.equal(idle.reason,"head-changed");
        assert.equal(idle.exitCode,2);
        assert(!existsSync(join(f.review(2),"agents/shop.json")));
      }
    }});
    assert.deepEqual(executed,["sample/store","sample/shop","sample/store","sample/shop"]);
    assert.equal(f.events.at(-1).projects[1].head,f.commits.get(2));
    assert.equal(f.events.at(-1).projects[1].trigger,"retry");
    assert.equal(f.events.at(-1).refreshed,1);
  });

test("watch repairs a missing current link and stops promptly during the poll delay",async t=>{
  const f=watchFixture(t);
  const control=new AbortController();
  f.projects[0].id=77;
  let first;
  const result=await f.watch(3,{head:assert.fail,analyze:assert.fail,
    signal:control.signal,sleep:async()=>{
      if (f.events.length===1) {
        first=readlinkSync(f.review(77));
        rmSync(f.review(77));
      } else control.abort();
    }});
  assert.equal(result.cycle,2);
  assert.equal(result.refreshed,1);
  assert.notEqual(readlinkSync(f.review(77)),first);
  assert(!existsSync(join(f.dir,".batch-lock")));
});

test("watch rejects a plan edited during discovery before publishing any results",async t=>{
  const f=watchFixture(t);
  await assert.rejects(f.watch(1,{request:async(...args)=>{
    writeFileSync(f.plan,"{}");
    return f.request(...args);
  },head:()=>{throw Error("unavailable");}}),/plan/);
  assert(!existsSync(f.review(1)));
  assert(!existsSync(join(f.dir,"updates")));
  assert.equal(json(join(f.dir,"status.json")).state,"failed");
});

test("watch service unit pins the approved invocation without starting the worker",t=>{
  const f=watchFixture(t),args=[...f.args(),"--recheck-moved"];
  const script=resolve("tools/autopilot-watch.mjs");
  const render=flags=>spawnSync(process.execPath,[script,"--systemd-unit",...flags],{encoding:"utf8",timeout:5000});
  const result=render(["--interval-minutes","7",...args]);
  assert.equal(result.status,0,result.stderr);
  const command=result.stdout.match(/^ExecStart=(.+)$/m)[1].split(" ");
  assert.deepEqual(command,[process.execPath,script,"--service","--interval-minutes","7",...args]);
  for (const setting of ["Restart=on-failure","UMask=0077","KillMode=mixed","StandardOutput=null",
    "PrivateTmp=yes","WantedBy=default.target"]) assert(result.stdout.split("\n").includes(setting));
  for (const bad of [["--cycles","1",...args],["--service",...args],["--systemd-unit",...args],
    ["--",...f.flags()],args.map(a=>a===args[4]?"0".repeat(64):a),
    ...["%h","$HOME","two words","\nExecStart=/bin/false",";","'"].map(x=>args.map(a=>a===f.dir?f.dir+x:a))]) {
    const failure=render(bad);
    assert.equal(failure.status,2);
    assert.equal(failure.stdout,"");
  }
  assert(!existsSync(f.dir));
  assert(!existsSync(f.agents));
});

test("watch service recovers both locks after SIGKILL and republishes fresh evidence",
  {skip:process.platform!=="linux",timeout:20000},async t=>{
    const {watch}=await import("./autopilot-watch.mjs");
    const {spawn}=await import("node:child_process");
    const {once}=await import("node:events");
    const f=watchFixture(t),args=["--service",...f.args()];
    const child=spawn(process.execPath,["--input-type=module","-e",`
      import {watch} from "./tools/autopilot-watch.mjs";
      await watch(process.argv.slice(1),{request:async()=>{
        console.log("checking");
        await new Promise(resolve=>setTimeout(resolve,30000));
      }});
    `,"--",...args],{stdio:["ignore","pipe","inherit"]});
    t.after(()=>child.kill("SIGKILL"));
    const exit=once(child,"exit");
    const ready=await Promise.race([once(child.stdout,"data"),exit]);
    assert.equal(String(ready[0]).trim(),"checking");
    const locks=[join(f.dir,".batch-lock"),join(f.agents,".delivery-lock")];
    const inodes=locks.map(path=>statSync(path).ino);
    await assert.rejects(watch(args,{request:assert.fail}),{code:"EEXIST"});
    const competing=args.map(a=>a===f.dir?join(f.parent,"second"):a);
    await assert.rejects(watch(competing,{request:assert.fail}),{code:"EEXIST"});
    await assert.rejects(f.watch(1,{request:assert.fail}),{code:"EEXIST"});
    child.kill("SIGKILL");
    assert.equal((await exit)[1],"SIGKILL");
    const restart=async()=>{
      const stop=new AbortController();
      const last=await watch(args,{signal:stop.signal,request:async()=>{throw Error("offline");},
        emit:()=>stop.abort()});
      assert.equal(last.exitCode,2);
      assert.equal(last.refreshed,1);
      return readlinkSync(f.review(1));
    };
    assert.notEqual(await restart(),await restart());
    assert.deepEqual(locks.map(path=>statSync(path).ino),inodes);
    await assert.rejects(f.watch(1,{request:assert.fail}),{code:"EEXIST"});
  });

test("watch service refuses foreign locks and unmarked data before discovery",
  {skip:process.platform!=="linux"},async t=>{
    const {watch}=await import("./autopilot-watch.mjs");
    const {linkSync}=await import("node:fs");
    for (const [name,prepare] of [
      ["directory",p=>mkdirSync(p)],["file",p=>writeFileSync(p,"alchemi-service-lock/v2\n",{mode:0o600})],
      ["exposed",p=>{writeFileSync(p,"alchemi-service-lock/v1\n");chmodSync(p,0o644);}],
      ["symlink",(p,f)=>symlinkSync(f.plan,p)],["hardlink",(p,f)=>linkSync(f.plan,p)],
      ["foreign",p=>writeFileSync(p+"-unrelated","preserve")],
    ]) {
      const f=watchFixture(t);
      mkdirSync(f.dir,{mode:0o700});
      const lock=join(f.dir,".batch-lock");
      const args=["--service",...f.args()];
      prepare(lock,f);
      let requests=0;
      await assert.rejects(watch(args,{request:async()=>{requests++;throw Error("offline");},sleep:assert.fail}));
      assert.equal(requests,0,name);
      assert.equal(existsSync(lock),name!=="foreign");
      assert(!existsSync(f.agents));
    }
  });

test("watch image inventory checks every approved role without executing or publishing",async t=>{
  const f=watchFixture(t),[p]=f.projects;
  const job={image:"sha256:"+"d".repeat(64),sha256:p.sha256,report:p.contract};
  p.selection=job;
  p.rust={...job,compareImage:"sha256:"+"e".repeat(64)};
  p.integration={plan:p.contract,image:p.image,sha256:p.sha256,generatedHelpers:false,packageFiles:false};
  p.isolation={image:job.image};
  const args=[...f.args(),"--rust-suites","--rust-comparisons","--py-suites","--py-integrations","--py-isolation"];
  const cli=flags=>spawnSync(process.execPath,["tools/autopilot-watch.mjs","--check-images",...flags],
    {encoding:"utf8",timeout:15000});
  const result=cli(args.map(a=>a===args[8]?join(f.parent,"absent.sock"):a));
  assert.equal(result.status,2);
  const report=JSON.parse(result.stdout);
  assert.deepEqual(report.projects[0].images.map(i=>i.role),
    ["contract","selection","integration","isolation","rust","comparison"]);
  assert(report.projects[0].images.every(i=>i.status==="unavailable"));
  assert(!result.stdout.includes(f.parent));
  for (const flags of [["--service",...args],["--cycles","1",...args],["--systemd-unit",...args],
    ["--check-images",...args],args.map(a=>a===args[4]?"0".repeat(64):a)]) {
    const bad=cli(flags);
    assert.equal(bad.status,2);
    assert.equal(bad.stdout,"");
  }
  assert(!existsSync(f.dir) && !existsSync(f.agents));
  const {imageReport,imageIssue,inventory}=await import("./image-health.mjs");
  const present=new Set([p.image,job.image]);
  const config={projects:[p],owner:"sample"};
  const partial=imageReport(config,present);
  assert.equal(partial.exitCode,2);
  assert.equal(partial.projects[0].images.at(-1).status,"unlisted");
  assert.equal(imageReport(config,new Set([...present,p.rust.compareImage])).exitCode,0);
  assert.deepEqual(imageIssue(p,{verdict:"review",rust:{behavior:"unverified"}},present),
    {status:"unlisted",roles:["comparison"]});
  assert.equal(imageIssue(p,{verdict:"review",rust:{behavior:"unverified",approvalRequired:true}},present),undefined);
  assert.equal(imageIssue(p,{verdict:"review",reason:"workspace-drift",behavior:"unverified",
    selection:{behavior:"unverified",inputChanges:{changed:1}}},new Set()),undefined);
  for (const failure of [{status:1,stdout:""},{status:0,stdout:"PRIVATE\n"},{status:null},
    {status:0,stdout:p.image+"\n",error:Error("overflow")}])
    assert.equal(inventory("/private.sock",f.parent,(command,argv,options)=>{
      assert.equal(command,"docker");
      assert.deepEqual(argv,["--host","unix:///private.sock","image","ls","--all","--quiet","--no-trunc"]);
      assert.deepEqual(options.env,{PATH:process.env.PATH,HOME:f.parent});
      return failure;
    }),null);
});

test("watch image recovery distinguishes empty integration attempts and unavailable Rust runners from test failures",async()=>{
  const {imageIssue,recovered}=await import("./image-health.mjs");
  const p={integration:{image:"a"},rust:{image:"b",compareImage:"c"}};
  const job={behavior:"unverified",receiptSha256:"x"};
  const row={verdict:"review",integration:job,rust:job};
  const empty={first:null,second:null,status:"unverified",diagnostics:{state:"incomplete"}};
  const unavailable={reason:"runnerUnavailable",attempts:Array(2).fill({stage:"runnerUnavailable"})};
  const result={integration:{receipt:{files:[empty,empty]}},
    rust:{receipt:{report:{original:{reason:"repeatedPass"},alternative:unavailable}}}};
  const issue=imageIssue(p,row,new Set(),result);
  assert.deepEqual(issue,{status:"unlisted",roles:["integration","comparison"]});
  assert(!recovered(p,issue,new Set(["b"])));
  assert(recovered(p,issue,new Set(["c"])));
  assert.deepEqual(imageIssue(p,row,null,result),{...issue,status:"unavailable"});
  assert.equal(imageIssue(p,row,new Set(["a","c"]),result),undefined);
  result.integration.receipt.files[1]={...empty,first:{}};
  result.rust.receipt.report.alternative={reason:"buildUnavailable"};
  assert.equal(imageIssue(p,row,new Set(),result),undefined);
  result.rust.receipt.report=unavailable;
  assert.deepEqual(imageIssue(p,row,new Set(),result),{status:"unlisted",roles:["rust"]});
  result.rust.receipt.report={...unavailable,attempts:[{stage:"runnerUnavailable"},{stage:"complete"}]};
  assert.equal(imageIssue(p,row,new Set(),result),undefined);
});

test("watch image observations retain independent integration and Rust reports with no execution",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t),[p]=f.projects,cwd=join(f.parent,"1"),current=f.review(1);
    f.commit(1,"audit-store");
    handoffCheckout(f,1,"store");
    const source=join(cwd,"src/postage.mjs"),test="test_price.py";
    f.change(1,"src/postage.mjs",readFileSync(source,"utf8").replace("> 50",">= 50"));
    f.change(1,test,"import unittest\nclass Test(unittest.TestCase):\n    def test_price(self): self.assertTrue(True)\n");
    f.change(1,"guard.rs","#[test] fn check() {}");
    const head=f.commits.get(1),hash=data=>createHash("sha256").update(data).digest("hex");
    const image="sha256:"+hash(f.parent),cli=resolve("target/release/alchemi");
    const {snapshotId}=JSON.parse(execFileSync(cli,["test-plan",cwd,"--head",head,"--focus",test]));
    const plan=join(f.parent,"integration.json"),report=join(f.parent,"rust.json");
    const scope=JSON.stringify({version:1,repository:"sample/store",id:1,headCommit:head,snapshotId,image,
      framework:"unittest",generatedHelpers:false,manifest:{version:1,pythonPaths:[test],fixtures:{}},
      tests:[{test,collected:1,suiteId:hash("suite")}]})+"\n";
    writeFileSync(plan,scope,{mode:0o600});
    p.integration={plan,image,sha256:hash(scope),generatedHelpers:false,packageFiles:false};
    const bytes=execFileSync(cli,["rust-test",cwd,"--head",head,"--standalone","guard.rs","--sandbox-image",image,"--plan"]);
    writeFileSync(report,bytes,{mode:0o600});
    p.rust={report,image,sha256:hash(bytes)};
    // Simulate the missing ID reappearing only at the start of poll three.
    // Its actual absence during the new runs must keep the queue incomplete.
    const {inventory}=await import("./image-health.mjs");
    let restored=false,attempts=0;
    const watched=await f.watch(3,{
      inventory:(...args)=>{
        const ids=inventory(...args);
        assert(ids && !ids.has(image));
        if (f.events.length===2 && !restored) {
          ids.add(image);
          restored=true;
        }
        return ids;
      },
      analyze:input=>{
        if (input.selected) attempts++;
        return f.analyze(input);
      },
    },[...f.args(),"--py-integrations","--rust-suites"]);
    const issue={status:"unlisted",roles:["integration","rust"]};
    const [row]=watched.projects;
    assert.deepEqual(f.events.map(e=>e.refreshed),[1,0,1]);
    assert.equal(attempts,4);
    assert.equal(row.trigger,"image-recovery");
    assert.notEqual(row.batch,f.events[0].projects[0].batch);
    assert.equal(watched.exitCode,2);
    assert.deepEqual(row.imageIssue,issue);
    const scoped=join(current,"metadata"),summary=json(join(scoped,"summary.json"));
    const [entry]=summary.repositories;
    assert.equal(entry.imageIssue,undefined);
    assert(entry.integration.receiptSha256 && entry.rust.receiptSha256);
    const file=join(scoped,"runner-images.json"),saved=readFileSync(file);
    assert(!saved.includes(image));
    const queue=()=>{
      const r=spawnSync(resolve("tools/alchemi-inbox"),["--handoff",current,"--json"],{cwd,encoding:"utf8"});
      assert.equal(r.status,2,r.stderr);
      return JSON.parse(r.stdout).repositories[0];
    };
    const setup=(approve=true)=>spawnSync(resolve("tools/alchemi-agent"),["--handoff",current,
      ...(approve?["--rust-report",report,"--rust-report-sha256",p.rust.sha256]:[])],{cwd,encoding:"utf8"});
    const observed=queue();
    assert.deepEqual(observed.imageIssue,issue);
    assert.equal(observed.tests.behavior,"passed");
    assert.equal(observed.integration.observedFiles,0);
    assert.equal(observed.rust.reason,"runnerUnavailable");
    assert.equal(observed.action.reason,"image-unlisted");
    assert.equal(setup(false).status,2);
    const connected=setup();
    assert.equal(connected.status,0,connected.stderr);
    assert.match(connected.stderr,/Image interruption/);
    assert(!connected.stdout.includes(image));
    const batch=join(f.dir,"updates",row.batch);
    const all=spawnSync(resolve("tools/alchemi-inbox"),["--queue","--heads",join(batch,"metadata/heads.json"),
      "--directory",batch,"--tests","--py-suites","--rust-suites","--json"],{encoding:"utf8"});
    assert.deepEqual(JSON.parse(all.stdout).repositories[0].imageIssue,issue);
    for (const edit of [r=>r.summarySha256=hash("other"),r=>r.issue.roles.push("comparison"),
      r=>r.issue.roles.push("rust"),r=>r.issue.status="PRIVATE",r=>r.version=2]) {
      const altered=JSON.parse(saved);
      edit(altered);
      writeFileSync(file,JSON.stringify(altered)+"\n");
      const legacy=queue();
      assert.equal(legacy.imageIssue,undefined);
      assert.deepEqual(legacy.rust,observed.rust);
      assert.deepEqual(legacy.integration,observed.integration);
      const fallback=setup();
      assert.equal(fallback.status,0,fallback.stderr);
      assert.doesNotMatch(fallback.stderr,/Image interruption|PRIVATE/);
    }
    writeFileSync(file,saved);
    writeFileSync(join(current,"integrations/store.json"),"{}\n");
    assert.equal(queue().imageIssue,undefined);
    assert.equal(setup().status,2);
  });

test("watch image recovery retries only the affected project and updates a connected agent",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t,["store","shop"]),[p]=f.projects;
    for (const id of [1,2]) f.commit(id,"audit-store");
    handoffCheckout(f,1,"store");
    const checkout=join(f.parent,"1"),current=f.review(1);
    const script=resolve("tools/autopilot-watch.mjs");
    const preflight=()=>spawnSync(process.execPath,[script,"--check-images",...f.args()],{encoding:"utf8"});
    const available=preflight();
    assert.equal(available.status,0,available.stderr);
    assert.equal(JSON.parse(available.stdout).projects[0].images[0].status,"listed");
    const approved=p.image;
    p.image="sha256:"+"f".repeat(64);
    assert.equal(JSON.parse(preflight().stdout).projects[0].images[0].status,"unlisted");
    p.image=approved;
    const sdk=createRequire(new URL("../packages/alchemi-mcp/package.json",import.meta.url));
    const {Client}=sdk("@modelcontextprotocol/sdk/client/index.js");
    const {StdioClientTransport}=sdk("@modelcontextprotocol/sdk/client/stdio.js");
    const client=new Client({name:"recovery-test",version:"1"});
    t.after(()=>client.close());
    const next=()=>client.callTool({name:"alchemi_next",arguments:{focus:"reviewed"}});
    const executions=[];
    // Simulate the missing image on the first attempt only. Keep the same
    // approved plan and use the real isolated runner on recovery.
    const result=await f.watch(3,{
      inventory:()=>new Set(f.events.length<2?[]:[approved]),
      analyze:input=>{
        if (input.runtime) {
          executions.push(input.repository);
          if (!f.events.length && input.repository==="sample/store") return {code:2};
        }
        return f.analyze(input);
      },
      sleep:async()=>{
        if (f.events.length!==1) return;
        const setup=()=>spawnSync(resolve("tools/alchemi-agent"),["--handoff",current],{cwd:checkout,encoding:"utf8"});
        const config=setup();
        assert.equal(config.status,0,config.stderr);
        assert.match(config.stderr,/unverified/);
        assert(!config.stdout.includes(approved));
        await client.connect(new StdioClientTransport({...JSON.parse(config.stdout).mcpServers.alchemi,
          cwd:checkout,env:{PATH:process.env.PATH},stderr:"pipe"}));
        assert(!(await client.listTools()).tools.some(tool=>tool.name.startsWith("alchemi_recheck")));
        const first=(await next()).structuredContent;
        assert.equal(first.actions[0].reason,"image-unlisted");
        assert.equal(first.contract,undefined);
        const queue=()=>spawnSync(resolve("tools/alchemi-inbox"),["--handoff",current,"--json"],{cwd:checkout,encoding:"utf8"});
        const row=JSON.parse(queue().stdout).repositories[0];
        assert.equal(row.action.reason,"image-unlisted");
        assert.deepEqual(row.imageIssue,{status:"unlisted",roles:["contract"]});
        assert(!JSON.stringify(row).includes(approved));
        const file=join(current,"metadata/summary.json"),saved=readFileSync(file);
        for (const issue of [{status:"PRIVATE",roles:["contract"]},{status:"unlisted",roles:["rust"]},
          {...row.imageIssue,command:"PRIVATE"},{...row.imageIssue,roles:["contract","contract"]}]) {
          const data=JSON.parse(saved);
          data.repositories[0].imageIssue=issue;
          writeFileSync(file,JSON.stringify(data));
          assert((await next()).isError);
          assert(!queue().stdout.includes("PRIVATE"));
          assert.equal(setup().status,2);
        }
        writeFileSync(file,saved);
        const stub=join(current,"store.json"),original=readFileSync(stub);
        for (const edit of [{head:row.head},{stage:"inventory"},{repository:"sample/other"},
          {generatedAt:"2000-01-01T00:00:00.000Z"},{note:"PRIVATE"}]) {
          const bytes=JSON.stringify({...JSON.parse(original),...edit})+"\n";
          const data=JSON.parse(saved);
          data.digests.tests=createHash("sha256").update(bytes).digest("hex");
          writeFileSync(file,JSON.stringify(data)+"\n");
          writeFileSync(stub,bytes);
          const rejected=setup();
          assert.equal(rejected.status,2);
          assert.equal(rejected.stdout,"");
        }
        writeFileSync(file,saved);
        writeFileSync(stub,original);
      }
    });
    assert.deepEqual(executions,["sample/store","sample/shop","sample/store"]);
    assert.deepEqual(f.events.map(e=>e.refreshed),[2,0,1]);
    assert.equal(result.projects[0].trigger,"image-recovery");
    assert.equal(result.projects[0].imageIssue,undefined);
    assert.equal(f.events[0].projects[1].imageIssue,undefined);
    assert.equal((await next()).structuredContent.contract,"failed");
    assert.equal(result.exitCode,1);
  });

test("watch image interruption keeps independent contract evidence and rejects unrelated gaps",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t),cwd=join(f.parent,"1");
    f.commit(1,"audit-store");
    handoffCheckout(f,1,"store");
    await f.watch(1);
    const current=f.review(1),file=join(current,"metadata/summary.json");
    const summary=json(file),[entry]=summary.repositories;
    assert.equal(entry.behavior,"failed");
    summary.exitCode=2;
    entry.selection={behavior:"unverified"};
    entry.challenge={status:"unverified"};
    const setup=()=>{
      writeFileSync(file,JSON.stringify(summary)+"\n");
      return spawnSync(resolve("tools/alchemi-agent"),["--handoff",current],{cwd,encoding:"utf8"});
    };
    assert.equal(setup().status,2);
    entry.imageIssue={status:"unavailable",roles:["selection"]};
    const partial=setup();
    assert.equal(partial.status,0,partial.stderr);
    assert.doesNotMatch(partial.stdout,/--test-report|--rust-report|socket/);
    entry.rust={behavior:"unverified"};
    assert.equal(setup().status,2);
    entry.imageIssue.roles.push("rust","comparison");
    entry.integration={behavior:"unverified"};
    entry.isolation={status:"unverified"};
    entry.imageIssue.roles.push("integration");
    const several=setup();
    assert.equal(several.status,0,several.stderr);
    entry.challenge.receiptSha256="f".repeat(64);
    assert.equal(setup().status,2);
    delete entry.challenge.receiptSha256;
    mkdirSync(join(current,"selected"),{recursive:true});
    writeFileSync(join(current,"selected/store.json"),"{}\n");
    assert.equal(setup().status,2);
  });

test("watch image inventory identifies an absent Docker image without disclosing its pin to the agent",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t),[p]=f.projects;
    f.commit(1,"audit-store");
    handoffCheckout(f,1,"store");
    p.image="sha256:"+createHash("sha256").update(f.parent).digest("hex");
    const result=await f.watch(1);
    const [row]=result.projects;
    assert.equal(result.exitCode,2);
    assert.deepEqual(row.imageIssue,{status:"unlisted",roles:["contract"]});
    assert.equal(row.reason,"review");
    const handoff=f.review(1);
    const meta=json(join(handoff,"metadata/summary.json"));
    assert.deepEqual(meta.repositories[0].imageIssue,row.imageIssue);
    assert(!JSON.stringify([result,meta,json(join(handoff,"store.json"))]).includes(p.image));
    const batch=join(f.dir,"updates",row.batch);
    const queue=spawnSync(resolve("tools/alchemi-inbox"),["--queue","--heads",join(batch,"metadata/heads.json"),
      "--directory",batch,"--tests","--json"],{encoding:"utf8"});
    assert.equal(queue.status,2,queue.stderr);
    assert.equal(JSON.parse(queue.stdout).repositories[0].action.reason,"image-unlisted");
  });

async function localCollector(t,respond=(_req,res)=>res.end("{}")) {
  const {createServer}=await import("node:http");
  const {once}=await import("node:events");
  const requests=[];
  const server=createServer(async(req,res)=>{
    const parts=[];
    for await (const data of req) parts.push(data);
    requests.push({url:req.url,headers:req.headers,method:req.method,
      body:JSON.parse(Buffer.concat(parts).toString())});
    res.setHeader("content-type","application/json");
    respond(req,res);
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  t.after(()=>{server.closeAllConnections();server.close();});
  const bodies=path=>requests.filter(r=>r.url==="/v1/"+path).map(r=>r.body);
  return {requests,stop:()=>new Promise(resolve=>server.close(resolve)),port:String(server.address().port),
    spans:()=>bodies("traces").map(b=>b.resourceSpans[0].scopeSpans[0].spans),
    metrics:()=>bodies("metrics").map(b=>Object.fromEntries(
      b.resourceMetrics[0].scopeMetrics[0].metrics.map(m=>[m.name,m.gauge.dataPoints.map(p=>p.asDouble)])))};
}

test("watch telemetry requires a local port, keeps service generation offline and defaults off",async t=>{
  const c=await localCollector(t),f=watchFixture(t);
  const flags=["--otlp-port",c.port];
  for (const bad of [["--otlp-port","0"],["--otlp-port","1023"],["--otlp-port","08080"],
      ["--otlp-port","65536"],["--otlp-port","localhost:4318"],[...flags,...flags]]) {
    await assert.rejects(f.watch(1,{request:assert.fail},[...bad,...f.args()]));
  }
  const render=mode=>spawnSync(process.execPath,["tools/autopilot-watch.mjs",mode,...flags,...f.args()],{encoding:"utf8"});
  assert.equal(render("--check-images").status,2);
  const unit=render("--systemd-unit");
  assert.equal(unit.status,0);
  assert(unit.stdout.includes(" --otlp-port "+c.port+" -- "));
  assert(!existsSync(f.dir));
  const result=await f.watch(1,{request:async()=>{throw Error("offline");}});
  assert(!Object.hasOwn(result,"otlp"));
  assert.equal(c.requests.length,0);
});

test("watch telemetry separates idle polls from withdrawals and contains no project identifiers",async t=>{
  const c=await localCollector(t),f=watchFixture(t,["private-one","private-two"]);
  const result=await f.watch(2,{request:async()=>{throw Error("private-error");}},
    ["--otlp-port",c.port,...f.args()]);
  assert.equal(result.exitCode,2);
  assert.deepEqual(result.otlp,{metrics:"accepted",traces:"accepted"});
  assert.deepEqual(json(join(f.dir,"status.json")),result);
  assert.equal(c.requests.length,4);
  for(const {headers,method,body} of c.requests) {
    assert.equal(method,"POST");
    assert.equal(headers.authorization,undefined);
    assert.equal(headers.host,"127.0.0.1:"+c.port);
    assert.equal(headers["content-type"],"application/json");
    const text=JSON.stringify(body);
    for(const secret of ["private-","sample",f.parent,result.planSha256,result.projects[0].batch,"head-unavailable"])
      assert(!text.includes(secret));
  }
  const [first,second]=c.metrics();
  assert.deepEqual(first["alchemi.watch.projects"],[0,0,2]);
  assert.deepEqual(first["alchemi.watch.project.exit_code"],[2,2]);
  assert.deepEqual(first["alchemi.watch.refreshed"],[2]);
  assert.deepEqual(second["alchemi.watch.refreshed"],[0]);
  assert.deepEqual(second["alchemi.watch.poll.failed"],[0]);
  assert.equal(result.projects[0].generatedAt,f.events[0].projects[0].generatedAt);
  const [a,b]=c.spans();
  assert.notEqual(a[0].traceId,b[0].traceId);
  for (const [root,...children] of [a,b]) {
    assert.match(root.traceId,/^[0-9a-f]{32}$/);
    assert.equal(root.attributes[0].value.stringValue,"incomplete");
    assert.equal(root.status.code,0);
    assert.deepEqual(children.map(s=>s.name),["prepare","discovery","delivery"].map(n=>"alchemi.watch."+n));
    for (const child of children) {
      assert.match(child.spanId,/^[0-9a-f]{16}$/);
      assert.equal(child.parentSpanId,root.spanId);
      assert.equal(child.traceId,root.traceId);
      assert(BigInt(child.startTimeUnixNano)>=BigInt(root.startTimeUnixNano));
      assert(BigInt(child.endTimeUnixNano)<=BigInt(root.endTimeUnixNano));
    }
  }
});

test("watch telemetry records poll failure without leaking errors or replaying old counts",async t=>{
  const c=await localCollector(t),f=watchFixture(t);
  await assert.rejects(f.watch(2,{request:async()=>{throw Error("offline");},
    sleep:()=>writeFileSync(f.plan,"PRIVATE_bad_plan")},["--otlp-port",c.port,...f.args()]),/plan/);
  const failed=json(join(f.dir,"status.json"));
  assert.equal(failed.state,"failed");
  assert.equal(failed.otlp.traces,"accepted");
  assert.deepEqual(c.metrics()[1]["alchemi.watch.poll.failed"],[1]);
  assert.equal(c.metrics()[1]["alchemi.watch.projects"],undefined);
  assert.equal(c.spans()[1][0].status.code,2);
  assert.equal(c.spans()[1][1].status.code,2);
  assert(!JSON.stringify(c.requests).includes("PRIVATE_"));
  assert(!existsSync(join(f.dir,".batch-lock")));
});

test("watch telemetry cannot redirect, delay indefinitely or change a review",async t=>{
  const c=await localCollector(t,(req,res)=>{
    if(req.url==="/v1/metrics") {
      res.writeHead(307,{Location:"http://127.0.0.1:"+c.port+"/unexpected"});
      res.end();
    } else res.end(JSON.stringify({partialSuccess:{rejectedSpans:"1",errorMessage:"PRIVATE_text"}}));
  });
  const f=watchFixture(t),offline=async()=>{throw Error("offline");};
  const result=await f.watch(1,{request:offline},["--otlp-port",c.port,...f.args()]);
  assert.deepEqual(result.otlp,{metrics:"unavailable",traces:"partial"});
  assert.equal(c.requests.length,2);
  assert.equal(result.exitCode,2);
  assert(!JSON.stringify(result).includes("PRIVATE_"));
  const stalled=await localCollector(t,(req,res)=>{if(req.url==="/v1/metrics")res.end("x".repeat(8193));});
  const retry=await f.watch(1,{request:offline},["--otlp-port",stalled.port,...f.args()]);
  assert.deepEqual(retry.otlp,{metrics:"unavailable",traces:"unavailable"});
  assert.equal(retry.exitCode,2);
  assert.equal(retry.state,"complete");
  assert(!existsSync(join(f.dir,".batch-lock")));
});

test("watch telemetry measures active review and retains a failed project's verdict when idle",
  {skip:process.env.ALCHEMI_ORG_RUNTIME!=="1"},async t=>{
    const f=watchFixture(t),c=await localCollector(t);
    f.commit(1,"audit-store");
    const result=await f.watch(2,{},["--otlp-port",c.port,...f.args()]);
    assert.equal(result.exitCode,1);
    assert.deepEqual(c.metrics().map(m=>m["alchemi.watch.projects"]),[[0,1,0],[0,1,0]]);
    assert.deepEqual(c.metrics().map(m=>m["alchemi.watch.refreshed"]),[[1],[0]]);
    assert.deepEqual(c.spans().map(spans=>spans.some(s=>s.name==="alchemi.watch.review")),[true,false]);
    assert(!JSON.stringify(c.requests).includes(result.projects[0].head));
  });

test("watch telemetry counts mixed results and ages retained deliveries by plan position",async t=>{
  const {startPoll}=await import("./watch-otel.mjs");
  const c=await localCollector(t);
  const poll=startPoll(Number(c.port));
  const finishedAt="2026-01-02T03:04:05.000Z";
  const result={finishedAt,exitCode:2,refreshed:1,projects:[
    {exitCode:0,generatedAt:"2026-01-02T03:00:00.000Z"},
    {exitCode:1,generatedAt:finishedAt},
    {exitCode:2,generatedAt:"2026-01-02T03:04:06.000Z",imageIssue:{reason:"PRIVATE_image"}},
  ]};
  assert.deepEqual(await poll.finish(result),{metrics:"accepted",traces:"accepted"});
  assert(!JSON.stringify(c.requests).includes("PRIVATE_"));
  const [values]=c.metrics();
  assert.deepEqual(values["alchemi.watch.projects"],[1,1,1]);
  assert.deepEqual(values["alchemi.watch.project.exit_code"],[0,1,2]);
  assert.deepEqual(values["alchemi.watch.project.image_issue"],[0,0,1]);
  assert.deepEqual(values["alchemi.watch.project.delivery.age"],[245,0,0]);
  const resource=c.requests.find(r=>r.url==="/v1/traces").body.resourceSpans[0].resource;
  const [batch]=c.requests.find(r=>r.url==="/v1/metrics").body.resourceMetrics;
  assert.deepEqual(resource,batch.resource);
  assert.match(resource.attributes.find(a=>a.key==="service.instance.id").value.stringValue,/^[0-9a-f-]{36}$/);
  const series=batch.scopeMetrics[0].metrics.find(m=>m.name==="alchemi.watch.project.exit_code");
  assert.deepEqual(series.gauge.dataPoints.map(p=>p.attributes[0].value.stringValue),["1","2","3"]);
});

test("watch telemetry rejects malformed acknowledgments and tolerates a stopped collector",async t=>{
  const {startPoll}=await import("./watch-otel.mjs");
  const c=await localCollector(t,(req,res)=>{
    if (req.url==="/v1/metrics") res.removeHeader("content-type");
    res.end(JSON.stringify({partialSuccess:{rejectedSpans:null}}));
  });
  const expected={metrics:"unavailable",traces:"unavailable"};
  assert.deepEqual(await startPoll(Number(c.port)).finish(),expected);
  await c.stop();
  assert.deepEqual(await startPoll(Number(c.port)).finish(),expected);
});

test("cron checker identifies repeat work without emitting arbitrary findings or promoting a stale head",async t=>{
  const {check,proposals}=await import("./alchemi-checker.mjs");
  const f=setup(t,[repo,metadata(2,"empty")]);
  f.commit(1);
  f.change(1,"index.test.js","test.only('PRIVATE_CASE',()=>{});");
  const args=["--org","sample","--output",f.output];
  const result=await check(args,env,f.request,f.analyze);
  assert.equal(result.code,2);
  const queue=json(join(f.output,"queue.json"));
  assert.equal(queue.repositories.length,2);
  const row=queue.repositories.find(r=>r.id===1);
  assert.equal(row.head,f.commits.get(1));
  assert.equal(row.candidates.length,1);
  assert.equal(row.candidates[0].rule,"alchemi.quality.focused-test");
  assert.equal(row.candidates[0].file,"index.test.js");
  assert.equal(row.candidates[0].line,1);
  assert(!JSON.stringify(queue).includes("PRIVATE_"));
  assert.equal(queue.repositories.find(r=>r.id===2).candidates.length,0);
  assert(!result.text.includes("store"));
  const source=json(join(f.output,"repo-1/review.json"));
  const finding=source.findings.find(i=>i.rule==="alchemi.quality.focused-test");
  const repeat=[{...finding,line:5},{...finding,file:"fixtures/seed.js"},
    {...finding,rule:"alchemi.security.credential-literal"},{...finding,file:"../bad"},
    {...finding,rule:"unknown"},{...finding,file:"vendor/tool.js"}];
  const moved=proposals(row,{...source,findings:repeat});
  assert.equal(moved.length,1);
  assert.equal(moved[0].key,row.candidates[0].key);
  assert.notEqual(proposals({...row,id:7},source)[0].key,moved[0].key);
  assert.throws(()=>proposals(row,{...source,headCommit:"a".repeat(40)}));
  assert.throws(()=>proposals(row,{...source,behavior:"passed"}));
  assert.deepEqual(proposals({...row,verdict:"incomplete"},source),[]);
  await assert.rejects(check(args,env,f.request,f.analyze));
});

test("organization triage reads a real checker bundle without exposing diagnostics",async t=>{
  const {check}=await import("./alchemi-checker.mjs");
  const {runTriage}=await import("./triage.mjs");
  const f=setup(t);
  f.commit(1);
  f.change(1,"index.test.js","test.only('PRIVATE_CASE',()=>{});");
  await check(["--org","sample","--output",f.output],env,f.request,f.analyze);
  const output=f.output+"-triage";
  const args=["--run",f.output,"--output",output];
  const result=runTriage(args);
  assert.equal(result.code,1);
  const report=json(join(output,"triage.json"));
  assert.equal(report.projects[0].head,f.commits.get(1));
  assert.equal(report.totals.blockers,1);
  assert.equal(report.behavior,"unverified");
  assert.doesNotMatch(result.text,/store|index.test/);
  const html=readFileSync(join(output,"index.html"),"utf8");
  assert.match(html,/default-src 'none'/);
  assert.doesNotMatch(html,/PRIVATE_CASE|fixture-only/);
  assert.equal(statSync(join(output,"index.html")).mode&0o077,0);
  assert.throws(()=>runTriage(args));
  const queue=json(join(f.output,"queue.json"));
  const old=f.output+"-prior";
  cpSync(f.output,old,{recursive:true});
  writeFileSync(join(old,"queue.json"),JSON.stringify({...queue,generatedAt:"2020-01-01T00:00:00.000Z"}));
  assert.equal(runTriage(["--run",f.output,"--previous",old,"--fail-on","new-blocker",
    "--output",output+"-compared"]).code,0);
  const expect=f.output+"-scope.json";
  const scope={version:1,org:"sample",maxAgeHours:24,repositories:[{id:9999,name:"private-missing"}]};
  writeFileSync(expect,JSON.stringify(scope));
  const scoped=runTriage(["--run",f.output,"--expect",expect,"--output",output+"-scoped"]);
  assert.equal(scoped.code,2);
  assert.doesNotMatch(scoped.text,/private-missing|store|index.test/);
  const actual=json(join(output+"-scoped","triage.json"));
  assert.equal(actual.totals.matched,1);
  assert.equal(actual.totals.gaps,1);
  assert.deepEqual(actual.missing,scope.repositories);
  assert.deepEqual(actual.projects,report.projects);
  writeFileSync(expect,JSON.stringify({...scope,org:"other"}));
  assert.throws(()=>runTriage(["--run",f.output,"--expect",expect,"--output",output+"-invalid"]));
  assert(!existsSync(output+"-invalid"));
  queue.repositories[0].head="f".repeat(40);
  writeFileSync(join(f.output,"queue.json"),JSON.stringify(queue));
  assert.throws(()=>runTriage([...args.slice(0,3),output+"-bad"]));
  assert(!existsSync(output+"-bad"));
});

test("organization triage compares multiplicities and never treats gaps as fixes",async()=>{
  const {triage}=await import("./triage.mjs");
  const head="a".repeat(40);
  const flag={rule:"alchemi.security.dynamic-html",file:"src/view.js",line:4,priority:"review",
    title:"PRIVATE_TITLE",action:"</script><script>PRIVATE_PAYLOAD</script>"};
  function project(findings,id=1,name="site") {
    const verdict=findings.some(f=>f.priority==="blocker")?"blocked":findings.length?"review":"no-new-findings";
    return {name,id,head,verdict,report:{version:1,headCommit:head,baseCommit:head,verdict,
      behavior:"unverified",findings,unparsed:[]}};
  }
  const run=(...repositories)=>({org:"sample",generatedAt:"2026-01-02T00:00:00.000Z",repositories});
  const old={...run(project([flag])),generatedAt:"2026-01-01T00:00:00.000Z"};
  const moved={...flag,line:12};
  const shifted=run(project([moved],1,"renamed"));
  assert.equal(triage(shifted,old,"new-security").exitCode,0);
  assert.equal(triage(shifted,old,"security").exitCode,1);
  const more=triage(run(project([moved,moved])),old,"new-security");
  assert.equal(more.exitCode,1);
  assert.equal(more.totals.added,1);
  assert.equal(more.totals.matched,1);
  assert.deepEqual(more.projects[0].groups[0].lines,[12,12]);
  assert.doesNotMatch(JSON.stringify(more),/PRIVATE|script>/);
  const removed=triage(run(project([])),old,"new-any");
  assert.equal(removed.totals.decreased,1);
  assert.equal(removed.projects[0].absent[0].count,1);
  const replacement=triage(run(project([],2)),old,"new-any");
  assert.equal(replacement.exitCode,2);
  assert.equal(replacement.missing[0].id,1);
  assert.equal(replacement.totals.decreased,0);
  const gap={name:"site",id:1,verdict:"incomplete"};
  const lost=triage(run(gap),old);
  assert.equal(lost.exitCode,2);
  assert.equal(lost.totals.decreased,0);
  assert.equal(lost.projects[0].findings,null);
  assert.equal(triage(shifted,{...old,repositories:[gap]},"new-security").exitCode,2);
  const partial=project([flag]);
  partial.report.unparsed=["a"];
  assert.throws(()=>triage(run(partial)));
  partial.report.verdict=partial.verdict="incomplete";
  assert.equal(triage(run(partial),old,"security").exitCode,2);
  assert.equal(triage(run(project([{...flag,file:"../bad"}])),old,"new-any").exitCode,2);
  const blocker=project([{...flag,priority:"blocker"}]);
  assert.equal(triage(run(blocker),old,"new-blocker").exitCode,1);
  assert.throws(()=>triage(shifted,old,"unknown"));
  assert.throws(()=>triage(shifted,undefined,"new-blocker"));
  assert.throws(()=>triage(run(project([]),project([],1,"duplicate"))));
  assert.throws(()=>triage(shifted,{...old,org:"other"}));
  assert.throws(()=>triage(old,shifted));
  for (const patch of [{behavior:"passed"},{baseCommit:"b".repeat(40)},{verdict:"blocked"},{comparison:{}}]) {
    const bad=project([flag]);
    Object.assign(bad.report,patch);
    assert.throws(()=>triage(run(bad)));
  }
});

test("organization triage catches required repositories absent from both runs",async()=>{
  const {triage}=await import("./triage.mjs");
  const head="a".repeat(40),verdict="no-new-findings";
  const project={name:"renamed",id:1,head,verdict,report:{version:1,headCommit:head,baseCommit:head,
    verdict,behavior:"unverified",findings:[],unparsed:[]}};
  const current={org:"sample",generatedAt:new Date().toISOString(),repositories:[project]};
  const old={...current,generatedAt:"2020-01-01T00:00:00.000Z"};
  const first={id:1,name:"original"},second={id:2,name:"renamed"};
  const expected={version:1,org:"SAMPLE",maxAgeHours:24,repositories:[first,second]};
  const legacy=triage(current,old,"new-any");
  assert.equal(legacy.exitCode,0);
  assert.ok(!("coverage" in legacy));
  const report=triage(current,old,"new-any",expected);
  assert.equal(report.exitCode,2);
  assert.equal(report.totals.gaps,1);
  assert.deepEqual(report.missing,[second]);
  assert.deepEqual(report.coverage.requiredIds,[1,2]);
  assert.equal(report.coverage.complete,1);
  assert.equal(report.coverage.freshness,"fresh");
  assert.equal(triage(current,undefined,"any",expected).exitCode,2);
  const enough={...expected,repositories:[first]};
  assert.equal(triage(current,undefined,"any",enough).exitCode,0);
  const pinned=revision=>({...enough,repositories:[{...first,head:revision}]});
  assert.equal(triage(current,undefined,"any",pinned(head)).exitCode,0);
  const expectedHead="b".repeat(40);
  const moved=triage(current,old,"new-any",pinned(expectedHead));
  assert.equal(moved.exitCode,2);
  assert.equal(moved.totals.gaps,1);
  assert.equal(moved.coverage.complete,0);
  assert.deepEqual(moved.coverage.headMismatches,[{id:1,expectedHead}]);
  assert.deepEqual(moved.projects,legacy.projects);
  const prior={...old,repositories:[{...project,id:2,name:"old-name"}]};
  assert.equal(triage(current,prior,"any",expected).totals.gaps,1);
  const partial={...current,repositories:[{name:"renamed",id:1,verdict:"incomplete"}]};
  const gap=triage(partial,undefined,"any",enough);
  assert.equal(gap.coverage.complete,0);
  assert.equal(gap.totals.gaps,1);
  assert.deepEqual(gap.missing,[]);
  for (const [run,status] of [[old,"stale"],[{...current,generatedAt:"2099-01-01T00:00:00.000Z"},"future"]]) {
    const bad=triage(run,undefined,"any",enough);
    assert.equal(bad.exitCode,2);
    assert.equal(bad.totals.gaps,1);
    assert.equal(bad.coverage.freshness,status);
    assert.equal(bad.behavior,"unverified");
  }
  for (const invalid of [null,{version:2},{org:"another"},{maxAgeHours:0},{maxAgeHours:1.5},
    {repositories:[]},{repositories:[first,first]},{repositories:[first,{...second,name:"ORIGINAL"}]},
    {repositories:[{id:0,name:"bad"}]},{repositories:[{id:2,name:"../bad"}]},
    pinned("0".repeat(40)),pinned("bad"),{repositories:[{...first,extra:true}]},{repositories:Array.from({length:51},(_,i)=>({id:i+1,name:"r"+i}))}]) {
    assert.throws(()=>triage(current,undefined,"any",invalid && {...expected,...invalid}));
  }
});

async function appFixture(t) {
  const {generateKeyPairSync,verify}=await import("node:crypto");
  const {appReview}=await import("./github-app.mjs");
  const f=pullFixture(t);
  const {publicKey,privateKey}=generateKeyPairSync("rsa",{modulusLength:2048});
  const key=f.output+".pem",scope=f.output+".json";
  writeFileSync(key,privateKey.export({type:"pkcs8",format:"pem"}),{mode:0o600});
  const args=["--owner","sample","--app-id","88","--installation","99","--key-file",key];
  const scanArgs=["--scope",scope,"--output",f.output];
  const installation={id:99,app_id:88,account:{login:"Sample",id:12,type:"Organization"},suspended_at:null};
  const calls=[];
  let grants,reads=0;
  const request=async(url,options)=>{
    const u=new URL(url);
    assert.equal(u.origin,"https://api.github.com");
    assert.equal(options.redirect,"error");
    const route=options.method+" "+u.pathname;
    calls.push(route);
    const auth=options.headers.Authorization;
    if (u.pathname.startsWith("/app/")) {
      const [header,data,sig]=auth.slice(7).split(".");
      assert.ok(verify("RSA-SHA256",Buffer.from(header+"."+data),publicKey,Buffer.from(sig,"base64url")));
      const claims=JSON.parse(Buffer.from(data,"base64url"));
      assert.equal(claims.iss,88);
      assert.equal(claims.exp-claims.iat,600);
      assert.ok(claims.iat<Date.now()/1000 && claims.exp>Date.now()/1000);
      if (route==="GET /app/installations/99") return Response.json(installation);
      assert.equal(route,"POST /app/installations/99/access_tokens");
      grants=JSON.parse(options.body);
      const token={permissions:grants.permissions,expires_at:new Date(Date.now()+3500000).toISOString(),
        token:"fixture-only",...f.token};
      return Response.json(token,{status:201});
    }
    assert.equal(auth,"Bearer fixture-only");
    if (route==="DELETE /installation/token") return new Response(null,{status:f.revoke??204});
    if (route==="GET /installation/repositories") {
      const rows=f.rows?.(++reads)??[{...repo,owner:installation.account}];
      return Response.json({total_count:f.total??rows.length,repositories:rows});
    }
    if (f.closed && route==="GET /repos/sample/store/pulls") return Response.json([]);
    return f.request(url,options);
  };
  function run(flags=scanArgs,send=request) {
    return appReview([...args,...flags],{PATH:env.PATH},send,f.analyze);
  }
  function approve() {
    writeFileSync(scope,JSON.stringify({version:1,org:"sample",maxAgeHours:26,repositories:[{id:1,name:"store"}]}));
  }
  return Object.assign(f,{key,scope,scanArgs,installation,calls,run,approve,grants:()=>grants});
}

test("GitHub App discovers metadata and reviews a scoped installation plus a real PR privately",async t=>{
  const f=await appFixture(t);
  assert.equal((await f.run(["--init",f.scope])).code,0);
  assert.deepEqual(f.grants(),{permissions:{metadata:"read"}});
  assert.equal(statSync(f.scope).mode&0o077,0);
  assert.deepEqual(json(f.scope).repositories,[{id:1,name:"store"}]);
  const result=await f.run([...f.scanArgs,"--pull-repo","store"]);
  assert.deepEqual(f.grants(),{repository_ids:[1],permissions:{metadata:"read",contents:"read",pull_requests:"read"}});
  assert.equal(result.code,1);
  assert.equal(f.calls.filter(c=>c==="DELETE /installation/token").length,2);
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  const report=json(join(f.output,"result.json"));
  assert.equal(report.exitCode,1);
  assert.equal(report.behavior,"unverified");
  assert.equal(report.pulls.exitCode,1);
  const brief=json(join(f.output,"review/pulls/inbox/store/pr-4.json"));
  assert.equal(brief.head,f.head);
  assert.equal(brief.base,f.base);
  assert.equal(brief.tasks[0].rule,"alchemi.quality.debugger");
  assert.equal(brief.verifiedPatch,false);
  const dashboard=json(join(f.output,"inbox/triage.json"));
  assert.equal(dashboard.coverage.complete,1);
  assert.equal(dashboard.projects[0].head,f.target);
  for (const path of ["result.json","inbox/index.html","review/queue.json","review/summary.json","review/pulls.md"]) {
    assert.equal(statSync(join(f.output,path)).mode&0o077,0);
    assert.doesNotMatch(readFileSync(join(f.output,path),"utf8"),/fixture-only|PRIVATE|Bearer /);
  }
  assert.doesNotMatch(result.text,/store|PRIVATE|fixture-only/);
});

test("GitHub App limits personal installations to approved content and preserves a missing head gap",async t=>{
  const f=await appFixture(t);
  f.installation.account.type="User";
  f.approve();
  const scope=json(f.scope);
  scope.repositories[0].head=f.head;
  writeFileSync(f.scope,JSON.stringify(scope));
  const result=await f.run();
  assert.equal(result.code,2);
  assert.deepEqual(f.grants(),{repository_ids:[1],permissions:{metadata:"read",contents:"read"}});
  assert.ok(!f.calls.some(c=>c.includes("/pulls") || c.includes("/user/repos") || c.includes("/orgs/")));
  const outcome=json(join(f.output,"result.json"));
  assert.deepEqual(outcome.coverage.headMismatches,[{id:1,expectedHead:f.head}]);
  assert.equal(outcome.pulls,undefined);
  assert.equal(outcome.behavior,"unverified");
  assert.equal(statSync(f.output).mode&0o077,0);
  await assert.rejects(f.run());
  assert.deepEqual(json(join(f.output,"result.json")),outcome);
});

test("GitHub App rejects invalid scope, shared key files and unsafe arguments before authentication",async t=>{
  const f=await appFixture(t);
  f.approve();
  for (const extra of [["--publish"],["--installation","98"],["--app-id","-1"],["--key-file",f.scope],
    ["--init",f.output+".draft"],["--pull-repo","../other"],["--docker-socket","/tmp/docker.sock"]]) {
    await assert.rejects(f.run([...f.scanArgs,...extra]));
  }
  chmodSync(f.key,0o644);
  await assert.rejects(f.run());
  chmodSync(f.key,0o600);
  const scope=json(f.scope);
  for (const bad of [{org:"other"},{repositories:[]},{repositories:[...scope.repositories,...scope.repositories]},
    {repositories:[{id:1,name:"../bad"}]},{maxAgeHours:0}]) {
    writeFileSync(f.scope,JSON.stringify({...scope,...bad}));
    await assert.rejects(f.run());
  }
  assert.deepEqual(f.calls,[]);
  assert.ok(!existsSync(f.output));
  const failure=spawnSync(process.execPath,["tools/github-app.mjs","--key-file",f.key,"--unexpected","PRIVATE"],
    {encoding:"utf8",env:{PATH:env.PATH}});
  assert.equal(failure.status,2);
  assert.equal(failure.stdout,"");
  assert.doesNotMatch(failure.stderr,/PRIVATE|org-test-|\.pem/);
});

test("GitHub App refuses suspended, unrelated and mismatched installations before minting",async t=>{
  const f=await appFixture(t);
  f.approve();
  const valid={...f.installation};
  for (const bad of [{id:1},{app_id:87},{suspended_at:new Date().toISOString()},
    {account:{...valid.account,login:"unrelated"}},{account:{...valid.account,type:"Enterprise"}}]) {
    Object.assign(f.installation,valid,bad);
    await assert.rejects(f.run());
    assert.ok(!existsSync(f.output));
  }
  assert.ok(f.calls.every(c=>c==="GET /app/installations/99"));
});

test("GitHub App revokes overprivileged and expired grants without delivering evidence",async t=>{
  const f=await appFixture(t);
  f.approve();
  for (const token of [{permissions:{metadata:"read",contents:"write"}},
    {permissions:{metadata:"read",contents:"read",issues:"read"}},
    {permissions:{metadata:"read"}},{expires_at:"invalid"},{expires_at:"2001-01-01T00:00:00Z"}]) {
    f.token=token;
    await assert.rejects(f.run());
    assert.equal(f.calls.at(-1),"DELETE /installation/token");
    assert.ok(!existsSync(f.output));
  }
  assert.equal(f.calls.filter(c=>c==="DELETE /installation/token").length,5);
  assert.ok(!f.calls.some(c=>c==="GET /installation/repositories"));
});

test("GitHub App fails closed on partial, substituted or drifting repository selections and failed revocation",async t=>{
  const f=await appFixture(t);
  f.approve();
  const row={...repo,owner:f.installation.account};
  for (const batch of [[],[row,row],[{...row,id:2}],[{...row,owner:{...row.owner,id:3}}],
    [{...row,full_name:"other/store"}],[row,{...row,id:2,name:"second",full_name:"sample/second"}]]) {
    f.rows=()=>batch;
    await assert.rejects(f.run());
    assert.ok(!existsSync(f.output));
    assert.equal(f.calls.at(-1),"DELETE /installation/token");
  }
  f.total=2;
  f.rows=()=>[row];
  await assert.rejects(f.run());
  f.total=1;
  assert.ok(!f.calls.some(c=>c.includes("/commits")));
  let count=0;
  f.rows=()=>[{...row,private:++count===1}];
  await assert.rejects(f.run());
  assert.equal(count,2);
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert.ok(!existsSync(f.output));
  f.rows=()=>[row];
  f.revoke=500;
  await assert.rejects(f.run());
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert.ok(!existsSync(f.output));
});

test("GitHub App keeps unavailable PRs separate from the default inventory",async t=>{
  const f=await appFixture(t);
  f.approve();
  f.pull.base.repo={...repo,id:2};
  const result=await f.run([...f.scanArgs,"--pull-repo","store"]);
  const run=json(join(f.output,"result.json"));
  assert.equal(result.code,2);
  assert.equal(run.pulls.exitCode,2);
  assert.equal(run.pulls.projects[0].error,"discovery");
  assert.equal(run.coverage.complete,1);
  assert.ok(!existsSync(join(f.output,"review/pulls/inbox/store/pr-4.json")));
});

test("GitHub App setup links request a private read-only registration without any network operation",async()=>{
  const {appReview}=await import("./github-app.mjs");
  const noNetwork=()=>assert.fail("Unexpected network access");
  for (const org of [undefined,"test-team"]) {
    const result=await appReview(["--setup-url",...org?["--org",org]:[]],{},noNetwork);
    const url=new URL(result.text);
    assert.equal(url.origin,"https://github.com");
    assert.equal(url.pathname,(org?"/organizations/test-team":"")+"/settings/apps/new");
    assert.deepEqual(Object.fromEntries(url.searchParams),{url:"https://alchemi.sh",public:"false",
      webhook_active:"false",contents:"read",pull_requests:"read"});
  }
  await assert.rejects(appReview(["--setup-url","--org","other?public=true"],{},noNetwork));
});

test("GitHub App discards a default branch review when the repository moves",async t=>{
  const f=await appFixture(t);
  f.approve();
  const run=f.analyze;
  f.analyze=async input=>{
    const result=await run(input);
    f.commits.set(1,f.base);
    return result;
  };
  await assert.rejects(f.run());
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert.ok(!existsSync(f.output));
});

test("GitHub App never follows a PR name onto a different approved repository",async t=>{
  const f=await appFixture(t);
  f.approve();
  const scope=json(f.scope);
  scope.repositories=[{name:"store",id:2},{name:"other",id:1}];
  writeFileSync(f.scope,JSON.stringify(scope));
  f.rows=()=>[repo,metadata(2,"other")].map(r=>({...r,owner:f.installation.account}));
  await assert.rejects(f.run([...f.scanArgs,"--pull-repo","store"]));
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert.ok(!f.calls.some(c=>c.includes("/commits") || c.includes("/pulls")));
});

test("GitHub App can report a clean default inventory without pull access",async t=>{
  const f=await appFixture(t);
  f.approve();
  f.commits.set(1,f.base);
  const result=await f.run();
  assert.equal(result.code,0);
  assert.equal(json(join(f.output,"result.json")).exitCode,0);
  assert.equal(json(join(f.output,"review/summary.json")).repositories[0].head,f.base);
  assert.equal(f.grants().permissions.pull_requests,undefined);
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
});

test("GitHub App keeps approved scope intact and rejects out-of-scope pulls before authentication",async t=>{
  const f=await appFixture(t);
  f.approve();
  const original=json(f.scope);
  await assert.rejects(f.run(["--init",f.scope]));
  assert.deepEqual(json(f.scope),original);
  await assert.rejects(f.run([...f.scanArgs,"--pull-repo","other"]));
  assert.deepEqual(f.calls,[]);
  assert.ok(!existsSync(f.output));
});

test("GitHub App rotates private repository inboxes after revocation and withdraws closed PRs",async t=>{
  const f=await appFixture(t);
  f.approve();
  const folder=join(f.parent,"delivery"),current=join(folder,"1/current");
  const args=["--agent-directory",folder,"--pull-repo","store"];
  const scan=run=>f.run(["--scope",f.scope,"--output",join(f.parent,run),...args]);
  const cwd=join(f.parent,"1");
  execFileSync("git",["remote","add","origin","https://github.com/sample/store"],{cwd});
  rmSync(join(cwd,"uncommitted.js"));
  const inbox=(...flags)=>spawnSync(resolve("tools/alchemi-inbox"),["--directory",current,"--json",...flags],
    {cwd,encoding:"utf8"});
  const result=await scan("first");
  assert.equal(result.code,1);
  const old=realpathSync(current);
  assert.match(readlinkSync(current),/^review-[a-f0-9-]+$/);
  const branch="agents/store.json",pr="pulls/inbox/store/pr-4.json";
  for (const file of [branch,pr]) {
    const delivered=join(current,file),source=join(f.parent,"first/review",file);
    assert.deepEqual(readFileSync(delivered),readFileSync(source));
    assert.equal(statSync(delivered).mode&0o077,0);
    assert.notEqual(statSync(delivered).ino,statSync(source).ino);
  }
  assert.equal(inbox().status,0);
  assert.equal(json(join(current,pr)).pull.id,123);
  if (process.env.ALCHEMI_ORG_RUNTIME==="1") {
    const config=execFileSync(resolve("tools/alchemi-agent"),
      ["--autopilot","--directory",current],{cwd,encoding:"utf8"});
    assert(JSON.parse(config).mcpServers.alchemi.args.includes(join(current,branch)));
    assert.doesNotMatch(config,/fixture-only|\.pem|--handoff|--docker-socket/);
  }
  for (const file of ["summary.json","queue.json","agents/store.md","pulls/repo-1","inbox","repo-1"]) {
    assert(!existsSync(join(current,file)));
  }
  f.revoke=500;
  await assert.rejects(scan("failed"));
  assert.equal(realpathSync(current),old);
  assert(!existsSync(join(f.parent,"failed")));
  f.revoke=204;
  f.closed=true;
  await scan("next");
  assert.notEqual(realpathSync(current),old);
  assert(!existsSync(join(current,pr)));
  assert(existsSync(join(old,pr)));
  assert.equal(inbox("--pr","4").status,1);
  assert.equal(inbox().status,0);
});

test("GitHub App keeps agent briefs separate across repositories, partial results and pin changes",async t=>{
  const f=await appFixture(t);
  f.approve();
  const folder=join(f.parent,"delivery"),first=join(folder,"1/current"),second=join(folder,"2/current");
  const expected=json(f.scope);
  expected.repositories.push({id:2,name:"second"});
  writeFileSync(f.scope,JSON.stringify(expected));
  f.rows=()=>[repo,metadata(2,"second")].map(r=>({...r,owner:f.installation.account}));
  const scan=run=>f.run(["--scope",f.scope,"--output",join(f.parent,run),"--agent-directory",folder,"--pull-repo","store"]);
  assert.equal((await scan("one")).code,2);
  assert.equal(json(join(first,"agents/store.json")).head,f.target);
  assert(!existsSync(join(first,"agents/second.json")));
  assert(!existsSync(join(second,"agents/store.json")));
  assert(!existsSync(join(second,"agents/second.json")));
  assert(!existsSync(join(second,"pulls")));
  expected.repositories[0].head=f.base;
  writeFileSync(f.scope,JSON.stringify(expected));
  assert.equal((await scan("mismatch")).code,2);
  assert(!existsSync(join(first,"agents/store.json")));
  assert.equal(json(join(first,"pulls/inbox/store/pr-4.json")).head,f.head);
  delete expected.repositories[0].head;
  writeFileSync(f.scope,JSON.stringify(expected));
  f.pull.base.repo={...repo,id:2};
  assert.equal((await scan("bad-pull")).code,2);
  assert(!existsSync(join(first,"pulls")));
  assert.equal(json(join(first,"agents/store.json")).head,f.target);
});

test("GitHub App binds the delivery directory and refuses overlapping writers before requesting a token",async t=>{
  const f=await appFixture(t);
  f.approve();
  const folder=join(f.parent,"delivery"),flags=["--agent-directory",folder];
  for (const path of ["relative",f.output,join(f.output,"inside"),join(f.parent,"1/agents")]) {
    await assert.rejects(f.run([...f.scanArgs,"--agent-directory",path]));
  }
  await assert.rejects(f.run(["--init",join(f.parent,"draft"),...flags]));
  assert.deepEqual(f.calls,[]);
  await f.run([...f.scanArgs,...flags]);
  const prior=realpathSync(join(folder,"1/current")),count=f.calls.length;
  const again=()=>f.run(["--scope",f.scope,"--output",join(f.parent,"later"),...flags]);
  mkdirSync(join(folder,".delivery-lock"));
  await assert.rejects(again());
  rmSync(join(folder,".delivery-lock"),{recursive:true});
  const scope=json(f.scope);
  scope.repositories[0].id=2;
  writeFileSync(f.scope,JSON.stringify(scope));
  await assert.rejects(again());
  assert.equal(f.calls.length,count);
  assert.equal(realpathSync(join(folder,"1/current")),prior);
});

test("GitHub App does not publish an approval edited during a scan",async t=>{
  const f=await appFixture(t);
  f.approve();
  const folder=join(f.parent,"delivery");
  const analyze=f.analyze;
  f.analyze=async input=>{
    const report=await analyze(input);
    const changed=json(f.scope);
    changed.repositories[0].head=f.base;
    writeFileSync(f.scope,JSON.stringify(changed));
    return report;
  };
  await assert.rejects(f.run([...f.scanArgs,"--agent-directory",folder]));
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert(!existsSync(join(folder,"1/current")));
  assert(!existsSync(f.output));
});

test("GitHub App refuses renamed agent destinations even without PR discovery",async t=>{
  const f=await appFixture(t);
  f.approve();
  const scope=json(f.scope),folder=join(f.parent,"delivery");
  scope.repositories[0].name="old-store";
  writeFileSync(f.scope,JSON.stringify(scope));
  await assert.rejects(f.run([...f.scanArgs,"--agent-directory",folder]));
  assert.equal(f.calls.at(-1),"DELETE /installation/token");
  assert(!existsSync(join(folder,"1/current")));
});
