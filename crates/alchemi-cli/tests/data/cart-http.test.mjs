// Copy to the ticket cart's test/ directory. Alchemi runs this inside its offline npm sandbox.
import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { handler } from "../src/handler.mjs";

test("the cart retains the last valid reservation across reads and retries", async t => {
  const server = createServer(handler);
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const origin = "http://127.0.0.1:" + server.address().port;
  const call = (path, method, quantity) => fetch(origin + path, {
    method, redirect: "error", signal: AbortSignal.timeout(1000),
    headers: { "Content-Type": "application/json" },
    body: quantity === undefined ? undefined : JSON.stringify({ quantity }),
  });
  const read = async seats => {
    const response = await call("/cart", "GET");
    assert.equal(response.status, 200);
    assert.deepEqual(await response.json(), { seats });
  };
  await read(0);
  for (const n of [1, 4, 4]) {
    assert.equal((await call("/cart", "PUT", n)).status, 204);
    await read(n);
  }
  for (const invalid of [0, 5, 1.5]) {
    assert.equal((await call("/cart", "PUT", invalid)).status, 422);
    await read(4);
  }
  assert.equal((await call("/cart", "DELETE")).status, 405);
  assert.equal((await call("/other", "GET")).status, 404);
});
