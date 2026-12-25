# Alchemi roadmap

A maintainer should be able to answer four questions from one review.

1. Which repositories, commits and files did we actually check?
2. Which product requirement, safety property or performance budget is at risk?
3. Can someone reproduce the problem and hand it to an agent privately?
4. Which independent check failed before the change and passed after it?

This is a gap assessment against [main at 2c0be9a](https://github.com/amiriteorg/alchemi/tree/2c0be9a).
The [release notes](CHANGELOG.md) distinguish source changes from shipped features.
The gates below are proposed acceptance tests. A passing static review always leaves runtime behavior unverified.

## Where to start

**First, make missing work visible.** A scan can lose the same repository twice
and still report no change. The first implementation adds an optional
[required repository list and run age limit](docs/triage.md#require-repositories-and-a-fresh-run).
Next, record which files and analyzers ran on each commit. Then deliver one
private notification when a check first fails, goes stale or recovers.
This order lets operators distinguish a quiet day from a stopped scanner.

The reference workflows include [Greptile's related repository context](https://www.greptile.com/learning),
[CodeRabbit's line-linked review workspace](https://docs.coderabbit.ai/explain)
and [Snyk's code, package, container and infrastructure checks](https://docs.snyk.io/developer-tools/snyk-cli/getting-started-with-the-snyk-cli).
Keep the local reviewer usable without any of those services, an account, a model or a source upload.

## P0 · Trust the result

[Agent onboarding](docs/agent-flow.md) now connects task-start evidence
to a separate pre-PR review. Measure adoption per project and verify which
target branches actually require the independent PR check.

[Reviews recognize a finding across edits](docs/decisions/0231-finding-identity.md)
instead of counting them, and the [gate](docs/gate.md) exports its site with a
rule digest. The organization inbox still compares groups.

| Area and current limit | Next deliverable | Done when |
| --- | --- | --- |
| Organization coverage. [Triage](docs/triage.md) compares observed inventories. | Check an operator-owned list of numeric IDs, optional revisions and a time limit independently of history. | First-run omissions, same-name replacements, repeated omissions, revision mismatches and stale or future runs exit 2. Renames retain identity. |
| File and language coverage. [Snapshot limits](docs/decisions/0220-large-static-reviews.md) and parse gaps restrict what can be checked. | Emit per-language counts for eligible, checked, excluded, unsupported and failed files, plus required analyzer status. | Counts reconcile to a pinned Git tree. Unsupported-only, mixed, oversized and partially parsed fixtures cannot satisfy a required check. |
| Scheduled delivery. The [checker](docs/checker.md) produces a bounded queue. A missed run produces no queue. | Add an independent overdue check and private delivery receipts for new, recurring and resolved items. | Stop the worker for a cycle, restore it and replay duplicate events. Observe one outage and one recovery. Measure time to delivery. |
| Finding identity. Group counts can hide a replacement at a different site. | Compare stable sites with multiplicity, scanner version, rule digest, ancestry and scope. | Moving a line produces no duplicate. Swapping one finding for another surfaces the new site. A policy change starts a fresh baseline. |
| Installation and upgrades. The [private GitHub App](docs/github-app.md) now supports read-only onboarding in source. Live installation and upgrade trials remain open. | Verify version and permissions on a real installation and rehearse rollback. | A fresh Linux or macOS operator can verify the artifact, select repositories, reproduce a seeded finding, upgrade and roll back using published instructions. |
| Speed and scale. The [paired benchmark](docs/decisions/0223-paired-syntax.md) measures a small edit in generated projects. | Publish cold and warm timings, peak memory and bytes read for real small projects, monorepos and an organization batch. | Run 21 paired trials on pinned hosts. Compare p50 and p95 with identical reports. Investigate repeatable regressions over 10% before changing the baseline. |
| Review accuracy. [Arena](docs/arena.md) includes one independent Jest corpus and small local samples. | Extend independent positive and negative labels to each default rule, language and framework. Include missed defects from reviewed PRs. | Publish per-rule precision, recall, false positives per KLoC, sample sizes, misses and latency on held-out examples. Explain every changed label or baseline. |

## P1 · Catch consequential defects

Start with dependency advisories and a Rust application corpus. Both depend on
knowing which files and analyzers ran. Keep each analyzer optional until its
coverage and accuracy gates pass.

| Area and current limit | Next deliverable | Done when |
| --- | --- | --- |
| Dependency risk. [Imported npm findings](README.md#check-snyk-dependency-paths) depend on an external report. | Match Cargo, npm and Python lockfiles against a pinned offline advisory snapshot. Show transitive paths, fixed ranges and uncertainty about runtime use. | Direct, transitive, patched, withdrawn and aliased fixtures agree with labels. Missing or expired data never produces a clean dependency verdict. |
| Software supply chain. Release evidence covers Alchemi itself and [the images](docs/enclosing-vm.md#build-the-image) that hold it. | Inventory reviewed projects, emit a versioned SBOM, check license policy and provenance, and flag unpinned CI inputs. | Reconcile every supported lockfile entry, explain unresolved components and detect a changed artifact digest offline. |
| Application security. [Project checks](docs/quality.md) cover selected web patterns. | Trace input through calls and framework boundaries to sensitive operations. Model validation, authorization and tenant boundaries. | Labeled safe and unsafe pairs show the relevant path and guard. Unknown framework behavior stays explicit. No secret values enter reports. |
| Secret exposure. [Committed snapshot checks](docs/decisions/0217-quality-secrets.md) have strict size and input limits. | Add bounded history and large-tree coverage, redacted fingerprints and private rotation guidance. | Seed synthetic values in a deleted file, a rename and a split batch. Check deduplication, gaps and every export for leaks. |
| Infrastructure and images. Sandbox image pins protect test execution. | Review project Dockerfiles, image inventories, Kubernetes and Terraform configuration with offline policies. | Validate safe and unsafe fixtures without applying infrastructure or starting project images. Distinguish stale package data from configuration results. |
| Language depth. Web and Python review is broader than [Rust test checks](docs/decisions/0206-rust-early-success.md) and Apple-specific checks. | Extend Rust to production error paths and workspace features, then prioritize Go, JVM, Swift and other frameworks by unsupported file counts. | Each advertised capability has parser, cross-file, negative and Arena tests. Publish the exact syntax and build configurations covered. |
| Repository context. Imports and affected tests do not establish compatibility between services. | Map typed symbols, API schemas, database migrations and consumers across explicitly approved revisions. | A breaking provider edit identifies the pinned consumer and test. Missing access stays unknown. No unrelated repository appears in the handoff. |
| Product intent and test strength. [Contracts and challenges](docs/quality.md) need independent examples. | Trace requirements to executable cases and challenge boundary, negative, persistence, accessibility, concurrency and performance assumptions. | A deliberately wrong implementation passes the original suite and fails an independent case. Show skipped requirements and flaky trials separately. |
| Repair confidence. [Repair verification](README.md#verify-a-repair) works on selected inputs. | Turn reproduced failures into minimal draft patches with unchanged acceptance checks and isolated replay. | The original fails twice, the patch passes twice and adjacent tests still pass. Reject changed contracts, moved heads and unreviewed execution. |

### Experiment · Can a decision model choose a better next check?

The [specialist router](docs/decisions/0047-specialist-review.md) has four
tasks and two binary flags. A lookup table covers all 16 combinations.
Use that as a baseline before paying for inference.

Try a richer choice on **optional** checks. For a changed API handler,
should the next minute go to a permission-boundary case, a response
contract replay or a mutation challenge? Supply only approved categories
such as change type, affected-test count bucket, prior check outcome and
estimated cost. Include an abstain option. Required tests always run.

Replay labeled changes with the full set of outcomes hidden from the
selector. Compare fixed order, cheapest first and a version-pinned typed
decision model such as [Jev 1.16](https://vercel.com/changelog/typesafe-ais-jev-1-16-now-available-on-ai-gateway).
Hold out entire repositories. Measure confirmed failures found per minute,
time to first reproduction, missed failures at equal budget, abstentions
and inference overhead. Keep the model in shadow mode until it beats the
best baseline on held-out projects without increasing missed failures.
Recheck every model revision. Default to the local order on failure.
Keep source, identifiers and private evidence local. A recommendation
cannot suppress findings, change verdicts, authorize tests or publish.

## P2 · Operate across teams

| Area and current limit | Next deliverable | Done when |
| --- | --- | --- |
| PR and issue lifecycle. [Review summaries](packages/alchemi-action/README.md) and queue entries are separate. | Reconcile inline comments, owner routing, private issues and draft fixes across GitHub, GitLab and Forgejo. | Retries, force pushes, closure and reopening create no duplicates. Recheck permissions and head before every write. Sensitive evidence stays private. |
| Developer and agent experience. CLI, MCP, SARIF and the inbox expose different slices. | Provide one versioned finding reference with editor navigation, suggested action, evidence and a recheck command. | CLI, editor, agent and PR select the same site. A stale reference fails safely. An agent can read only its project. |
| Policy and feedback. [Local rules](README.md#compile-a-local-rule) and feedback need an adoption path. | Add scoped defaults, reviewed exceptions with owner and expiry, and replay against historical PRs before rollout. | A team can preview the impact, reverse a rule and audit a suppression. Feedback cannot silently erase evidence or relax a protected check. |
| Framework extensibility. Integrations have distinct report shapes and prerequisites. | Publish versioned adapter schemas, capability discovery and a conformance suite for third-party checks. | A fixture adapter works through CLI, CI and MCP. Malformed, partial and timed-out responses stay separate from findings and execution grants. |
| Reliability and privacy. A private HTML snapshot assumes one trusted operator. | Add bounded queues, backpressure, per-project access control, audit records, retention and restore procedures before offering shared access. | Exercise worker loss, expired credentials, rate limits, cross-project denial, deletion and backup restore. Export no source or identifiers in default telemetry. |
| Outcomes. Counts alone cannot prove better software. | Follow confirmed defects, false alarms, time to verification, reopened fixes and escaped regressions by comparable cohort. | Publish denominators and missing data. Require independent confirmation before recording a fix. Keep commit changes, policy changes and runtime results distinct. |

## How to advance a row

Open one focused change with a failing fixture, an architecture decision,
named checks and a rollback path. Link the evidence and mark whether the
work is available from source, released or running on an approved worker.
Promote only measured results. Keep review read-only by default and separate
permission to execute, publish, deploy or merge.
