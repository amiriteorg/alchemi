import {readFileSync} from "node:fs";
import test from "node:test";
import assert from "node:assert/strict";
import {grade} from "./arena.mjs";
import {heldOut,table} from "./arena-table.mjs";

const results=JSON.parse(readFileSync(new URL("../docs/arena.json",import.meta.url),"utf8"));

test("the public measurement meets the independent Arena limits",()=>grade(results));

for (const [label,change] of Object.entries({
  "a missing corpus": r=>r.pop(),
  "a changed case": r=>r[2].cases[0].case="simpler",
  "reusing the visible contract": r=>r[2].cases[1].holdoutBaselineId=r[2].cases[1].baselineId,
  "unverified patch despite a perfect aggregate": r=>r[2].cases[0].verified=false,
  "negative control accepted": r=>r[2].control="accepted",
  "unbounded repair attempts": r=>r[2].cases[0].attempts=7,
  "missing repair time": r=>delete r[2].cases[1].durationMs,
  "missing expected label": r=>r[1].observations.pop(),
  "misplaced source line with unchanged score": r=>r[0].observations[1].line++,
  "different input bytes": r=>r[0].corpusId=r[1].corpusId,
  "additional false alarm": r=>r[1].summary.falsePositives++,
  "lower individual recall": r=>Object.values(r[0].rules)[0].recall=0.9,
  "unexpected latency regression": r=>r[1].latencyUs.p95=20001,
  "shorter sample": r=>r[0].latencyUs.runs=20,
})) {
  test("reject "+label,()=>{
    const changed=structuredClone(results);
    change(changed);
    assert.throws(()=>grade(changed));
  });
}

test("both public tables match the raw measurements",()=>{
  const text=readFileSync(new URL("../docs/arena.md",import.meta.url),"utf8");
  assert.equal(text.split("\n").filter(line=>line.startsWith("|")).join("\n"),table()+"\n"+heldOut());
});

test("each planted defect of the recorded team runs is found once for the right part",()=>{
  const read=path=>readFileSync(new URL(path,import.meta.url),"utf8");
  const report=JSON.parse(read("../docs/arena-parts.json"));
  const delivered=new Map(), labels=[];
  for (const name of ["billing-kit","jobwatch"]) {
    const root=`../fixtures/arena/parts/${name}/`;
    const {plan,expected}=JSON.parse(read(root+"run.json"));
    for (const step of ["base","scaffold",...plan.parts.map(part=>part.id),"whole"]) {
      // Each file follows a line with its path.
      for (const file of read(`${root}steps/${step}.txt`).split(/^(?=-- .+ --$)/m)) {
        const [head,...lines]=file.split("\n");
        delivered.set(`${name}/${head.slice(3,-3)}`,lines.length-1);
      }
    }
    labels.push(...expected);
  }
  const counts=[...delivered].filter(([path])=>!path.endsWith(".json")).map(([,lines])=>lines);
  assert.equal(report.files,counts.length);
  assert.equal(report.lines,counts.reduce((total,lines)=>total+lines,0));
  const ordered=items=>items.map(({file,rule,line})=>[file,rule,line].join(" ")).sort();
  assert.equal(new Set(ordered(labels)).size,10);
  assert.deepEqual(ordered(report.observations),ordered(labels));
  assert.deepEqual(report.differences,[]);
  assert.deepEqual(report.summary,{matched:10,falseNegatives:0,falsePositives:0,precision:1,recall:1});
});

test("each Jest site is counted once, including two errors in one case",()=>{
  const json=path=>JSON.parse(readFileSync(new URL(path,import.meta.url),"utf8"));
  const cases=json("../fixtures/arena/jest/cases.json");
  const report=json("../docs/arena-jest.json");
  const rule="alchemi.quality.focused-test";
  const expected=cases.flatMap(([file,,lines])=>lines.map(line=>({file,line,rule})));
  assert.equal(new Set(cases.map(([file])=>file)).size,39);
  assert.equal(cases.filter(([,,lines])=>!lines.length).length,14);
  assert.equal(expected.length,26);
  assert.equal(report.lines,cases.reduce((count,[,text])=>count+text.split("\n").length,0));
  assert.equal(report.files,cases.length);
  assert.equal(report.attribution.license,readFileSync(new URL("../fixtures/arena/jest/LICENSE",import.meta.url),"utf8"));
  const missing=[...expected];
  for (const hit of report.observations) {
    const index=missing.findIndex(label=>label.file===hit.file && label.line===hit.line && hit.rule===rule);
    assert.ok(index>=0,"unexpected or duplicate observation");
    missing.splice(index,1);
  }
  const ordered=items=>items.map(item=>JSON.stringify(item)).sort();
  assert.deepEqual(ordered(report.differences),ordered(missing.map(hit=>({missing:hit}))));
  const matched=report.observations.length;
  assert.deepEqual(report.summary,{matched,falseNegatives:missing.length,falsePositives:0,
    precision:1,recall:matched/expected.length});
  assert.deepEqual(report.rules,{[rule]:report.summary});
});
