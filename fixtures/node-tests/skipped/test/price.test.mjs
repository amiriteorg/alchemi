import { test } from "node:test";
import assert from "node:assert/strict";
import { price } from "../src/price.mjs";

test("regular price", () => assert.equal(price(3), 15));
test.skip("bulk discount", () => assert.equal(price(20), 80));
test.todo("discount at exactly ten items");
