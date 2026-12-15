import assert from "node:assert/strict";
import test from "node:test";
import {prPage} from "../dist/pr-review.js";
import {brief} from "../../../tools/agent-brief.mjs";

const stamp="2026-12-15T12:00:00.000Z";
const head="1".repeat(40),base="2".repeat(40),target="3".repeat(40);
const f={file:"tests/old.py",rule:"change.removed-test",line:2,priority:"blocker"};
const bad={...f,file:"PRIVATE\n.py",rule:"PRIVATE!",line:7};
const full={snapshotId:"a".repeat(64),behavior:"unverified",verdict:"no-new-findings",findings:[]};
const delta={...full,verdict:"blocked",findings:[f,bad],baseCommit:base,targetCommit:target,
  impact:{tests:Array.from({length:105},(_,i)=>"tests/t"+i+".py"),changed:[bad.file.replace("\n","$")],dependents:[]},
  growth:{hasReach:true,changes:[
    {file:"math.py",sourceBytes:7,unreachedBytes:7,reachedByTest:false,lostTestPath:false},
    {file:"App.swift",sourceBytes:50,unreachedBytes:0,reachedByTest:null,lostTestPath:false},
  ],references:[{file:"math.py",inspectionCount:1,
    inspections:[{test:"tests/test_math.py",pathLine:2,parseLine:3}],
    embedded:{total:1,truncated:false,sites:[{test:"tests/t1.py",callLine:4,launchLine:3,importLine:5}]}}]}};
const raw={...full,version:1,headCommit:head,comparison:delta};
const b={...brief("sample",{name:"shop",head,base,verdict:full.verdict,behavior:"unverified",findings:0,
  blockers:0,changes:{findings:2,verdict:"blocked"}},full,delta,stamp),
  pull:{number:4,id:20,repositoryId:8,target,draft:false,newBlockers:2}};

test("PR pages use fixed advice, keep impact separate, and bind continuations to all results",()=>{
  const results=prPage({...b,tasks:b.tasks.map(t=>({...t,suggestion:"PRIVATE"}))},{},raw,1);
  assert.equal(results.findings[0].side,"base");
  assert.equal(results.findings[1].file,null);
  assert.equal(results.findings[1].line,null);
  assert.doesNotMatch(JSON.stringify(results),/PRIVATE/);
  assert.throws(()=>prPage({...b,tasks:b.tasks.map(t=>({...t,side:"head"}))},{},raw,1));
  assert.deepEqual(prPage(b,{section:"changed"},raw,1).files,[null]);
  const growth=prPage(b,{section:"growth"},raw,1);
  assert.equal(growth.totals.sourceBytes,57);
  assert.equal(growth.totals.unreachedBytes,7);
  assert.equal(growth.growth[0].references.embedded.importLine,5);
  assert.equal(growth.growth[0].references.inspection.parseLine,3);
  assert.match(growth.growth[1].suggestion,/unavailable/);
  const a=prPage(b,{section:"tests"},raw,1);
  assert.equal(a.files.length,100);
  const query={section:"tests",cursor:a.nextCursor};
  const next=prPage(b,query,raw,1);
  assert.deepEqual(next.files,delta.impact.tests.slice(100));
  const other=structuredClone(raw);
  other.comparison.growth.changes[1].sourceBytes++;
  assert.throws(()=>prPage(b,query,other,1));
  assert.throws(()=>prPage({...b,pull:{...b.pull,id:21}},query,raw,1));
  assert.throws(()=>prPage(b,{...query,section:"growth"},raw,1));
  other.comparison.growth.references=null;
  assert.equal(prPage(b,{section:"growth"},other,1).totals.referencesAvailable,false);
});

test("PR replay rejects changed identities, incomplete results, bad locations and inconsistent exits",()=>{
  assert.throws(()=>prPage(b,{},raw,0));
  for (const change of [
    r=>r.headCommit=target,
    r=>r.verdict="blocked",
    r=>r.comparison.baseCommit=target,
    r=>r.comparison.targetCommit=base,
    r=>r.comparison.findings[0].line++,
    r=>r.comparison.behavior="passed",
    r=>r.comparison.impact.tests.push("../PRIVATE"),
    r=>r.comparison.growth.changes.push(r.comparison.growth.changes[0]),
    r=>r.comparison.growth.changes[0].reachedByTest=true,
    r=>r.comparison.growth.hasReach=false,
    r=>r.comparison.growth.references=[],
    r=>r.comparison.growth.references[0].inspectionCount++,
    r=>r.comparison.growth.references[0].inspections[0].pathLine=8,
    r=>r.comparison.growth.references[0].embedded.sites[0].importLine=2,
    r=>r.comparison.growth.references[0].embedded.truncated=true,
  ]) {
    const other=structuredClone(raw);
    change(other);
    assert.throws(()=>prPage(b,{},other,1),String(change));
  }
});
