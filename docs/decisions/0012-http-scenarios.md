# 0012 · Verify stateful HTTP scenarios in a local container

## Context

A correct helper and passing unit tests can coexist with a broken endpoint.
A write can even acknowledge success without saving anything. The
[ticket cart](../../fixtures/audit-api) reproduces this failure. Check the
behavior an API client can observe, including later reads, retries and
rejected writes.

## Decision

Add an optional `api` array alongside function cases and browser journeys
in v1 requirements. Each entry specifies an importable handler and an
ordered list of requests. Omitted arrays leave existing report formats,
snapshot IDs and exit codes unchanged. Older clients with strict schemas
must be upgraded before using this field. Remove the field and rerun the
previous contract to roll back. No persistent state or new dependencies.

### Execution

Use the existing pinned image, local Docker socket and [sandbox
limits](0004-npm-sandbox.md). Execution requires operator opt-in. Keep the
reviewed contract separate from runtime inputs. One fresh container runs
each scenario with networking disabled. Inside it, a fixed client process
writes the selected source snapshot and starts a separate child with a
Node HTTP request listener or Python WSGI application. The child binds
an ephemeral loopback port and reports readiness over a private pipe.
It receives the module and export selector and sees requests as they arrive.
The Rust CLI keeps all expected statuses and bodies. Project logs are discarded.

The client uses built-in HTTP libraries, fixes the origin to 127.0.0.1 and
opens a new connection per step. No host port is published. There are no
redirects, implicit retries or cookie jar. A scenario can send the same write
twice explicitly. Each step sees prior application state. All steps run even
after a business mismatch because only the CLI knows the expected results.

| Limit | Value |
| --- | --- |
| Per scenario | 1–8 requests and 16 KiB for the serialized scenario |
| Per contract | 32 slots shared with function cases, scaling and browser journeys |
| Request path | 1–1,024 printable ASCII bytes, one leading slash, no spaces, fragments or backslashes |
| Response | 16 KiB per body and 64 KiB for the combined encoded runner reply |
| Deadlines | 2 seconds of socket inactivity, 6 seconds for the scenario, 10 seconds for Docker |

A request uses GET, POST, PUT, PATCH or DELETE, with optional JSON on methods
other than GET. The CLI encodes request JSON before sending it to the client,
preserving explicit nulls and avoiding a JavaScript number round trip.
Expect a final status from 200 through 599. Choose `empty: true` or
a JSON expectation with `json`, [`schema`](0029-response-schemas.md) or both.
JSON expectations require one JSON Content-Type and a complete
UTF-8 JSON value. Media type comparison ignores case and parameters and
accepts application/json and structured application types ending in +json.
Use empty responses for 204, 205 and 304. JSON comparison follows function
case semantics, including object keys and array order.

### Evidence

Each API result contains the module, export, overall status, short evidence
and ordered step outcomes. The report names the method, expected status and
body kind, observed status, elapsed milliseconds and mismatch categories.
It omits raw paths, headers, payloads and server logs. Timings include the
loopback connection and response read and exclude server startup. They are
diagnostic samples. Use the [scaling checks](0010-workload-scaling.md) to
evaluate repeated function timings.

A complete exchange can fail on status, content type, JSON or unexpected
body content. The audit flags `testing.missed-api` when project tests pass
despite an observed mismatch below HTTP 500. Other measured failures use
`api.response`. A timeout, oversized reply, startup failure or incomplete
exchange leaves the whole scenario unverified. A partial response cannot
establish a pass or authorize a patch.

Repair evidence records each request independently. The CLI restricts edits
to the handler and reachable source modules. It can try numeric boundary
edits using up to 128 distinct numbers in request bodies through the last
failing step. Only a reproduced failure and two passing candidate audits
can release a patch. Mutation challenges require the same failing steps in
both runs with passing project tests. HTTP 5xx responses alone cannot witness
a wrong business result. MCP checks status and outcome consistency and binds
verified repair outcomes and mutation witnesses to the latest audit.

### Limits

Use deterministic handlers with local state and trusted offline dependencies.
External databases, ASGI, remote services, authentication flows, streaming
responses and dynamic binding of IDs between steps are outside this contract.
No production service is contacted. The application shares the container
with the client. A hostile project can recognize examples or interfere with
execution. Treat this as bounded acceptance evidence for reviewed projects.

Run [the fixture](../../README.md#check-an-http-api) and `make check-api` for
real Node, Python and stdio client tests. The browser report supports a
failed-request filter. Always review the full sequence to understand state.

## Compare test suites

After generating `cart.patch` with the README commands, compare project tests
on two copies of the same repaired code. The regression test exercises the
handler through a private loopback server in the test container. It covers
one seat, the upper limit, retries, invalid quantities and unsupported routes
and methods. Keep the fixture in the repository unchanged.

```sh
(
  set -e
  sample=$(mktemp -d)
  cp -R fixtures/audit-api "$sample/cart"
  patch="$PWD/cart.patch"
  (cd "$sample/cart" && git apply --check "$patch" && git apply "$patch")
  cart_challenge() {
    ./target/release/alchemi challenge "$sample/cart" --limit 16 --format html \
      --docker-socket "$ALCHEMI_DOCKER_SOCKET" --sandbox-image "$ALCHEMI_SANDBOX_IMAGE"
  }
  cart_challenge > original-tests.html || test "$?" -eq 1
  cp crates/alchemi-cli/tests/data/cart-http.test.mjs "$sample/cart/test/"
  cart_challenge > strengthened.html
)
```

With Node 24.24.0, all eight eligible mutation IDs matched across the two
reports. The original project tests detected three changes. Five survived,
including four that also failed HTTP assertions twice. The additional test
detected all eight and failed against the original broken cart. These are
fixture-specific results. Mutation detection measures a sample of behavior
and cannot prove that every possible regression is covered.
