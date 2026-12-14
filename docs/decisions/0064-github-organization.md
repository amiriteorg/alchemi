# ADR 0064 — Read-only organization review

## Context

Installing a workflow in each project makes it hard to evaluate the reviewer
before rollout. A self-hosted operator needs to inventory visible projects,
review selected commits with no repository writes, and distinguish a clean
static result from a passing application test.

## Decision

Use an opt-in [Node adapter](../../tools/github-org.mjs) beside a trusted
release build. This adds an operator command and a version 1 organization
summary. The Rust CLI, existing CI artifacts, Action, MCP and execution policy
are unchanged. It has no scheduler or credentials of its own.

- Read the [GitHub organization listing](https://docs.github.com/en/rest/repos/repos#list-organization-repositories)
  sorted by full name. Request 100 rows per page. Reject duplicate IDs, names
  and foreign owners. Bound discovery to 11 pages and 1,000 visible entries.
  Construct each API URL locally. Never follow pagination URLs or redirects.
  Each API read has a 20 second deadline and an 8 MiB limit. Retry once with
  jitter on 502, 503 or 504 without Retry-After. A failed discovery aborts.
- A listing describes what the caller can see. GitHub may omit inaccessible
  projects and pagination is not an atomic snapshot. Prefer a named list to
  detect lost access. Exclude forks, archived and disabled projects from
  automatic selection. Named exclusions and missing names are incomplete.
  Reject an empty selection or more than 50 targets before fetching commits.
- Resolve the first commit on the default branch by repository ID. The
  [transport](../../crates/alchemi-cli/github-snapshot.mjs) fetches only
  that commit and its tree into a new temporary Git repository. The Git
  endpoint is derived from the validated owner and name. The API and Git
  transport use the same optional read-only credential. Git receives the
  header through process configuration, never an argument, remote URL or
  file. Disable inherited Git configuration, templates, redirects, tags,
  submodules and interactive prompts. No checkout or working-tree scripts.
  A report describes the recorded SHA even if the branch subsequently moves.
- Invoke the trusted CLI on that SHA using [nightly CI](0050-suggest-only-ci.md).
  The reviewer has no token, network remote or inherited Git overrides. Process
  one repository at a time. Allow ten seconds to initialize Git, two minutes
  each for fetch and static review, or fifteen minutes for isolated review.
  A deadline terminates the child process group. Remove temporary Git data
  on normal completion and handled errors. Use a disposable runner with a
  disk quota and outer job timeout. A shallow fetch still includes binaries.
  After a crash discard scratch storage and any incomplete output.
- Only a named selection can request execution. Require an absolute trusted
  contract directory, pinned image and absolute local socket together. The
  exact repository name selects a regular NAME.json file. The contract is
  independent of the reviewed tree. No fallback if a contract is missing.
  Both guest runs and proof decisions stay in the CLI. Group projects by
  compatible runtime image. The operator owns credentials, contracts, image,
  access to private output, log retention and cleanup.

## Contract

List mode emits JSON with version, org and visible repository metadata.
Review mode creates a new private directory with one repo-ID subdirectory
per produced bundle. Check both JSON and SARIF revisions, scope, verdict,
behavior and finding count, the process exit, the runtime image when used
and the presence and size of each artifact. A mismatch cannot pass.
Read the final summary only after process exit. Missing summary means
incomplete evidence. A failed run can leave partial files.

The Markdown digest links to individual reports and ranks up to ten rule
IDs by blockers, affected repository count and total findings. Counts
include fixture code. JSON includes version, org, selection, visible count,
automatic exclusions, repositories, priorities and exitCode. Each row has
name, verdict, behavior, the known head and either an error stage or counts,
rule breakdown and relative digest path. Failure stages identify missing
access, exclusions, contract, revision, initialization, download, snapshot
or CI bundle errors. Inspect the CLI separately on a trusted local copy if
needed. Avoid forwarding raw error output or private report data.

Exit 2 takes precedence over 1 and 0. Continue past a single failed repository.
Exit 1 means at least one review or blocker and no incomplete rows. Exit 0
covers the selected inputs only. Static behavior remains unverified.

## Verification and rollback

Use make check-github-org-runtime with the local Node image and socket.
The tests substitute GitHub metadata and a local transport for the remote,
exercise actual shallow Git fetch and the release binary, and reproduce
the shipping fixture failure in two guests. Check a public repository
separately. Set ALCHEMI_PAUSED=true to stop future invocations. Remove the
operator job to roll back. No GitHub resource or database migration is needed.
