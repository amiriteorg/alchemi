# 0122. Verify committed files with a fresh Python generator

## Decision

A CLI can print the right count while generating a broken asset. Check
the exact file set and bytes in addition to the exit status and streams.
Use an opt-in version 2 command contract and report. Version 1 Node plans,
fingerprints, receipts and comparisons retain their existing formats.

The [usage example](../../README.md#verify-generated-files) selects a
Python entry and a required generated.directory. The module and example
rules from [0119](0119-command-tests.md) apply with regular .py scripts
in place of Node modules. Supply any required sibling imports explicitly.
Use an operator-selected image with Python 3.13 or equivalent support.
No project installations, checkout mounts, shell commands or network access.

## Reference and scope

Read the named directory from the original commit with Git, including
tracked files ignored in the checkout. Accept only regular blobs and the
same relative path alphabet as command inputs. Allow up to 16 distinct
exact relative file exclusions, all present. Neither the directory nor
its children may be staged as modules, aliases or fixtures. Require 1–1024
remaining references, each at most 2 MiB, within the 64 MiB snapshot
budget. Include binary files verbatim. Ignore empty directories, timestamps
and executable bits when comparing generated files.

The plan binds the commit, image, contract bytes, selected scripts and
a sorted manifest of SHA-256 path and content digests. The guest sees only
one case's arguments, stdin, modules and fixtures. The pair fingerprint uses
a separate version tag. [Candidate scope](0121-command-comparison.md) still
requires the same complete Git tree except for edits to selected scripts.
Reject any attempt to change the answers together with the implementation.

## Evidence

Run the script from /work in two fresh standard Docker guests per case.
Keep the six-second child and ten-second stage deadlines and 64 KiB
combined stream limit. Inspect the final regular files under /work,
including extras outside the declared directory. Limit traversal to
4096 entries, 1024 outputs, 2 MiB per file and a 160 KiB reply. Links,
special files, altered or missing inputs, invalid replies and exceeded
limits leave the attempt incomplete. Each output contributes just its
path and content digests to the transient reply. Reject duplicate path
digests and compare both complete observations before computing drift.

A stable mismatch exits 1. Count absent paths as missing, new paths as
unexpected and existing paths with different bytes as changed. Missing
or inconsistent observations exit 2. File names, reference and output
digests and streams stay out of reports. The scheduled reader verifies
the plan, verdict, field order and count bounds before exposing advice.
Keep the original verdict separate from a regressing candidate.

This verifies reproducibility against reviewed references, including
newlines. It cannot establish the quality of the original artwork, detect
hard-coded results or attest to arbitrary code inside the guest. The
inventory covers final files in /work only. Use the same sandbox trust
assumptions as [0119](0119-command-tests.md).

## Verification and rollback

Run the suites in [0121](0121-command-comparison.md) with both Python
and Node images and ALCHEMI_GENERATOR_MCP=1, plus make check-python.
Stop the optional v2 jobs and remove the corresponding inbox arguments
to roll back. No repository migration or automatic reference update occurs.
