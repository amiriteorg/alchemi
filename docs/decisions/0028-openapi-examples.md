# 0028. Check explicit OpenAPI examples against local handlers

Accepted

## Context

The [shipping handler](../../fixtures/shipping-node/src/quote.mjs) returns the
right status and the wrong body at a documented free-shipping boundary. The
project's tests miss it. The [OpenAPI document](../../fixtures/reports/shipping.openapi.json)
contains concrete requests and responses. A second hand-written copy of each
example would introduce another place for them to drift.

## Decision

Use `--openapi FILE --handler MODULE:EXPORT` to append HTTP requirements to
the selected contract. Keep the existing contract version. A standalone
document selects the runtime from the local handler. An existing contract's
runtime must agree. Old contracts and reports without this option retain
their previous shape and snapshot identity.

Read a local UTF-8 JSON file up to 2 MiB. The adapter parses the
[OpenAPI 3.0](https://spec.openapis.org/oas/v3.0.4.html) or
[3.1](https://spec.openapis.org/oas/v3.1.1.html) `paths` object, recording the
line of each operation key. Reject duplicate keys anywhere, unreadable
documents, empty path items, unrecognized path item fields and ambiguous
path references. Do not fetch anything or use server URLs. The user's
handler determines the target. All traffic stays on the disposable
runner's loopback interface.

### Pairing rules

1. Examine GET, PUT, POST, PATCH and DELETE operations. Use a single
   `application/json` media type when a body is present. Read literal
   `example` or named `examples` with inline `value`, including JSON null.
   Accept a single direct local component reference for a parameter,
   request body, response or example. Never load an external value.
2. Combine path and operation parameters. Require distinct name and
   location pairs. Use required simple path parameters and form query
   parameters with explicit string, number or boolean values. Percent
   encode the value as one component. Limit each operation to 32 parameters.
3. An unnamed input is shared across all requests. All named input sets
   must have identical keys. The union of response example keys across
   numeric status codes must match that set exactly, without duplicates.
   Without named inputs require one unnamed response example. One bodyless
   204, 205 or 304 response without content applies to all input examples.
   Matching by name and requiring exact example values are Alchemi policies.
4. Sort by path key, method and example name. Emit a distinct one-step
   [HTTP scenario](0012-http-scenarios.md) for each pair. Reject repeated
   request inputs within the operation. Count each scenario against the
   shared 32 execution slots and each operation against the 100 requirements.
   Existing request path, scenario size, response size and runtime limits apply.
5. Keep an unsupported or ambiguous operation as an unverified requirement
   with a fixed explanation. Never take a passing subset of its examples.
   This includes HEAD, OPTIONS, TRACE, callbacks, authenticated operations,
   unresolved parameters, missing examples and unmatched response variants.
   Other operations can still run. Invalid documents, conflicting generated
   IDs or contract-wide limit violations stop the import with exit 2.

### Evidence and follow-up checks

The audit's `openapi.entries` link each generated requirement to its one-based
path index, line, method, example count and optional gap. For instance,
`OAS-1-POST api 1 step 1` identifies the first request of the first path's POST.
Paths, example names, free-form descriptions, URLs and HTTP bodies stay out of
normal reports. The OpenAPI input identity hashes the original bytes and handler
selection. It participates in `snapshotId`. Recheck inputs before returning
results. Edits invalidate stale follow-up requests, including metadata changes.

MCP pins paths and the handler at startup alongside an external audit contract.
It validates the ordered operation links, handler, sample counts, methods,
outcomes and gaps. Repair, challenge and test generation use the merged
requirements and existing evidence gates. A gap prevents patch verification.
[HTTP comparison](0030-http-comparison.md) supports these inputs and requires every operation to have checks.

Use `--draft` to inspect concrete requests privately. This exports a standalone
contract and drops the document link. Keep it, expanded contracts and generated
tests private. A test patch can include inputs and observed output. The original
document and expected answers are excluded from runtime requests. Independently
check that the project itself does not contain copies of sensitive inputs.

### Limits

[ADR 0029](0029-response-schemas.md) extends the pairing rules to check
declared response schemas and allow a single schema response without
an exact example. Full schema conformance, server base paths, webhooks,
authorization, full route discovery, live deployments and YAML parsing are
outside this check. Use explicit stateful scenarios for multi-request flows.
A successful audit cannot establish correctness for all possible requests.

Run `cargo test --locked -p alchemi-cli --test openapi`, `make check-openapi`,
`make check-api` and `make check-browser`. The fixtures cover a missed boundary,
a passing WSGI implementation, ambiguous examples, unsupported operations,
stale snapshots, verified repairs and a generated test with assertion controls.
