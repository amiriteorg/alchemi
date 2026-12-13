import { test } from "node:test";
import assert from "node:assert/strict";
import { first } from "../src/queue.mjs";

test("earliest ticket", async () => assert.equal(await first([3, 1, 2]), 1));
