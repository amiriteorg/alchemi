import assert from "node:assert/strict";
import { test } from "node:test";
import { compareInputs, compareReport, consistentComparison } from "../dist/compare.js";

const snapshotId = "a".repeat(64), image = "sha256:" + "b".repeat(64);
const source = {module:"catalog.mjs", export:"distinctCount"};
const config = {input:"range", sizes:[10,20,40], maxGrowth:null, maxP95Ms:10};
const inputs = compareInputs({
  snapshotId, runtime:"node", requirements:[{id:"A", cases:[{...source, scaling:config}]}],
});

// Constant samples make the exact threshold and pass ordering deterministic.
function measurement(a,b=a) {
  const runs = [a,b].map(ms => ({
    growth:1, growthInterval:[1,1],
    levels:config.sizes.map(size => ({
      size, samplesMs:Array(21).fill(ms), medianMs:ms, medianIntervalMs:[ms,ms], p95Ms:ms, madMs:0,
    })),
  }));
  const outcome = Math.min(a,b)>10 ? ["failed","tail"] :
    Math.max(a,b)>10 ? ["unverified","uncertain"] : ["passed","withinBudget"];
  return {...config, warmups:3, floorMs:0.1, mismatchSizes:[], runs, status:outcome[0], reason:outcome[1]};
}

function report(reference,candidate,trend,verdict) {
  return compareReport.parse({
    version:1, snapshotId, referenceSnapshotId:"c".repeat(64), image, runtime:"node", limit:4, verdict,
    trials:[{...source, requirementId:"A", case:1, variation:null, reference:"returned", candidate:"returned",
      comparison:"same", result:"matched"}],
    summary:{seeds:1, generated:0, matched:1, changed:0, inconclusive:0},
    performance:[{trial:1, reference, candidate, trends:trend ? Array(3).fill(trend) : null}],
  });
}

test("performance verdicts account for both passes and absolute budgets", () => {
  for (const [left,right,trend,verdict,code] of [
    [[4],[5],"withinTolerance","matched",0],
    [[0.1],[0.6],"withinTolerance","matched",0],
    [[4],[5.01],"slower","regressed",1],
    [[4],[4.9,5.1],"unclear","incomplete",2],
    [[6,4],[5.1],"unclear","incomplete",2],
    [[12],[4],"faster","matched",0],
    [[12],[12],"withinTolerance","overBudget",1],
    [[16],[9,11],"faster","incomplete",2],
    [[4],[12],"slower","regressed",1],
  ]) {
    const r=report(measurement(...left),measurement(...right),trend,verdict);
    assert.ok(consistentComparison(r,code,inputs,image,true),JSON.stringify({left,right,trend,verdict}));
    assert.equal(consistentComparison(r,(code+1)%3,inputs,image,true),false);
  }
});

test("incomplete scaled answers and changed samples cannot endorse a speedup", () => {
  const incomplete={...measurement(1),runs:[],mismatchSizes:[20],reason:"mismatch",status:"failed"};
  const r=report(measurement(4),incomplete,null,"incomplete");
  assert.ok(consistentComparison(r,2,inputs,image,true));
  r.performance[0].trends=Array(3).fill("faster");
  assert.equal(consistentComparison(r,2,inputs,image,true),false);
  r.verdict="changed";
  Object.assign(r.trials[0],{comparison:"higher",result:"changed"});
  Object.assign(r.summary,{matched:0,changed:1});
  assert.equal(consistentComparison(r,1,inputs,image,true),false);
  r.performance=[];
  assert.ok(consistentComparison(r,1,inputs,image,true));
  delete r.performance;
  assert.equal(consistentComparison(r,1,inputs,image,true),false);
  assert.ok(consistentComparison(r,1,inputs,image));
});
