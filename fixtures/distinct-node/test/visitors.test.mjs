import { test } from "node:test";
import assert from "node:assert/strict";
import { distinct } from "../src/visitors.mjs";

test("empty day", () => assert.equal(distinct([]), 0));
test("repeated visit", () => assert.equal(distinct(["A", "A", "B"]), 2));
