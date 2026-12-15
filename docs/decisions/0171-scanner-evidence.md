# ADR 0171 — Evidence for clean scanner runs

## Problem

A process can exit successfully without producing a report. A report
with no findings can also describe a failed scan or an empty selection.
Treating any of those outcomes as a clean scan hides gaps from agents
and reviewers.

## Semgrep imports

For both `scan` and `audit`, reject reported errors and skipped rules.
When `paths` is present it must contain a nonempty `scanned` array.
Normalize each path using the same rules as findings. Require unique
targets, check them against the local inventory before diff filtering
and require every finding to refer to a declared target. Checking a
clean target does not add it to the scan. Invalid input exits 2 without
a partial report. Existing minimal exports can omit `paths`. Even a
consistent target list cannot prove freshness or full project coverage.
The [local analyzer](0042-local-analyzers.md) still runs in isolation.

## Repository checks

In the installed engineering kit, require fresh regular JSON files for
Gitleaks, Semgrep and OSV-Scanner. Read zizmor JSON from the current
process. Reject missing reports, duplicate keys, invalid shapes,
timeouts and conflicting exit codes. Require Semgrep to name scanned
files. Check OSV for errors at the report, source and package levels.
Retry a recursive OSV walk with explicit lockfiles only on exit 128
with the no-source diagnostic and no output file. Give the retry its
own output path. Never replace an explicitly configured lockfile.

Required scanner errors block verification. An optional error leaves
that check unverified. Any counted findings still fail verification,
even when the scanner also reports an error. Process output and
scanner diagnostics stay in local logs. Use a fresh directory for
each `eng security --out` invocation.

## Verification and maintenance

Run `python3 -IB tools/test_scanner_evidence.py` with Python 3.9+
for deterministic scanner and gate controls. Run `eng security --require`
for installed scanners and `make check-analyzers` with the fixture
image for live analyzer checks. The kit change is local to this
repository. Reinstalling or upgrading the kit may replace
`.agents/lib/eng.py`. Keep the regression tests in `make check`
and check the replacement against them. Reverting this change restores
the previous acceptance rules. Preserve existing evidence and rerun
scans to obtain a new verdict.
