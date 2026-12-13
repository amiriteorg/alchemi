const test = require("node:test");
const assert = require("node:assert/strict");

test("registers the explicit middleware on the control route", () => {
  const calls = [];
  global.app = { put: (_path, ...args) => calls.push(args) };
  global.authorize = () => true;
  global.unresolved = () => false;
  try {
    require("./routes.js");
    assert.equal(calls.length, 3);
    const [handler] = calls[0];
    assert.equal(handler(), true);
    assert.deepEqual(calls, [[handler], [global.authorize, handler], [global.unresolved]]);
  } finally {
    delete global.app;
    delete global.authorize;
    delete global.unresolved;
  }
});
