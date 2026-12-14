// One case per container. Only the host knows the expected results.
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const { files, entry, args, stdin } = JSON.parse(fs.readFileSync(0));
for (const [file, text] of Object.entries(files)) {
  const full = path.resolve("/work", file);
  if (full !== "/work/" + file || !full.startsWith("/work/")) process.exit(125);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, text, { flag: "wx" });
}
if (!Object.hasOwn(files, entry)) process.exit(125);
const limit = 64 * 1024;
const child = spawnSync(process.execPath, ["--", "/work/" + entry, ...args], {
  env: { HOME: "/tmp", PATH: "/usr/local/bin:/usr/bin:/bin" },
  input: Buffer.from(stdin),
  timeout: 6000,
  killSignal: "SIGKILL",
  maxBuffer: limit,
});
if (child.error || child.signal || !Number.isInteger(child.status) ||
    child.stdout.length + child.stderr.length > limit) process.exit(125);
const digest = bytes => createHash("sha256").update(bytes).digest("hex");
process.stdout.write(JSON.stringify({
  exitCode: child.status,
  stdout: digest(child.stdout),
  stderr: digest(child.stderr),
}));
