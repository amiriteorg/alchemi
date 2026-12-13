import { test } from "node:test";
import assert from "node:assert/strict";
import { price } from "../src/price.mjs";

test("regular and bulk orders", () => {
  assert.equal(price(9), 45);
  assert.equal(price(11), 44);
});
