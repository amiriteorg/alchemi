import { test } from "node:test";
import assert from "node:assert/strict";
import { eligible } from "../src/handler.mjs";

test("four seats are allowed", () => assert.equal(eligible(4), true));
test("five seats are too many", () => assert.equal(eligible(5), false));
