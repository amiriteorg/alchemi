// Fixed container entry point. The project runs in a separate process with no client input pipe.
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { spawn } = require("node:child_process");

async function serve() {
  const { pathToFileURL } = require("node:url");
  const http = require("node:http");
  const [file, key] = process.argv.slice(1);
  const mod = await import(pathToFileURL(file));
  const handler = Object.hasOwn(mod, key) ? mod[key] : mod.default?.[key];
  if (typeof handler !== "function") throw Error();
  const server = http.createServer(handler);
  server.listen(0, "127.0.0.1", () => {
    require("node:fs").writeFileSync(3, String(server.address().port));
  });
}

function request(port, { method, path, body }) {
  // A fixed origin and the low-level HTTP client prevent redirects, retries and proxy use.
  const headers = { Accept: "application/json", Connection: "close" };
  if (body !== null) {
    headers["Content-Type"] = "application/json";
    headers["Content-Length"] = Buffer.byteLength(body);
  }
  return new Promise((resolve, reject) => {
    const start = process.hrtime.bigint();
    const req = http.request({ host: "127.0.0.1", port, method, path, headers, agent: false }, res => {
      const chunks = [];
      let size = 0;
      res.on("error", reject);
      res.on("data", chunk => {
        size += chunk.length;
        if (size > 16384) process.exit(22);
        chunks.push(chunk);
      });
      res.on("end", () => {
        if (!res.complete) return reject(Error());
        const types = res.headersDistinct["content-type"] ?? [];
        let text = null;
        try { text = new TextDecoder("utf-8", {fatal:true, ignoreBOM:true}).decode(Buffer.concat(chunks)); }
        catch { /* Invalid UTF-8 cannot match JSON or an empty body. */ }
        resolve({
          code:res.statusCode, media:types.length === 1 ? types[0] : "", body:text,
          ms:Number((process.hrtime.bigint() - start) / 1000000n),
        });
      });
    });
    req.on("error", reject);
    req.setTimeout(2000, () => process.exit(124));
    req.end(body);
  });
}

async function main() {
  const { files, module:file, export:key, requests } = JSON.parse(fs.readFileSync(0,"utf8"));
  for (const [name,text] of Object.entries(files)) {
    if (!path.resolve(name).startsWith("/work/")) throw Error();
    fs.mkdirSync(path.dirname(name), {recursive:true});
    fs.writeFileSync(name, text, {flag:"wx"});
  }
  const child = spawn(process.execPath, ["-e", "(" + serve.toString() + ")()", "--", file, key],
    {stdio:["ignore","ignore","ignore","pipe"]});
  child.once("exit", () => process.exit(125));
  child.once("error", () => process.exit(125));
  const ready = await new Promise(resolve => child.stdio[3].once("data", resolve));
  const port = Number(ready.toString());
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw Error();
  const responses = [];
  for (const step of requests) {
    responses.push(await request(port, step).catch(() => process.exit(23)));
  }
  fs.writeFileSync(1, JSON.stringify(responses));
  process.exit(0);
}
setTimeout(() => process.exit(124),6000);
main().catch(() => process.exit(125));
