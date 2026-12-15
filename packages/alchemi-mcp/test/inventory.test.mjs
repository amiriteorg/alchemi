import test from "node:test";
import assert from "node:assert/strict";
import {inventoryPage} from "../dist/inventory.js";
import {brief} from "../../../tools/agent-brief.mjs";

const head="1".repeat(40),base="2".repeat(40),at="2026-12-15T10:00:00.000Z";
const row={name:"shop",head,base,verdict:"blocked",behavior:"unverified",blockers:2,
  changes:{verdict:"review",findings:2}};
const findings=Array.from({length:42},(_,i)=>({
  rule:"quality.empty-catch",file:"app.ts",line:i+1,priority:i<2?"blocker":"review",
}));
const raw={version:1,headCommit:head,snapshotId:"3".repeat(64),behavior:"unverified",verdict:"blocked",findings};
const sample=data=>brief("sample",{...row,findings:data.findings.length},data,
  {findings:[data.findings[4],{...findings[5],rule:"change.removed-test"}]},at);

test("inventory keeps repeated sites and treats the comparison as a separate sample",()=>{
  const results=[...findings,{...findings[0],file:"PRIVATE_UNSAFE\n.ts",rule:"PRIVATE_BAD!",priority:"review"}];
  results[1]=results[0];
  const r={...raw,findings:results},b=sample(r);
  const a=inventoryPage(b,{},r,1);
  assert.equal(a.total,43);
  assert.equal(a.unlocated,1);
  assert.equal(a.blockers,2);
  assert.deepEqual(a.findings.slice(0,2).map(f=>[f.ordinal,f.line]),[[1,1],[2,1]]);
  assert.equal(a.findings[4].line,5);
  assert.equal(a.rules.some(r=>r.rule==="change.removed-test"),false);
  const bad=inventoryPage(b,{rule:"other"},r,1);
  assert.equal(bad.matched,1);
  assert.equal(bad.findings[0].file,null);
  assert.equal(bad.findings[0].line,null);
  assert.doesNotMatch(JSON.stringify(bad),/PRIVATE_/);
});

test("inconsistent evidence cannot produce pages and cursors cannot span a changed tail",()=>{
  const b=sample(raw);
  const first=inventoryPage(b,{},raw,1);
  assert.throws(()=>inventoryPage(b,{},raw,0));
  for (const change of [{headCommit:base},{behavior:"passed"},{verdict:"review"},{comparison:{}},
    {findings:findings.slice(1)},{findings:[...findings.slice(0,-1),{...findings.at(-1),line:0}]}])
    assert.throws(()=>inventoryPage(b,{},{...raw,...change},1));
  const tail={...raw,findings:[...findings.slice(0,-1),{...findings.at(-1),line:52}]};
  assert.equal(inventoryPage(b,{},tail,1).total,42);
  assert.throws(()=>inventoryPage(b,{cursor:first.nextCursor},tail,1));
  assert.throws(()=>inventoryPage(b,{cursor:first.nextCursor},{...raw,snapshotId:"5".repeat(64)},1));
});
