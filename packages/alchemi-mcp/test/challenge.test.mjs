import assert from "node:assert/strict";
import test from "node:test";
import { challengeReport, challengeSlots, consistentChallenge } from "../dist/challenge.js";

const snapshotId = "a".repeat(64);
const image = "sha256:" + "f".repeat(64);
const slots = challengeSlots({requirements:[
  {id:"CART", api:[{steps:[{},{}]}], cases:[{}, {inputCheck:{status:"passed"}}], journeys:[{}]},
  {id:"TOTAL", cases:[{}]},
]});
const api = "CART api 1 step 2", first = "CART case 1", second = "CART case 2";
const inputs = second + " inputs", journey = "CART journey 1", total = "TOTAL case 1";

function sample(failures, mismatches, detected = false) {
  const clean = {prerequisites:true,complete:true,test:"passed",failures:[],mismatches:[]};
  const trial = {...clean,test:detected?"failed":"passed",failures,mismatches};
  return challengeReport.parse({
    version:1, contract:"external", snapshotId, image, baseline:[clean,clean],
    trials:[{
      id:"b".repeat(64), snapshotId:"c".repeat(64), file:"price.js", line:2, column:8,
      kind:"boundary", guidance:"", relatedTests:[], runs:[trial,trial],
      result:detected?"detected":"survived", witnesses:detected?[]:mismatches,
    }],
    summary:{available:1,detected:Number(detected),survived:Number(!detected),
      confirmedGaps:Number(!detected && mismatches.length>0),inconclusive:0},
    verdict:detected?"detected":"gaps",reason:"",
  });
}

test("challenge failures follow the audited order and mismatches may omit ordinary failures", () => {
  for (const detected of [true,false]) {
    const valid = (failures, mismatches) =>
      consistentChallenge(sample(failures,mismatches,detected),detected?0:1,snapshotId,image,slots);
    assert.ok(valid([api,first,inputs,journey,total],[api,inputs,total]));
    assert.ok(valid([second,journey],[second]));
    assert.ok(valid([first],[]));
    for (const [failures,mismatches] of [
      [[first,first],[first]], [[second,inputs],[inputs]], [[inputs],[]],
      [[first,api],[api]], [[total,journey],[total]], [[first],[second]],
      [[first,total],[total,first]], [[first],[first,first]],
    ]) assert.equal(valid(failures,mismatches),false,JSON.stringify({failures,mismatches}));
    for (const label of ["CART api 1 step 3","CART api 2 step 1","CART case 3",first+" inputs",
      "CART journey 2","UNKNOWN case 1"]) {
      assert.equal(valid([label],[label]),false,label);
    }
  }
});

test("incomplete baselines and inconclusive trials cannot introduce unaudited labels", () => {
  for (const baseline of [true,false]) {
    const r = sample([first],[first]);
    const [trial] = r.trials;
    r.verdict = "incomplete";
    r.summary.survived = r.summary.confirmedGaps = 0;
    if (baseline) {
      r.summary.available = 0;
      r.trials = [];
      r.baseline = [trial.runs[0]];
    } else {
      r.summary.inconclusive = 1;
      trial.result = "inconclusive";
      trial.witnesses = [];
      trial.runs.pop();
    }
    const run = baseline?r.baseline[0]:trial.runs[0];
    run.complete = false;
    const valid = () => consistentChallenge(challengeReport.parse(r),2,snapshotId,image,slots);
    assert.ok(valid());
    run.failures = run.mismatches = ["UNKNOWN case 1"];
    assert.equal(valid(),false);
  }
});
