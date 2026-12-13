import { test } from "node:test";
import assert from "node:assert/strict";
import { fee } from "../src/quote.mjs";

test("small orders pay shipping", () => assert.equal(fee(1), 5));
test("large orders ship free", () => assert.equal(fee(8), 0));
