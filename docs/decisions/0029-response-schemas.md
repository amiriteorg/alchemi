# 0029. Verify JSON response constraints on the host

Accepted

## Context

An API example can disagree with its declared schema. A response can also
contain a changing ID alongside a fixed price. Comparing the entire response
to a recorded value would freeze both. The [shipping example](../../fixtures/reports/shipping-schema.openapi.json)
specifies the charge at four items and permits other quote details to vary.

## Decision

Extend [HTTP steps](0012-http-scenarios.md) with `expect.schema` for JSON
responses and [OpenAPI imports](0028-openapi-examples.md) with the response
media object's `schema`. Keep status, content type, schema and exact body
checks independent. If an exact example exists, require both checks. An
explicit `json: null` is an exact expectation. Omission allows any value
that satisfies the schema. Keep 204, 205 and 304 bodyless.

A single numeric response status with a schema and no response example
applies to every request example. Several status codes still require
unambiguous example pairing. Never infer inputs from request schemas.
Reject duplicate object keys when reading documents, contracts and responses.
A malformed JSON body fails the JSON checks on a completed exchange.

Validate examples and normalize rules before replay. Preserve unsupported
OpenAPI operations, contradictory examples and ambiguous pairings as
unverified gaps. Reject an invalid manual contract with exit 2. A completed
exchange violating its schema fails the requirement. Static previews and
incomplete exchanges cannot establish conformance.

## Supported rules

Use a bounded subset of [OpenAPI 3.1](https://spec.openapis.org/oas/v3.1.1.html),
[JSON Schema validation](https://json-schema.org/draft/2020-12/json-schema-validation)
and [applicator keywords](https://json-schema.org/draft/2020-12/json-schema-core).
Standalone rules use the same subset without references.

- Require an explicit type. Allow object, array, string, boolean, number,
  integer, null or one non-null type paired with null. Support scalar
  `const` and nonempty `enum` with distinct scalar choices.
- Objects support `properties`, `required`, boolean `additionalProperties`,
  `minProperties` and `maxProperties`. Arrays support an `items` schema,
  `minItems` and `maxItems`. String `minLength` and `maxLength` count
  Unicode scalar values. Size bounds use unsigned integer literals.
- Numeric types support `minimum`, `maximum`, `exclusiveMinimum` and
  `exclusiveMaximum`. Use binary64 comparisons with magnitude below 2⁵³.
  Larger numbers fail numeric type checks. Decimals can round. Use
  integer minor units for precise price boundaries.
- For [OpenAPI 3.0](https://spec.openapis.org/oas/v3.0.4.html), require one
  non-null type. Translate `nullable` and boolean exclusive flags alongside
  their numeric bounds. Require array items and omit support for `const`.
- Ignore `title`, `description`, `example`, `examples`, `default` and
  `deprecated` within schemas. Reject unknown keywords, including
  combinators, patterns and formats. Declaring a document dialect or a
  schema dialect is unsupported.
- Only resolve local `#/components/schemas/NAME` references without
  siblings. Limit each expanded rule to 128 nodes, 12 levels below the
  root including reference hops, and 8192 normalized JSON bytes.
  Limit property maps, required lists and enums to 64 entries each.
  Names and scalar string choices may use up to 256 UTF-8 bytes.
  Existing scenario and document limits also apply.

The adapter checks direct contradictions such as impossible integer bounds
and disallowed required fields. This is a conservative subset. Full document
validation and proof that every schema has a possible value are out of scope.

## Evidence and follow-up checks

The runner gets only the existing request data. The CLI retains constraints,
expected answers and comparisons. A step with a schema adds `schemaCheck`
with `status`, an `exact` flag and an optional first `violation`. Use a fixed
keyword and a path of one-based positions. Count `property` in sorted schema
key order, `required` in the required list and `item` in response array order.
A root violation has an empty path. Invalid JSON uses `invalidJson`.
Omit response values and field names from these diagnostics. Keep drafts
private because they contain the expanded rules.

OpenAPI entries count planned `schemaChecks` when present. MCP validates the
count, step status, violation and mismatch consistency. Challenges and repairs
use the same audit and snapshot checks. Skip generated snapshot tests for
scenarios with any schema-only response. Generating one requires exact JSON
or an empty body at every step and the existing assertion controls.

Run `cargo test --locked -p alchemi-cli --test schemas`, `make check-schemas`,
`make check-api`, `make check-openapi` and `make check-browser`. The live
tests cover Node, WSGI, stdio, repairs, assertion controls and the offline
report. No additional dependency is required.
