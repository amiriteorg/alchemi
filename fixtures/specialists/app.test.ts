import assert from "node:assert/strict";
import test from "node:test";
import { total, register, withDefault } from "./app.ts";

test("forwards the input and preserves a default", () => {
  assert.equal(total(4), 5);
  assert.equal(withDefault(), 2);
});

test("registers both handlers", () => {
  const calls: number[] = [];
  register({post(...args) { calls.push(args.length); }}, () => true);
  assert.deepEqual(calls, [2, 3]);
});
