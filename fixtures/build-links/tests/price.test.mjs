import assert from "node:assert/strict";
import test from "node:test";
import { price } from "../dist/price.js";

test("price is in cents", () => {
  assert.equal(price(2), 250);
});
