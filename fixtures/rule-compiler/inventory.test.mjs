import assert from "node:assert/strict";
import { test } from "node:test";
import { warehouse, storefront, once } from "./inventory.mjs";

for (const load of [warehouse, storefront]) {
  test(load.name + " repeats requests for duplicate items", async t => {
    const calls = t.mock.method(globalThis, "fetch", async item => item);
    const items = ["a", "a", "b"];
    assert.deepEqual(await load(items), items);
    assert.equal(calls.mock.callCount(), 3);
  });
}

test("single lookup issues one request", async t => {
  const calls = t.mock.method(globalThis, "fetch", async item => item);
  assert.equal(await once("a"), "a");
  assert.equal(calls.mock.callCount(), 1);
});
