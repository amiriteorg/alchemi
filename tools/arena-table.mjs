// Render only reviewed, committed Arena measurements. Never update them in CI.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {grade} from "./arena.mjs";

const read = name => JSON.parse(readFileSync(new URL("../docs/"+name,import.meta.url),"utf8"));

export function table() {
  const reports = read("arena.json");
  grade(reports);
  const [web, graph] = reports;
  const rows = [
    ["Jest focus", "arena-jest.json", read("arena-jest.json")],
    ["Web", "arena.json", web],
    ["Specialists", "arena.json", graph],
    ["Rust tests", "arena-rust.json", read("arena-rust.json")],
  ];
  const lines = [
    "| Corpus | Lines | Matched | Missed | Extra | FP/KLoC | p50 (µs) | p95 (µs) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
  ];
  for (const [label,file,r] of rows) {
    assert.equal(r.version,1);
    assert.equal(r.toolVersion,web.toolVersion);
    assert.deepEqual(r.host,web.host);
    const {matched,falseNegatives:missed,falsePositives:extra} = r.summary;
    const {runs,p50,p95} = r.latencyUs;
    assert.equal(runs,21);
    assert.ok(Number.isSafeInteger(p50) && Number.isSafeInteger(p95) && p50>0 && p50<=p95);
    assert.equal(r.falsePositivesPerKloc,1000*extra/r.lines);
    lines.push(`| [${label}](${file}) | ${r.lines} | ${matched} | ${missed} | ${extra} | ${r.falsePositivesPerKloc} | ${p50} | ${p95} |`);
  }
  return lines.join("\n");
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  console.log(table());
}
