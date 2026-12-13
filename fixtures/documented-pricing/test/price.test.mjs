import test from "node:test";
import assert from "node:assert/strict";
import { price } from "../src/price.mjs";

test("standard plan", () => assert.equal(price(3), 15));
test("team plan", () => assert.equal(price(20), 80));
