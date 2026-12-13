import http from "node:http";
import { once } from "node:events";

async function observe(handler, requests) {
  const server = http.createServer(handler);
  server.listen(0, "127.0.0.1");
  try {
    await once(server, "listening");
    const { port } = server.address();
    const results = [];
    for (const { method, path, body } of requests) {
      const headers = { Accept: "application/json", Connection: "close" };
      if (body !== null) {
        headers["Content-Type"] = "application/json";
        headers["Content-Length"] = Buffer.byteLength(body);
      }
      const result = await new Promise((resolve, reject) => {
        const req = http.request({ host: "127.0.0.1", port, method, path, headers, agent: false }, res => {
          const chunks = [];
          let size = 0;
          res.on("error", reject);
          res.on("data", chunk => {
            size += chunk.length;
            if (size > 16384) res.destroy(Error("Oversized response"));
            else chunks.push(chunk);
          });
          res.on("end", () => {
            try {
              if (!res.complete) throw Error("Incomplete response");
              const types = res.headersDistinct["content-type"] ?? [];
              const media = types.length === 1 ? types[0].split(";")[0].trim().toLowerCase() : "";
              const json = /^application\/(?:[a-z0-9._+-]+\+)?json$/.test(media);
              const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(Buffer.concat(chunks));
              resolve([res.statusCode, text ? (json ? "json" : "other") : "empty",
                text && json ? JSON.parse(text) : null]);
            } catch (error) { reject(error); }
          });
        });
        req.setTimeout(2000, () => req.destroy(Error("Request timed out")));
        req.on("error", reject);
        req.end(body);
      });
      results.push(result);
    }
    return results;
  } finally {
    server.closeAllConnections();
    server.close();
  }
}
