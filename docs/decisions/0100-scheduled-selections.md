# ADR 0100 — Schedule selected Python tests from a reviewed GitHub scan

## Decision

Reuse the [approved local selection](0097-agent-test-results.md) and
[scheduled job](0069-scheduled-contracts.md). A trusted operator can
supply `--selection` to the job for one public project and optionally
one [reviewed PR](0082-pr-contracts.md). Keep the static worker free of
Docker access. No agent or repository input can enable this job. The
operator installs the locked MCP dependencies and builds the CLI and
MCP together. The existing contract and render jobs work independently.

## Operator boundary

Pin the repository name, numeric ID, SHA-256 of a compact Docker report
from a reviewed commit, immutable image and local socket. Refuse mixed
modes. Use the private owner directory, pause control, per-result lock
and atomic replacement. Invalidate the previous result before processing.
Resolve the head from a completed scan no older than two hours. Require
the matching static brief. A PR also requires both static bundles, PR ID,
base, head and target. Recheck the scan after testing and reject rotation.

Fetch the approved commit and the reviewed revision by full SHA from
the configured public repository into a temporary Git repository. Disable
redirects, prompts, global Git settings, hooks from templates and lazy
fetches. Pass no token. Do not check out files. Validate the original
source snapshot and the requested test paths using the trusted CLI.
Repeat all selected files on the reviewed commit with the same input
manifest, framework, options, image and minimum collection. Preserve
two fresh offline guests per file. A changed fixture pin stops the run.
The approved Python paths can include new or changed code in the reviewed
tree, so use an isolated worker appropriate for untrusted PRs.

Keep the one MiB report limit and two MiB limit on the combined private
record. Log only status, counts and identifiers. Store the report, raw
CLI exit, approval digest, changed test paths, scope and timestamps
together. Retain the [privacy limits](0099-missing-test-inputs.md) on
missing inputs. A trusted operator controls the private directory and
transport. The result file is unsigned and must never come from the PR.

## Agent behavior

The optional `--inbox-selected` requires the existing inbox and approved
report flags. Require the exact repository, reviewed commit, brief
timestamp and matching PR scope. Reject stale or inconsistent records.
Validate both snapshots against local commits and repeat the same
report and scope checks used for a local recheck. Rebuild guidance from
fixed text. If any check fails, omit the selection and add a warning.
Leave existing static, contract and render results independent.

The scheduled verdict is `selected.behavior`. Per-file counts describe
the observed run. A changed selected test, different collection, skipped
tests or incomplete baseline comparison prevents a pass. Compare the
selected files directly in Git because editing an assertion can preserve
test IDs. This cannot detect all changes in shared helpers or establish
that the tests are adequate. A clean result covers only the selection.
Keep repair proof and full-suite verification independent.

## Verification and rollback

Run the 0064 and 0067 checks, `make check-python check-sandbox` and the
full profile. Exercise a fixed candidate, a weakened assertion, PR target
rotation, stale timestamps, changed approvals and missing inputs. Stop
the separate job and remove the optional inbox flag to roll back. No
migration or repository writes are required.
