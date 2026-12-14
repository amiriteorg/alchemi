import {readFileSync} from "node:fs";
import test from "node:test";
import assert from "node:assert/strict";
import {grade} from "./arena.mjs";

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
