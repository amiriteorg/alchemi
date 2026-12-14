// Runs inside a disposable container. Only the CLI supplies the stage and snapshot.
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const workspace = process.argv[1].startsWith("workspace-");
const stage = process.argv[1].replace(/^workspace-/, "");
if (!["build", "typecheck", "test"].includes(stage)) process.exit(125);
const files = JSON.parse(fs.readFileSync(0, "utf8"));
for (const [name, content] of Object.entries(files)) {
  if (!path.resolve(name).startsWith("/work/")) process.exit(125);
  fs.mkdirSync(path.dirname(name), { recursive: true });
  fs.writeFileSync(name, content, { flag: "wx" });
}
// Vite writes a temporary config below this directory. Dependencies stay
// in the read-only image, outside the writable source tree.
if (workspace) fs.mkdirSync("/work/node_modules");
// Node remains the parent and maps script failures to a distinct exit status.
// The inner timeout also bounds a run if its host client disconnects.
const result = spawnSync("npm", ["--offline", "--ignore-scripts", "run", stage], {
  stdio: "ignore", timeout: workspace ? 50000 : 6000, killSignal: "SIGKILL",
});
if (result.error?.code === "ETIMEDOUT") process.exit(124);
if (result.error) process.exit(125);
process.exit(result.status === 0 ? 0 : 20);
