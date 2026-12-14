# ADR 0076 — Let agents check scheduled page results

## Context

The [page worker](0075-scheduled-pages.md) rotates a private report.
The [MCP agent](0074-render-inbox.md) uses an independently pinned copy.
Agents need to discover new runs without acquiring permission to change
that pin or choose a generator.

## Publication

Keep the original report bytes at
`~/.local/share/alchemi-render/OWNER/NAME.json`. Store the job's existing
version 1 summary in `status/NAME.json` under that owner directory.
Use a subdirectory so a repository name ending in .status cannot
collide with another project's report.

Hold the existing per-project lock. Publish a running status first.
Use private temporary files and rename each into place. On a conclusive
run publish the report before the status containing its SHA-256.
A failed run replaces both with an unverified marker. An interruption
can leave a running marker or unmatched pair. Check the job log and
active processes before recovering an abandoned lock. Never synthesize
a successful status from an orphaned report.

## Reader

Use [the CLI guide](../../README.md#check-for-a-newer-page-report).
Fetch the status, then the original bytes for conclusive results. Each
read is bounded to 64 KiB. Match owner and project, the report digest,
full commit, plan digest, verdict, counts and stable visit evidence.
Reject mixed pairs. Check clocks and working changes as for scheduled
contract tests. An explicit repository skips local checkout comparison.
An unverified status needs no second read.

The worker and transport are trusted. A digest identifies bytes and
does not authenticate a worker. The reader reports only a bounded
summary. Keep issue prose, rule names, assertion targets and file paths
out of the results. An optional digest comparison gives the agent a
reason to ask for review. Even two successful replays can differ in
timings. No comparison updates the MCP configuration or proves a change.

## Compatibility and rollback

Older readers can still read static findings and contract tests.
An older producer has no status file, so upgrade the worker and wait
for its next run before enabling the new command. Stop using the flag
before reverting the worker. Archive the private status directory
when reverting. The existing pinned MCP report remains independent.

Run the ADR 0064 suites with `ALCHEMI_RENDER_RUNTIME=1` and
`make check-render`. Check a passing page, a repeated failure, plan
drift, incomplete runs, digest mismatch, checkout changes, stale
records, mixed attempts and a private export.
