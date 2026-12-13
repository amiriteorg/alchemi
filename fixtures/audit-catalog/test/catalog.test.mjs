import { test } from "node:test";
import assert from "node:assert/strict";
import { distinctCount } from "../src/catalog.mjs";

test("empty catalog", () => assert.equal(distinctCount([]), 0));
test("repeated IDs", () => assert.equal(distinctCount([2, 1, 2, 2]), 2));
