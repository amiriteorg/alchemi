import { test } from "node:test";
import assert from "node:assert/strict";
import { total } from "../src/cart.mjs";

test("adds postage to small orders", () => assert.equal(total(15), 20));
test("large orders qualify", () => assert.equal(total(80), 80));
