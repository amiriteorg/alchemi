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
const imports = request.nodeImports;
if (imports && (typeof require("node:module").registerHooks !== "function" ||
    !Object.values(imports).every(file => Object.hasOwn(files, file)))) process.exit(125);

async function invoke() {
  const fs = require("node:fs");
  const { pathToFileURL } = require("node:url");
  const { isDeepStrictEqual } = require("node:util");
  const { module: file, export: key, args, samples, batches, order, checkInputs, nodeImports } = JSON.parse(fs.readFileSync(0, "utf8"));
  const { isNativeError } = require("node:util").types;
  const classes = new Map([[RangeError.prototype, "RangeError"], [TypeError.prototype, "TypeError"]]);
  if (nodeImports) {
    const { registerHooks } = require("node:module");
    registerHooks({
      resolve(specifier, context, nextResolve) {
        if (context.parentURL?.startsWith("file:///work/") && Object.hasOwn(nodeImports, specifier)) {
          // Both require() and import accept absolute filesystem paths.
          return nextResolve("/work/" + nodeImports[specifier], context);
        }
        return nextResolve(specifier, context);
      }
    });
  }
  const mod = await import(pathToFileURL(file));
  const fn = Object.hasOwn(mod, key) ? mod[key] : mod.default?.[key];
  if (typeof fn !== "function" || /^class\b/.test(Function.prototype.toString.call(fn))) throw Error();
  let raised;
  const values = [], durations = [], changedArgs = checkInputs ? [] : undefined;
  const now = process.hrtime.bigint.bind(process.hrtime);
  const encode = value => JSON.stringify(value, (_, v) => {
    if (["undefined", "function", "symbol"].includes(typeof v) ||
        (typeof v === "number" && !Number.isFinite(v))) throw Error();
    return v;
  });
  for (let i = 0; i < samples; i++) {
    const original = order ? batches[order[i]] : args;
    const input = structuredClone(original);
    const start = now();
    let result;
    try {
      result = await fn(...input);
    } catch (error) {
      // Only a call may supply exception evidence. Never inspect a message or name.
      if (samples !== 1) throw error;
      raised = (isNativeError(error) && classes.get(Object.getPrototypeOf(error))) || "other";
    }
    durations.push(Number(now() - start) / 1e6);
    if (checkInputs) {
      changedArgs.push(original.flatMap((v, j) => isDeepStrictEqual(v, input[j]) ? [] : [j + 1]));
    }
    if (!raised) values.push(JSON.parse(encode(result)));
  }
  fs.writeFileSync(3, JSON.stringify({values, durations, changedArgs, raised}));
  process.exit(0);
}
const child = spawnSync(process.execPath, ["-e", "(" + invoke.toString() + ")().catch(()=>process.exit(20))"], {
  input: JSON.stringify(request), stdio: ["pipe", "ignore", "ignore", "pipe"],
  timeout: 6000, maxBuffer: 65536, killSignal: "SIGKILL"
});
if (child.error) process.exit(125);
if (child.status !== 0) process.exit(20);
if (imports) {
  const digest = require("node:crypto").createHash("sha256").update(JSON.stringify(imports)).digest("hex");
  fs.writeFileSync(1, "node-imports/v1:" + digest + "\n");
}
fs.writeFileSync(1, child.output[3]);
