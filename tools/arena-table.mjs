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
    ["Rust packages", "arena-cargo.json", read("arena-cargo.json")],
    ["Team runs", "arena-parts.json", read("arena-parts.json")],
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

// How often the rules of a team plan were wrong on projects that were new to them.
export function heldOut() {
  const data = read("benchmarks/part-rules.json");
  const lines = new Map(data.projects.map(({name,lines})=>[name.split("/")[1],lines]));
  const sum = (rows,key) => rows.reduce((total,row)=>total+row[key],0);
  const imports = data["parts.private-import"];
  const stubs = data["parts.open-stub"];
  const tests = data["parts.untested-contract"];
  const web = ["zustand","jotai","redux-toolkit","core"];
  const untested = (kind,rows) => ["parts.untested-contract",
    `${sum(rows,"tests")} test files of ${rows.length} ${kind} projects`,rows,
    sum(rows,"reported"),sum(rows,"wrong"),
    sum(rows,"notLoaded")-sum(rows,"reported")+sum(rows,"wrong")];
  const names = [...lines.keys()].map(project=>({project}));
  const wrong = stubs.reports.filter(({label})=>label==="meant").length;
  const rows = [
    ["parts.private-import",`${sum(imports,"commits")} commits of ${imports.length} web projects`,imports,
      sum(imports,"reported"),sum(imports,"reported")-sum(imports,"same"),
      sum(imports,"expected")-sum(imports,"same")],
    ["parts.open-stub",`finished code of ${names.length} projects`,names,stubs.reports.length,wrong,"not known"],
    untested("web",tests.filter(({project})=>web.includes(project))),
    untested("Python",tests.filter(({project})=>!web.includes(project))),
  ];
  return [
    "| Rule | Sample | Lines | Reports | Wrong | FP/KLoC | Missed |",
    "| --- | --- | ---: | ---: | ---: | ---: | ---: |",
    ...rows.map(([rule,sample,projects,reports,extra,missed])=>{
      const size = projects.reduce((total,{project})=>total+lines.get(project),0);
      const rate = Number((1000*extra/size).toFixed(2));
      return `| \`${rule}\` | ${sample} | ${size} | ${reports} | ${extra} | ${rate} | ${missed} |`;
    }),
  ].join("\n");
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  console.log(table()+"\n\n"+heldOut());
}
