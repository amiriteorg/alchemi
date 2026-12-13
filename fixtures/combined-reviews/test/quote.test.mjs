import { test } from "node:test";
import assert from "node:assert/strict";
import { quote } from "../src/quote.mjs";

test("one item", () => assert.deepEqual(quote(1), { subtotal: 5, shipping: 5 }));
test("large order", () => assert.deepEqual(quote(20), { subtotal: 80, shipping: 0 }));
