import {test} from "node:test";
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {mkdirSync,mkdtempSync,rmSync,symlinkSync,writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {brief} from "../../../tools/agent-brief.mjs";
import {repoHealth} from "../dist/health.js";

const server=fileURLToPath(new URL("../dist/server.js",import.meta.url));
const exporter=fileURLToPath(new URL("../../../tools/alchemi-health",import.meta.url));
const [a,b,c]=["a","b","c"].map(k=>k.repeat(40));
const rule="quality.empty-catch",repo="sample/shop";
const counts=n=>({findings:n,blockers:0,rules:n?[{rule,findings:n,blockers:0}]:[],
  verdict:n?"review":"no-new-findings",behavior:"unverified"});
const write=(file,data)=>writeFileSync(file,JSON.stringify(data)+"\n");

function fixture(t) {
  const dir=mkdtempSync(join(tmpdir(),"alchemi-health-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const root=join(dir,"repo"),inbox=join(dir,"brief.json"),file=join(dir,"history.json"),labels=join(dir,"labels.json");
  mkdirSync(root);
  const now=Date.now(),stamp=new Date(now).toISOString();
  const pin={name:"shop",id:9,inputs:20};
  const rows=[
    {head:a,...counts(0)},
    {head:b,base:a,...counts(2),changes:counts(2)},
    {head:b,base:b,...counts(1),changes:{verdict:"unchanged"}},
    {head:c,base:b,...counts(3),changes:counts(2)},
  ];
  const paths=rows.map((entry,i)=>{
    const at=now-[87000000,30000,20000,10000][i];
    const name="scan-"+at+"-"+"a".repeat(36),folder=join(dir,name);
    mkdirSync(folder);
    const row={...pin,...entry,detail:"PRIVATE"};
    const summary={version:1,org:"sample",repositories:[row,{...row,name:"PRIVATE",id:77}]};
    write(join(folder,"summary.json"),summary);
    return {folder,name,summary};
  });
  const last=paths.at(-1),row=last.summary.repositories[0];
  const info=brief("sample",row,{findings:[{rule,file:"a.js",line:1}]},undefined,stamp);
  info.tasks[0].suggestion="PRIVATE";
  mkdirSync(join(last.folder,"agents"));
  write(join(last.folder,"agents/shop.json"),info);
  write(inbox,info);
  symlinkSync(last.name,join(dir,"latest"));
  write(join(dir,"status.json"),{state:"attention",report:last.name});
  const run=(...extra)=>spawnSync("python3",["-I",exporter,"--directory",dir,"--id","9","--repo",repo,...extra],{encoding:"utf8"});
  const out=run();
  assert.equal(out.status,0,out.stderr);
  assert(!out.stdout.includes("PRIVATE"));
  writeFileSync(file,out.stdout);
  const raw=JSON.parse(out.stdout);
  const flags=["--root",root,"--inbox",inbox,"--inbox-repo",repo,"--inbox-health",file,"--health-id","9"];
  const start=async(...extra)=>{
    const client=new Client({name:"health",version:"1"});
    t.after(()=>client.close());
    await client.connect(new StdioClientTransport({command:process.execPath,args:[server,...flags,...extra]}));
    return async(args={})=>client.callTool({name:"alchemi_repo_health",arguments:args});
  };
  return {dir,root,inbox,file,labels,info,paths,raw,run,flags,start,
    health:(days=2)=>repoHealth(root,inbox,repo,file,9,undefined,days)};
}

test("repository health counts independent comparisons and never treats rescans as fixes",async t=>{
  const f=fixture(t),call=await f.start();
  const result=await call({windowDays:2});
  assert(!JSON.stringify(result).includes("PRIVATE"));
  const h=result.structuredContent;
  assert.equal(h.scans,4);
  assert.equal(h.distinctCommits,3);
  assert.equal(h.changedMeasurements,1);
  assert.deepEqual(h.rescans.map(s=>[s.head,s.previousFindings,s.findings]),[[b,2,1]]);
  assert.deepEqual(h.rescans[0].largestChange,{rule,previous:2,current:1});
  assert.equal(h.comparedCommits,2);
  assert.equal(h.rules[0].introducedOn,2);
  assert.equal(h.rules[0].newFindings,4);
  assert.equal(h.rules[0].current,3);
  assert.match(h.rules[0].verify,/failing operation/);
  assert.deepEqual(h.timeline.map(x=>x.findings),[0,1,3]);
  assert.equal(h.behavior,"unverified");
  assert.equal(h.verifiedPatch,false);
  assert.equal(h.outcomes,null);
  const day=(await call()).structuredContent;
  assert.equal(day.distinctCommits,2);
  assert.equal(day.unlinkedComparisons,1);
  assert.equal(day.rules[0].introducedOn,1);
  assert.equal(day.timeline[0].newFindings,null);
  for(const args of [{windowDays:0},{windowDays:31},{windowDays:1.5},{repo:"other/project"},{path:f.file}])
    assert((await call(args)).isError);
  write(f.inbox,{...f.info,generatedAt:new Date(Date.now()+1).toISOString()});
  assert((await call()).isError);
});

test("repository health needs independent labels for escapes, covered defects and AI attribution",async t=>{
  const f=fixture(t),record={version:1,repository:repo,id:9};
  const save=defects=>write(f.labels,{...record,defects});
  const first={key:"1".repeat(64),origin:"ai",head:b,escaped:false,rule};
  const second={...first,key:"2".repeat(64),head:c,escaped:true};
  const missed={...second,key:"3".repeat(64),origin:"unknown",rule:null};
  save([first,second,missed]);
  const call=await f.start("--health-outcomes",f.labels);
  const result=await call();
  assert(!JSON.stringify(result).includes(first.key));
  assert.deepEqual(result.structuredContent.outcomes,{confirmed:3,escaped:2,covered:2,aiAuthored:2,
    escapeRate:2/3,ruleCoverage:2/3,recurringAI:[{rule,commits:2}]});
  for (const invalid of [first,{...second,rule:"undetected"},{...second,head:b},
    {...second,origin:"guess"},{...second,comment:"PRIVATE"}]) {
    save([first,invalid]);
    assert((await call()).isError);
  }
  save([{...missed,head:a}]);
  assert.equal((await call()).structuredContent.outcomes.escapeRate,null);
  assert.equal((await call({windowDays:2})).structuredContent.outcomes.ruleCoverage,0);
  write(f.labels,{...record,id:10,defects:[]});
  assert((await call()).isError);
});

test("repository health rejects mismatched scope, malformed counts and stale evidence",t=>{
  const f=fixture(t),{scans}=f.raw;
  for(const change of [{repository:"sample/other"},{id:10},{scans:[]},{scans:[...scans,scans.at(-1)]},
    {briefAt:"2001-01-01T00:00:00.000Z"},{note:"PRIVATE"}]) {
    write(f.file,{...f.raw,...change});
    assert.throws(f.health);
  }
  for(const change of [{inputs:0},{rules:[["other",3,0]]},{head:a},{base:a},{delta:undefined},{findings:8},
    {rules:[[rule,2,0],[rule,1,0]]},{rules:[[rule,3,4]]},{rules:[["bad key",3,0]]},
    {delta:{findings:1,blockers:0,rules:[[rule,1,0]]}}]) {
    write(f.file,{...f.raw,scans:[...scans.slice(0,-1),{...scans.at(-1),...change}]});
    assert.throws(f.health);
  }
  for (const time of [-7500000,120000]) {
    const stamp=new Date(Date.now()+time).toISOString();
    write(f.inbox,{...f.info,generatedAt:stamp});
    write(f.file,{...f.raw,briefAt:stamp,scans:scans.map(s=>({...s,at:s.at+time}))});
    assert.throws(f.health);
  }
  write(f.inbox,f.info);
  write(f.file,f.raw);
  const inside=join(f.root,"history");
  write(inside,f.raw);
  assert.throws(()=>repoHealth(f.root,f.inbox,repo,inside,9));
  rmSync(f.file);
  symlinkSync(inside,f.file);
  assert.throws(f.health);
  for(const flags of [f.flags.slice(0,-2),[...f.flags.slice(0,-1),"0"],
    [...f.flags,"--health-outcomes","relative"],["--root",f.root,...f.flags.slice(6)]])
    assert.equal(spawnSync(process.execPath,[server,...flags]).status,2);
});

test("history export shows gaps, never crosses a gap and fails closed on a broken latest scan",t=>{
  const f=fixture(t);
  const old=f.paths[2];
  old.summary.repositories[0].id=12;
  write(join(old.folder,"summary.json"),old.summary);
  const out=f.run();
  assert.equal(out.status,0);
  writeFileSync(f.file,out.stdout);
  const h=f.health();
  assert.equal(h.gaps,1);
  assert.equal(h.comparedCommits,1);
  assert.equal(h.unlinkedComparisons,1);
  assert(!f.run("--repo","sample/../shop").stdout);
  const last=f.paths.at(-1);
  const check=()=>{
    const r=f.run();
    assert.notEqual(r.status,0);
    assert(!r.stdout && !r.stderr.includes("PRIVATE"));
  };
  write(join(f.dir,"status.json"),{state:"running"});
  check();
  write(join(f.dir,"status.json"),{state:"clean",report:last.name});
  const path=join(last.folder,"summary.json");
  write(path,{...last.summary,org:"other"});
  check();
  write(path,{...last.summary,repositories:[...last.summary.repositories,last.summary.repositories[0]]});
  check();
  rmSync(path);
  symlinkSync(join(f.paths[0].folder,"summary.json"),path);
  check();
});
