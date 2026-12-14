# ADR 0058 — Reproduce a failed CI outcome locally

## Context

A failed check on a proposed change may already fail on the base, flip
between identical runs, or fail before any code under test runs. A CI log
alone provides weak evidence and can contain private project data.

## Decision

Use the SHA-256 digest of the exact [CI](0050-suggest-only-ci.md) `review.json`
as the run ID. Include it in the Markdown summary for nonzero exits with
a runtime comparison. Existing JSON, SARIF and CI exit codes are unchanged.
Operators must obtain the ID and artifact from a trusted run. A digest
establishes identity, not authorship. Read at most 16 MiB, reject duplicate
JSON keys, and require a blocked or incomplete version 1 committed comparison.

The CLI resolves the two full local commit IDs and reconstructs both audit
snapshot IDs using the original external contract, runtime image and backend.
Check each ID against the outer report and its nested comparison. Require the
selected check on both sides, with a failed or unverified head. Check the
artifact and contract again before returning evidence. No network lookup,
package installation, checkout or script execution on the host.

Repeat the selected [bisect check](0057-regression-bisect.md) twice per side.
Each attempt uses a fresh isolated runner stage. Report the two CI statuses,
commits, snapshot IDs, effective runtime input IDs and redacted attempts.
Require stable unskipped native test identities. Compare failure digests for
repeated native failures. Keep source, paths, function arguments, assertion
text, routes, page content, raw logs and test names out of the report.

| Verdict | Evidence |
| --- | --- |
| `regression` | Recorded pass then failure, reproduced twice on each side with different runtime inputs. |
| `existing-failure` | Both CI sides failed and all four attempts show the same failure signal and native failure set where applicable. |
| `flaky` | A recorded head failure passes on a comparable rerun, or repeated passing and failing sides have identical effective inputs. |
| `dependency` | The base case passes, the head yields no usable sample and restoring one deleted direct local import in memory makes the head pass twice. |
| `infrastructure` | Both recorded outcomes and fresh attempts lack usable evidence. Two independent synthetic calls in the same pinned runtime also fail to return a valid result. |
| `inconclusive` | Other evidence, including unstable failed sets, missing samples without confirming controls, and collection drift. |

Skip the infrastructure control if a selected entry point is absent. Empty
or skipped native collections do not imply an outage. The control checks the
language runtime, not every browser or test framework dependency. A healthy
control cannot rule out a stage-specific fault. Restoration applies only to
a single missing direct module in a call case. Exclude test paths, manifests,
entry point replacement and changes to other files. At most six attempts
are needed, though browser or scaling checks can use multiple guests.

## Consumers and limits

The diagnostic exits 0 for a classification and 2 for an inconclusive
result or invalid input. It never changes CI gates or quarantines a test.
Signals describe observed behavior. Matching output mismatch categories do
not prove a shared root cause. A flip can reflect timing or environmental
variation. Native suites evaluate the committed assertions on each side.
Use original test replay separately for changes to the assertions.

The opt-in MCP server fixes the report path, digest, contract and runner at
startup. Requests must match that digest and supply only a selected test
key. The server independently checks evidence consistency and exit status.
The CLI alone reads Git and the sealed inputs. Remove the startup flags to
disable the tool. No migration or external service is required.
