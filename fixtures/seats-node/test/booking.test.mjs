import { test } from "node:test";
import assert from "node:assert/strict";
import { reserve } from "../src/booking.mjs";

test("reserve a pair", async () => assert.equal(await reserve(2), 10));
test("reject negative bookings", async () => assert.rejects(reserve(-1), RangeError));
