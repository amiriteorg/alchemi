# ADR 0185 — Per-repository source growth budgets in CI

## Decision

An existing `testing.no-import` finding can persist across a large edit.
A diff with no new findings can therefore add substantial code that
reviewers want to inspect. Let the operator set either limit in a trusted
[CI](0050-suggest-only-ci.md) invocation. Leave both disabled by default.
The candidate checkout cannot choose or change these limits.

| Flag | What counts |
| --- | --- |
| `--max-source-growth-bytes` | Positive growth per path in web, Python, Rust and Swift source |
| `--max-unreached-growth-bytes` | Positive growth in web and Python source outside recognized test import paths |

Allow 0 through 67108864 bytes inclusive. A value equal to the limit is
within budget. Require a diff and reject combinations with nightly mode
or quarantine. The [Action](../../packages/alchemi-action/README.md)
uses the same names without the leading dashes and applies the limits
only to PR events. Preserve the existing publication and fork rules.
No project configuration, additional execution or hosted service is needed.

## Measurements

Compare the exact base and head chosen by the reviewer, including the
unique merge base when requested. Read regular blob sizes directly from
bounded Git listings. Use the existing web adapter extensions and
`.py`, `.rs` and `.swift`. Skip excluded directories, standard test paths
and files ending in `Tests.swift`. Additional test hints such as `e2e`
can inform the graph without exempting those paths from source size.
Retain the 20,000 file, 2 MiB per file and 64 MiB snapshot limits.
Additional sizes never expand the raw review or execution snapshots.
The ordinary review must still have supported inputs. A repository with
only Swift files and no matching static reviewer can fail before output.

Sum each head file's increase over the same base path, floored at zero.
Treat new paths, including renames, as entirely new. Deleting a file
cannot pay for an unrelated increase. This counts bytes including
comments and whitespace. It cannot detect equal-size rewrites, estimate
bundle size or establish a runtime regression.

For the second measure, reuse the two independently resolved import
graphs from the review. Count a module's bytes only when it has no
recognized test path in that snapshot. Subtract the corresponding base
value, again flooring each difference at zero. For example, an unchanged
900-byte module newly disconnected by an edited test contributes 900
bytes. A previously disconnected module growing from 900 to 950 bytes
contributes 50. Neither test names nor import edges prove execution or
assertion quality. Runtime loading, aliases and generated code can
escape the graph. Rust, Swift, test inputs and declarations do not
receive reachability estimates.

## Evidence and operator response

When enabled, add a version 1 `growth.json` with resolved commits, limits,
totals, contributing paths, status and raw and effective exit codes.
Each path carries `sourceBytes`, `unreachedBytes`, `lostTestPath` and a
nullable `reachedByTest`. Null means unavailable. The digest shows up to
five contributors. Keep artifacts private. Start with lost paths and
inspect the imports and relevant tests before deciding on a fix.

Preserve the raw `review.json`, SARIF and Action verdict. Return the raw
exit for `within` and at least 1 for `exceeded`. A parsing gap or absence
of eligible modules on both sides for a selected metric gives `incomplete`,
null totals and exit 2. Invalid inputs and unavailable Git data can stop
before artifacts exist. A raw exit of 2 always stays 2. Never infer a
runtime pass from a growth decision. The Action checks commit IDs, limits,
totals against the thresholds and exit codes before publishing feedback.

## Verification and rollback

Run the CLI review tests and ADR 0050 suites. Compare the original
review with and without limits on the same commits. Exercise lost
transitive paths, new growth in existing gaps, missing evidence, byte
boundaries, retrying a comment, forks and real isolated regressions.
Remove both flags or Action inputs to restore the previous interface.
No migration or repository rewrite is needed.
