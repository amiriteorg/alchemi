import { test } from "node:test";
import assert from "node:assert/strict";
import { price } from "../price.mjs";

test("bulk discount at ten", () => assert.equal(price(10), 50));
