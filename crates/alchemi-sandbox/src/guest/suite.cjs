// Fixed harness inside the disposable Node image. Test code runs in child
// processes. Never parse candidate stdout as a test report.
const fs = require("node:fs");
const path = require("node:path");
const { createHash } = require("node:crypto");
const { run } = require("node:test");
const stop = () => process.exit(125);
const deadline = setTimeout(stop, 6000);
const { files, added, replay } = JSON.parse(fs.readFileSync(0, "utf8"));
for (const [file, text] of Object.entries(files)) {
  if (path.resolve(file) !== "/work/" + file) stop();
  fs.mkdirSync(path.dirname(file), { recursive:true });
  fs.writeFileSync(file, text, { flag:"wx" });
}

const digest = ids => createHash("sha256").update(JSON.stringify(["node:test", [...ids].sort()])).digest("hex");
const names = new Set();
const failures = new Set();
const open = [];
const finished = new Set();
const entries = new Set();
const counts = { tests:0, failed:0, skipped:0, todo:0, passed:0, suites:0 };
let summary;
function verify(result) {
  const c = result.counts;
  if (entries.size !== finished.size || open.length || result.success !== (counts.failed === 0) || c.cancelled !== 0 ||
      Object.keys(counts).some(k => counts[k] !== c[k])) stop();
}

async function collect() {
  const stream = run({ concurrency:1, isolation:"process", execArgv:[] });
  for await (const {type,data:d} of stream) {
    if (type === "test:summary") {
      if (summary || open.length) stop();
      if (d.file) {
        if (d.file !== d.entryFile || !entries.has(d.file) || finished.has(d.file) || d.counts.cancelled) stop();
        finished.add(d.file);
      } else {
        verify(d);
        summary = true;
      }
      continue;
    }
    if (!["test:start","test:pass","test:fail"].includes(type)) continue;
    // File-level fallbacks (including an empty file or an early process
    // exit) lack entryFile. Neither they nor suites establish a test.
    if (summary || !d.entryFile?.startsWith("/work/") || finished.has(d.entryFile) ||
        !Object.hasOwn(files,d.entryFile.slice("/work/".length)) || typeof d.name !== "string" ||
        !Number.isSafeInteger(d.testId) || d.nesting > 64) stop();
    if (type === "test:start") {
      if (d.nesting !== open.length || d.parentId !== (open.at(-1)?.testId ?? 0)) stop();
      entries.add(d.entryFile);
      open.push(d);
      continue;
    }
    const start = open.pop();
    if (!start || d.testId !== start.testId || d.name !== start.name ||
        d.entryFile !== start.entryFile || d.nesting !== open.length) stop();
    const skipped = d.skip === true || typeof d.skip === "string";
    const todo = d.todo === true || typeof d.todo === "string";
    if (d.details.type === "suite") {
      if (skipped || todo || (type === "test:fail" && d.details.error?.failureType !== "subtestsFailed")) stop();
      counts.suites++;
      continue;
    }
    if (d.details.type !== "test" || ++counts.tests > 10000) stop();
    const id = JSON.stringify([d.entryFile.slice("/work/".length), [...open.map(p => p.name), d.name]]);
    if (names.has(id) || id.length > 4096) stop();
    names.add(id);
    if (skipped) counts.skipped++;
    else if (todo) counts.todo++;
    else if (type === "test:fail") {
      counts.failed++;
      failures.add(id);
    }
    else counts.passed++;
  }
  if (!summary || (names.size && !finished.size)) stop();
  const reply = {id:digest(names), collected:names.size, failed:counts.failed, skipped:counts.skipped+counts.todo};
  if (replay && failures.size) reply.failureId = digest(failures);
  if (added) {
    for (const [file, name] of added) {
      if (!names.delete(JSON.stringify([file,[name]]))) stop();
    }
    reply.retained = digest(names);
  }
  clearTimeout(deadline);
  fs.writeFileSync(1, JSON.stringify(reply));
}
collect().catch(stop);
