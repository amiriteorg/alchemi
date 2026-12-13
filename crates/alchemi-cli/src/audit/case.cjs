// Fixed container entry point. The child sees inputs, never the expected output.
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { files, ...request } = JSON.parse(fs.readFileSync(0, "utf8"));
for (const [file, text] of Object.entries(files)) {
  if (!path.resolve(file).startsWith("/work/")) process.exit(125);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text, { flag: "wx" });
}
async function invoke() {
  const fs = require("node:fs");
  const { pathToFileURL } = require("node:url");
  const { module: file, export: key, args, samples, batches, order } = JSON.parse(fs.readFileSync(0, "utf8"));
  const mod = await import(pathToFileURL(file));
  const fn = Object.hasOwn(mod, key) ? mod[key] : mod.default?.[key];
  if (typeof fn !== "function") throw Error();
  const values = [], durations = [];
  const now = process.hrtime.bigint.bind(process.hrtime);
  const encode = value => JSON.stringify(value, (_, v) => {
    if (["undefined", "function", "symbol"].includes(typeof v) ||
        (typeof v === "number" && !Number.isFinite(v))) throw Error();
    return v;
  });
  for (let i = 0; i < samples; i++) {
    const input = structuredClone(order ? batches[order[i]] : args);
    const start = now();
    const result = await fn(...input);
    durations.push(Number(now() - start) / 1e6);
    values.push(JSON.parse(encode(result)));
  }
  fs.writeFileSync(3, JSON.stringify({values, durations}));
  process.exit(0);
}
const child = spawnSync(process.execPath, ["-e", "(" + invoke.toString() + ")().catch(()=>process.exit(20))"], {
  input: JSON.stringify(request), stdio: ["pipe", "ignore", "ignore", "pipe"],
  timeout: 6000, maxBuffer: 65536, killSignal: "SIGKILL"
});
if (child.error) process.exit(125);
if (child.status !== 0) process.exit(20);
fs.writeFileSync(1, child.output[3]);
