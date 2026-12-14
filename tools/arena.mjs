// Reviewed fixture identities and limits, independent of the reports being scored.
import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";

const reference = [
  ["web-seed-v1", 13, 5, 43,
    "53a753108b66a3f377f97dafc374d50347046dd5c181cfe40468011056081f0b",
    "8bddd8685b3cbfdc21858ffe62cb7cb80a051d86d16073f37216c50d91de0c68"],
  ["specialists-v1", 8, 6, 88,
    "257118ae58199ebacd2619eba8c5bb481a20e62e544e0cf50e6dd2321019f620",
    "57f276ec68e7eb25289746a88c9c896ff68934455fe316fa5b496010a472d1ab"],
];
const repairs = "dc1e6523ad50c7b5f56378a61977f0b4468de03f24be51803f341ce1694475f7";
const hash = /^[a-f0-9]{64}$/;
const image = /^sha256:[a-f0-9]{64}$/;
const elapsed = (n,limit) => Number.isSafeInteger(n) && n>0 && n<=limit;

export function grade(reports) {
  assert.equal(reports.length,3);
  const fixed = reports[2];
  for (const r of reports) {
    assert.equal(r.version,1);
    assert.ok(r.toolVersion && r.host.os && r.host.arch);
    assert.equal(r.toolVersion,fixed.toolVersion);
    assert.deepEqual(r.host,fixed.host);
  }
  for (const [index,[name,total,files,lines,id,digest]] of reference.entries()) {
    const r = reports[index];
    assert.equal(r.corpus,name);
    assert.equal(r.corpusId,id);
    assert.equal(r.files,files);
    assert.equal(r.lines,lines);
    assert.equal(r.observations.length,total);
    assert.equal(createHash("sha256").update(JSON.stringify(r.observations)).digest("hex"),digest);
    assert.deepEqual(r.differences,[]);
    const metrics = matched => ({matched,falsePositives:0,falseNegatives:0,precision:1,recall:1});
    assert.deepEqual(r.summary,metrics(total));
    assert.equal(r.falsePositivesPerKloc,0);
    const rules = Object.groupBy(r.observations, item=>item.rule);
    assert.deepEqual(r.rules,Object.fromEntries(Object.entries(rules).map(([k,v])=>[k,metrics(v.length)])));
    const {runs,p50,p95} = r.latencyUs;
    assert.equal(runs,21);
    assert.ok(elapsed(p50,5000) && elapsed(p95,20000) && p50<=p95, name+" exceeded the latency budget or lacks timing");
  }
  assert.equal(fixed.corpus,"repairs-v1");
  assert.equal(fixed.corpusId,repairs);
  assert.match(fixed.images.node,image);
  assert.match(fixed.images.python,image);
  assert.equal(fixed.control,"overfit-rejected");
  assert.deepEqual(fixed.summary,{eligible:3,verified:3,verifiedFixRate:1});
  assert.deepEqual(fixed.cases.map(c=>c.case),["shipping","queue-node","queue-python"]);
  for (const c of fixed.cases) {
    assert.equal(c.generated,true);
    assert.equal(c.verified,true);
    assert.equal(c.failure,c.case==="shipping"?"FREE case 1":"QUEUE case 1 inputs");
    for (const id of [c.baselineId,c.holdoutBaselineId,c.patchId]) assert.match(id,hash);
    assert.notEqual(c.baselineId,c.holdoutBaselineId);
    assert.ok(elapsed(c.durationMs,120000) && elapsed(c.attempts,6), "Invalid or over-budget repair case");
  }
}

function collect() {
  const {ALCHEMI_SANDBOX_IMAGE:node,ALCHEMI_PYTHON_IMAGE:python,ALCHEMI_DOCKER_SOCKET:socket}=process.env;
  assert.ok(image.test(node) && image.test(python) && socket?.startsWith("/"),
    "Set pinned Node and Python image IDs and the absolute Docker socket.");
  const binary=fileURLToPath(new URL("../target/release/alchemi",import.meta.url));
  const run = (...args) => {
    const child=spawnSync(binary,["arena","run",...args],{
      env:{PATH:process.env.PATH},encoding:"utf8",timeout:480000,killSignal:"SIGKILL",
    });
    assert.equal(child.status,0,child.stderr || child.stdout || "Arena run failed");
    return JSON.parse(child.stdout);
  };
  const reports=[
    run("--observations"),
    run("--specialists","--observations"),
    run("--repairs","--node-image",node,"--python-image",python,"--docker-socket",socket),
  ];
  assert.deepEqual(reports[2].images,{node,python});
  grade(reports);
  return reports;
}

if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  console.log(JSON.stringify(collect(),null,2));
}
