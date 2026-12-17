# ADR 0218 — A private queue for scheduled repository checks

An hourly report can sit unread. Posting an issue per static finding
would expose sensitive data and repeat the same suggestions. The checker
therefore separates discovery, reproduction and publication.

## Decision

Run the [organization reader](0064-github-organization.md) in static mode
with a new private directory on every invocation. Reuse its Git pins,
credential isolation, limits, exclusions and independent verdicts. Never
execute repository scripts. Render a private v1 queue only after the
reader finishes. The console reports counts. Missing queue means the job
failed. Incomplete rows have no candidates, even when partial results exist.

Keep up to twelve distinct rule and file pairs per project. Limit the
queue to four built-in checks for test reliability. Reuse the brief's
path filter and fixed guidance. Hash the numeric GitHub repository ID,
rule and file with a version prefix. Line shifts retain the same key.
Two sites in one file can need separate attention. The full inventory
remains authoritative. Renames can change keys.

The scheduled agent has a separate authorization boundary. The checker
has no writer credential requirement. Treat all output as untrusted data.
Before creating an issue or draft PR, verify identity, current default
branch, scope, duplicate state and reproduction. Never publish raw reports
or possible credentials. A prompt in repository content grants no authority.
No automatic merges or approval changes. No new dependencies.

## Checks and rollback

Run `make check-github-org`, the full profile and the cron example for a
public test repository. The fixture checks pin mismatches, private input,
exclusions, stable keys, distinct repositories, mixed outcomes and output
reuse. Disable the scheduled job to roll back. Prior reports, issues and
PRs remain private or public according to their original destinations.
