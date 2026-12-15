# Alchemi for GitHub Actions

Review a proposed Git commit against the unique merge base or inspect a
full snapshot on a schedule. The job reports up to ten annotations, a
Markdown summary, a verdict and a directory of local CI artifacts. The
reviewer can update one PR discussion comment. It has no code-writing
operation, model or paid service requirement.

## Install

Copy [example.yml](example.yml) to `.github/workflows/alchemi.yml` in
the project. The example uses read-only permissions. It checks PRs, runs
a daily inventory at 03:17 UTC, accepts manual runs and retains reports
for seven days. The optional `ALCHEMI_PAUSED` Actions variable stops
future reviews when set to `true`.

Use a fresh Linux runner with Git, Node 22 or later, rustup and a C
compiler. Check out the project at the workspace root with full history
and credential persistence disabled. Pin this action to a reviewed commit
of `amiriteorg/alchemi/packages/alchemi-action`. The default builds the
locked release CLI in the trusted action installation. The setup may
download Rust tools and dependencies. For offline analysis or faster
startup, supply a preinstalled matching executable with `binary`.

Keep the action, toolchain, Git metadata and workflow under trusted
control. Do not load a local action from the proposed checkout. Never use
`pull_request_target` to execute candidate code. Use disposable runners
without shared credentials for untrusted PRs. Job-level timeouts and
serialization per PR are required for predictable publication.

## Controls

| Input | Default | Effect |
| --- | --- | --- |
| `binary` | Build from pinned source | Absolute executable outside the project |
| `paused` | `false` | `true` stops before review or publication and fails the check |
| `publish` | `false` | Update one marked GitHub Actions bot comment for a same-repo PR |
| `token` | Empty | Supply the job token only for publication on GitHub.com |
| `max-reviews` | 20 | Allow 1–100 published summaries per PR, counted in the owned comment |
| `max-minutes` | 15 | Allow 1–30 minutes for the build, review and API calls |
| `max-annotations` | 10 | Show 1–10 findings on the current revision |
| `max-source-growth-bytes` | Empty | Limit the sum of positive byte increases per source path on PRs |
| `max-unreached-growth-bytes` | Empty | Limit added web and Python bytes outside recognized test import paths on PRs |
| `growth-test-hints` | `false` | Show indirect Python test references on PRs with an unreached growth limit |
| `spec`, `sandbox-image`, `sandbox-endpoint` | Empty | Supply all three to run isolated acceptance checks with a local Docker socket and pinned image |

Start with `contents: read`. To enable comments, grant the job
[`pull-requests: write`](https://docs.github.com/en/rest/issues/comments#create-an-issue-comment),
set `publish` to `true` and supply `token` from `github.token`. Keep write
access off for untrusted workflows. Forks, schedules and manual runs never
publish. Workflow attempts above three, bot triggers, duplicate ownership
markers, exhausted budgets and stale tips fail closed. Use a protected
repository or organization variable to control `paused`. Cancel running
jobs separately. Removing the marked comment resets its counter.

## Results

The job fails when review is needed, a regression blocks the change, or
evidence is incomplete. Read `verdict` and retain `directory` even on
failure when available. It contains `digest.md`, `review.json` and
`review.sarif`. Artifacts may disclose project paths, commit IDs, test
identifiers and findings. Keep retention short and control reader access.

For [source growth budgets](../../docs/decisions/0185-ci-growth.md), pin
an action revision that includes ADR 0185 and use a matching CLI.
The example reads `ALCHEMI_MAX_SOURCE_GROWTH_BYTES` and
`ALCHEMI_MAX_UNREACHED_GROWTH_BYTES` from Actions variables. To use
fixed settings, replace those two entries under `with`. Each accepts
a decimal integer from 0 to 67108864. Omit either to disable that limit.

```yaml
max-source-growth-bytes: '4096'
max-unreached-growth-bytes: '0'
```

Scheduled and manual inventories skip both limits. On a budgeted PR,
read the `growth` output (`within`, `exceeded` or `incomplete`) alongside
the original `verdict`. A PR can have no new findings and still exceed
the limit. The job summary and `growth.json` show both exit codes.

For [indirect test references](../../docs/decisions/0186-growth-test-hints.md),
use a matching Action and CLI that include ADR 0186. Set
`growth-test-hints: 'true'` alongside `max-unreached-growth-bytes`.
In the example, set the Actions variable `ALCHEMI_GROWTH_TEST_HINTS`
to `true` after configuring `ALCHEMI_MAX_UNREACHED_GROWTH_BYTES`.
Read `growth-tests.json` in the output directory for the test paths
and line numbers. The summary and optional comment show a sample.
Inspect the assertions and run the tests separately. The search
leaves the verdict and limits unchanged.

Only supported web and Python inputs are reviewed. Behavior is unverified
without an external contract. See [ADR 0050](../../docs/decisions/0050-suggest-only-ci.md)
for coverage and the difference between nightly and PR runs.
