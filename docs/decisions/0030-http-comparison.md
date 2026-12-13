# 0030 · Compare ordered HTTP responses across project snapshots

Accepted

## Context

The [quote rewrite](../../fixtures/rewrite-quote) calculates the same price as
its reference. The POST saves the quote. Both GET responses meet the schema
but only the reference includes the currency. A compatibility review needs
evidence of that change even if the contract allows it.

## Decision

Extend [behavior comparison](0015-behavior-comparison.md) with an opt-in
`--api` flag. The existing function-only invocation, JSON output and snapshot
algorithm remain available. Add `--openapi FILE --handler MODULE:EXPORT`
as another way to enable HTTP comparison. Require complete
[operation pairing](0028-openapi-examples.md) and a shared set of runtime
inputs. Use the reference contract by default. A standalone OpenAPI file also
works for projects without a contract. Reject mismatched contracts, stale
snapshots, an empty HTTP selection and unsupported OpenAPI operations before
execution. Use `audit` to locate document gaps.

1. Keep the two directories disjoint. Load each snapshot with the same
   operator-selected inputs. Recheck both before returning results. Include
   the OpenAPI input identity in the comparison. No network lookup or
   application server on the host is involved.
2. Run every [scenario](0012-http-scenarios.md) twice per project. Keep the
   request order and share state within each run. Each container sees only
   its own project and the requests. The host checks expected answers and
   [response schemas](0029-response-schemas.md). Never generate request
   variants. Existing execution slot, payload and isolation limits apply.
3. For each response check the status code, whether the media type is
   accepted for JSON when required, and the complete body. Use the function
   comparator's JSON equality and safe numeric range. Ignore object key
   order, insignificant JSON whitespace, media type parameters and elapsed
   time. If parsing fails, require byte equality of the decoded UTF-8 body
   across repeats. Unavailable bodies and parsed numbers outside the safe
   range cannot establish a match.
4. An unavailable or inconsistent exchange invalidates the entire sequence
   on that side. A reference contract violation or a candidate mismatch
   with a 5xx response also makes the whole sequence inconclusive. This
   prevents subsequent reads of unreliable state from earning credit.
   Refuse a reported change between identical snapshots.
5. For comparable responses report the first difference in status, media
   acceptance or body. Distinguish added, removed and replaced top-level
   fields, array length changes, JSON type changes and other value changes.
   A changed response may meet the schema. Review client expectations before
   making a previously optional property mandatory.

## Evidence

When enabled, add an ordered `http` array to version 1 comparison reports.
Use one-based scenario and step positions within each requirement, the local
handler, method, expected status and JSON expectation flag. Each side
reports a state and a status code when repeatable. `passed` and `conflict`
describe agreement with the shared contract. `unavailable` and `unstable`
carry no status. A null comparison means the sequence is inconclusive.

`summary.requests` counts HTTP steps. Seeds and generated inputs still count
only function calls. Matched, changed and inconclusive totals cover both.
Incomplete evidence wins over changes. Only matching behavior can enter
[workload timing](0019-performance-comparison.md). HTTP latency is outside
this comparison. Keep request paths, field names, bodies and body hashes
out of comparison evidence. Disable `--format spec` for HTTP comparisons
to avoid freezing observations allowed to vary.

MCP requires operator startup options `--compare-api` and `--compare-against`
with the existing execution settings. The client supplies only the latest
passing candidate audit snapshot. Validate each ordered step against that
audit, recompute sequence eligibility, counts and verdict, and reject
unexpected HTTP evidence when disabled. The reference is read at comparison
time. Use both snapshot IDs to pin a CLI replay.

## Verification

Run `cargo test --locked -p alchemi-cli --test http_compare` and
`make check-http-compare` with the Node, Python and browser images, local
socket and locked MCP packages. Run the existing comparison, HTTP, schema,
OpenAPI, browser and MCP checks too. No additional dependencies are required.
