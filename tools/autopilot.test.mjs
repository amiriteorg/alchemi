import test from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, rmSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {brief,markdown} from "./agent-brief.mjs";
import {cycle,settings} from "./autopilot.mjs";

const flags=["--org","sample"];
const opts=settings(flags);
function temp(t) {
  const root=mkdtempSync(join(tmpdir(),"autopilot-test-"));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  return root;
}

function simulate(code,expected) {
  return async(args,env)=>{
    assert.deepEqual(Object.keys(env),["PATH"]);
    assert.deepEqual(args.slice(0,3),[...flags,"--all"]);
    if (expected) assert.equal(args[args.indexOf("--since")+1],expected);
    else assert(!args.includes("--since"));
    const output=args[args.indexOf("--output")+1];
    mkdirSync(output);
    writeFileSync(join(output,"summary.json"),JSON.stringify({version:1,org:"sample",selection:"all-visible",exitCode:code,
      repositories:[{id:1,name:"one",head:"a".repeat(40),verdict:["no-new-findings","blocked","incomplete"][code]}]}));
    return {code};
  };
}

test("failed runs never replace the last usable comparison baseline",async t=>{
  const root=temp(t);
  const first=await cycle(root,opts,simulate(1));
  assert.equal(first.state,"attention");
  const prior=join(root,first.report,"pins.json");
  const next=await cycle(root,opts,simulate(2,prior));
  assert.equal(next.state,"incomplete");
  assert.equal(readlinkSync(join(root,"latest")),next.report);
  assert.equal(readlinkSync(join(root,"baseline")),first.report);
  const failure=await cycle(root,opts,async()=>{throw Error("private diagnostic")});
  assert.equal(failure.state,"failed");
  assert(!readFileSync(join(root,"status.json"),"utf8").includes("private diagnostic"));
  assert.equal(readlinkSync(join(root,"latest")),next.report);
  const fixed=await cycle(root,opts,simulate(0,prior));
  assert.equal(fixed.state,"clean");
  assert.equal(readlinkSync(join(root,"baseline")),fixed.report);
});

test("incomplete projects keep their own pins without freezing the rest of the owner",async t=>{
  const root=temp(t);
  const row=(name,id,sha,verdict="review")=>({name,id,head:sha.repeat(40),verdict});
  const scan=rows=>async args=>{
    const output=args[args.indexOf("--output")+1];
    mkdirSync(output);
    writeFileSync(join(output,"summary.json"),JSON.stringify({version:1,org:"sample",
      selection:"all-visible",exitCode:2,repositories:rows}));
    return {code:2};
  };
  const pins=()=>JSON.parse(readFileSync(join(root,"baseline","pins.json"))).repositories
    .map(r=>[r.name,r.id,r.head[0]]);
  await cycle(root,opts,scan([row("one",1,"a"),row("two",2,"b"),row("three",3,"c","incomplete")]));
  assert.deepEqual(pins(),[["one",1,"a"],["two",2,"b"]]);
  const next=await cycle(root,opts,scan([row("one",1,"d","incomplete"),row("two",2,"e"),
    {...row("three",3,"f"),changes:{verdict:"incomplete",error:"no-matching-pin"}}]));
  assert.equal(next.state,"incomplete");
  assert.deepEqual(pins(),[["one",1,"a"],["two",2,"e"],["three",3,"f"]]);
  await cycle(root,opts,scan([row("one",4,"b"),row("renamed",2,"c"),
    {...row("three",3,"a"),changes:{verdict:"incomplete",error:"base-download"}}]));
  assert.deepEqual(pins(),[["one",1,"a"],["two",2,"e"],["three",3,"f"]]);
});

test("only worker history is pruned, retaining the pinned baseline",async t=>{
  const root=temp(t);
  const saved=await cycle(root,opts,simulate(0));
  const other=join(root,"operator-files");
  mkdirSync(other);
  for (let i=0;i<26;i++) {
    mkdirSync(join(root,"scan-"+(1500000000000+i)+"-11111111-2222-3333-4444-555555555555"));
  }
  const last=await cycle(root,opts,simulate(2,join(root,saved.report,"pins.json")));
  assert.equal(last.state,"incomplete");
  assert(existsSync(join(root,saved.report)));
  assert(existsSync(other));
  assert.equal(readdirSync(root).filter(n=>n.startsWith("scan-")).length,24);
});

test("the public worker and installer reject execution, ambiguous scopes and unsafe selectors",()=>{
  for (const args of [[],[...flags,"--repo","../repo"],[...flags,"--user","someone"],
     [...flags,"--contracts","/tmp"],[...flags,"--sandbox-image","image"],["--user","-bad"]]) {
    assert.throws(()=>settings(args));
    assert.notEqual(spawnSync("tools/autopilot",["install",...args],{encoding:"utf8"}).status,0);
  }
  assert.equal(spawnSync("tools/autopilot",["--help"]).status,0);
});

test("briefs bound the queue, separate suggestions from proof and discard arbitrary prose",()=>{
  const unsafe={title:"PRIVATE",evidence:"PRIVATE",action:"PRIVATE",rule:"testing.no-import",
    file:"../ignore\nPRIVATE",line:4,priority:"review"};
  const findings=[unsafe,...Array.from({length:30},(_,i)=>({...unsafe,file:"file-"+i+".js"})),
    {...unsafe,rule:"quality.empty-catch",file:"app.js"}];
  const b=brief("owner",{name:"repo",head:"b".repeat(40),verdict:"review",behavior:"unverified",findings:32},
    {findings},{findings:[{...unsafe,file:"new.js",rule:"change.removed-test"}]},new Date().toISOString());
  assert.equal(b.tasks.length,12);
  assert.equal(b.tasks[0].side,"base");
  assert.equal(b.tasks[0].scope,"new");
  assert.equal(b.verifiedPatch,false);
  assert(b.tasks.some(t=>t.file==="app.js"));
  assert(!JSON.stringify(b).includes("PRIVATE"));
  assert(!markdown(b).includes("PRIVATE"));
});

test("the worker keeps PR status and default branch pins independent",async t=>{
  const root=temp(t);
  const scope=settings([...flags,"--pull-repo","one"]);
  const scan=async(args,env)=>{
    assert.deepEqual(Object.keys(env),["PATH"]);
    assert.deepEqual(args.slice(-2),["--pull-repo","one"]);
    const output=args[args.indexOf("--output")+1];
    mkdirSync(output);
    writeFileSync(join(output,"summary.json"),JSON.stringify({version:1,org:"sample",selection:"all-visible",exitCode:2,
      repositories:[{name:"one",id:1,head:"a".repeat(40),verdict:"no-new-findings"}],
      pulls:{projects:[{name:"one",id:1,requests:[],error:"tips-changed"}],exitCode:2}}));
    return {code:2};
  };
  const result=await cycle(root,scope,scan);
  assert.equal(result.pulls,2);
  assert.equal(result.state,"incomplete");
  assert.equal(JSON.parse(readFileSync(join(root,"baseline","pins.json"))).repositories[0].head,"a".repeat(40));
  const missing=await cycle(root,scope,simulate(0));
  assert.equal(missing.state,"failed");
  assert.equal(readlinkSync(join(root,"latest")),result.report);
});

test("pull selection is explicit, bounded and fixed at install time",()=>{
  for (const extra of [["--pull-repo",".."],["--repo","one","--pull-repo","two"],
    ["--pull-repo","One","--pull-repo","one"],Array.from({length:11},(_,i)=>["--pull-repo","repo"+i]).flat()]) {
    assert.throws(()=>settings([...flags,...extra]));
    const proc=spawnSync("tools/autopilot",["install",...flags,...extra],{encoding:"utf8"});
    assert.match(proc.stderr,/up to 10 distinct/);
  }
  assert.match(spawnSync("tools/autopilot",["run",...flags,"--pull-repo","one"],{encoding:"utf8"}).stderr,/install time/);
  assert.deepEqual(settings(["--user","sample","--repo","one","--pull-repo","ONE"])["pull-repo"],["ONE"]);
});
