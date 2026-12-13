# 0023. Match SARIF artifacts to the checkout

Accepted

## Context

The [review ID](0017-review-inputs.md) detects changes after import. It cannot
tell whether a first import already describes an older file. Changing the
discount threshold in [review-pricing](../../fixtures/review-pricing)
leaves the reported line in range. A result list can also be empty while
a changed test or a new file needs review.

## Decision

Use the artifact table and hash dictionary in the
[SARIF 2.1.0 specification](https://docs.oasis-open.org/sarif/sarif/v2.1.0/os/sarif-v2.1.0-os.html).
Integrity is optional. Only a built-in SARIF scan can export hashes. The CLI
hashes the exact UTF-8 bytes passed to the syntax adapter, including line
endings, without the framing used for finding IDs. It rechecks the selected
files and bytes before emitting a nonempty manifest. A diff selects a subset.
An empty results array is valid. An empty selection cannot produce hashes.

With `--sarif-integrity listed`, every run must supply `artifacts`. Each
entry needs a local `location.uri` and a `hashes["sha-256"]` value of 64
hex digits. The adapter resolves each result's URI or zero-based artifact
index within the same run. If both are present they must agree. Index -1
means absent. Normalize local URIs once and reject duplicate paths within
a run. Reject conflicting hashes across runs and reports. The CLI requires
each path to be a visible regular file and compares its raw bytes, even for
locations outside a requested diff and files with no findings.

With `web`, each run must additionally list every visible file supported by
the web syntax adapter, including tests and at least one source or test.
Ignored files, build directories excluded by the inventory and symlinks are
outside this inventory. Python files and configuration can be listed but
are never implicitly required by this mode.

Across all inputs allow 4,096 artifact entries and 64 MiB of unique review
targets. Each report and target is limited to 2 MiB. Check the original
review inputs again before output. A mismatch fails with exit 2 and no
partial findings, trials or patch. Repeated reads assume a stable checkout
and provide no filesystem lock.

The scope, report bytes and referenced file contents contribute to the review
ID independently of the executable snapshot. Version 1 audit JSON optionally
adds `reviewInputs.sarifIntegrity`. Challenges retain the same summary
under `review`. Strengthening carries it on the before and after challenges. Counts describe runs, unique files and their
web subset. MCP accepts the policy only at startup and checks it against
the audit and follow-up evidence. Graphite reports keep the match status
visible while filtering findings. Source filters use normalized rule prefixes.
Printing includes the full list and expands review details.

## Limits and rollback

Neither a digest nor a shared line authenticates a tool, proves its coverage,
confirms a defect or changes a verdict. The scanner can omit checks and
anyone can fabricate a report. An exported manifest discloses paths and
digests that can identify known content. Ordinary audit evidence omits
individual hashes. Keep exports local and never attach current hashes to
old reports.

Omit both options to restore the previous URI-based import and hash-free
export. Generate a fresh review ID when changing scope. No migration or
new dependency is required.
