# ADR 0219 — Offline organization triage

The scheduled checker keeps only a few test candidates per project.
Operators also need to find security and quality issues, see gaps and
apply a consistent gate across repositories without publishing reports.

## Decision

A read-only Node command consumes original static checker bundles. Reuse
the organization reader's evidence checks and agent brief's fixed advice.
Compare two operator-selected runs by organization, numeric repository
identity and increasing collection time. Group by rule, priority and
safe path. Keep every line occurrence, including duplicates. Measure
changes in group sizes. Never infer defect identity, verified fixes,
Git ancestry or execution from counts. Withhold comparisons across gaps.
The decision, scope and dashboard come from one projection.

Private create-only files avoid a shared service, another identity
provider and a database migration. A live dashboard would need access
control and per-project isolation. Reading the queue alone would omit
security findings. This design trades live updates for a portable report.
Only a trusted operator may read the entire organization. Keep policy
and both input directories outside the project under review. Existing
checker JSON, exit codes and scheduled publication remain unchanged.

## Verification and rollback

Run make check-github-org, the full profile and the keyboard, offline and
small-screen checks in docs/triage.md. Exercise missing and replaced
repositories, changed lines, incomplete inputs, sensitive strings and
mixed outcomes. Stop generating the optional report to roll back.
