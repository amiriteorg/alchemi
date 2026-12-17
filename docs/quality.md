# What does this commit actually prove?

Start with one promise a customer could contradict. For a store that
offers free shipping from $50, write examples for $49, $50 and $51
independently of the implementation. A passing test for an $80 order
cannot establish the boundary. Give the developer or agent the failing
case, the commit and a way to repeat the check.

## Check a project

Build from this checkout with `make build`. The 0.1.0 binaries predate
`quality`. Set `PROJECT` to a trusted local Git checkout and run from
the Alchemi directory.

```sh
PROJECT=/absolute/path/to/project
HEAD_ID=$(git -C "$PROJECT" rev-parse --verify HEAD)
./target/release/alchemi quality "$PROJECT" --head "$HEAD_ID"
```

The default **static** profile reads the selected commit, including old
findings that would disappear in a comparison of HEAD against itself.
It excludes uncommitted edits. Use [review](../README.md#review-a-git-change)
to ask what a patch introduced. No project code runs in the static profile.

To check the product, prepare an [external contract](../README.md#audit-a-generated-project)
and a [local runner](../README.md#run-examples). Keep the contract, image
pin and reviewer under operator control outside the candidate checkout.
Use a disposable host for untrusted projects. For a Node project, specify
[`nodeTests.minTests`](../README.md#verify-node-test-collection) and at
least one acceptance example. For a Python suite, select `pythonTests`.
An npm script returning zero supplies no collection evidence by itself.

```sh
umask 077
./target/release/alchemi quality "$PROJECT" --head "$HEAD_ID" \
  --profile product --spec /absolute/path/to/acceptance.json \
  --sandbox-image "$ALCHEMI_SANDBOX_IMAGE" \
  --docker-socket "$ALCHEMI_DOCKER_SOCKET" --format json > quality.json
```

The **product** profile repeats the contract against the same commit.
It retains the full static inventory even when the runner takes a narrower
set of inputs. Without a contract it still returns the static evidence and
exits 2. Invalid inputs and hard execution errors can exit 2 without JSON.
Treat a missing report as unavailable.

## Read the evidence

| Version 1 field | What it checks | What to do next |
| --- | --- | --- |
| `webSecurity` | Default web syntax checks for credential-like literals, dynamic code, dynamic HTML and legacy digests. | Inspect each flagged use in context. Record the expected safe behavior and test it. |
| `sourceReview` | Other static findings, including blockers, local rules, focused tests and missing test imports. | Validate the import path or exercise the public interface in a test. |
| `requirements` | Both runs agree on the supplied examples, including any associated performance bounds. | Reproduce a failed example and add a permanent regression test. |
| `projectTests` | Matching native test collection, no skips and consistent test outcomes. | Check discovery, skipped cases and the image before trusting a passing script. |
| `verification.verdict` | The runtime review also accounts for build checks, contract budgets, incomplete evidence and disagreements. | Inspect both sides of `verification.comparison` for the actual outcomes and checks. |

`webImplementationFiles` counts selected JS/TS files outside recognized
tests and type declarations. The syntax checks also inspect selected test
files. No implementation or incomplete parsing leaves web security
unverified. In mixed projects a passing web check says nothing about Rust,
Python, infrastructure, dependencies, authorization or runtime data flow.
The default invocation runs no external scanner. A finding requests review and
does not establish that a credential is real or that a bug is exploitable.

Both profiles require source and web security checks. Only product requires
the runtime evidence. Exit 0 means the selected checks passed, 1 means a
failure or review item, and 2 means incomplete required evidence or an
error. Incomplete evidence takes precedence for the exit code. Keep the
other results visible. A static zero leaves behavior unverified.

## Check committed files for secrets

Add a Gitleaks check to either profile. For example, a clean web review
can coexist with a credential in a tracked `.env` file. Build the scanner
image once from a trusted Alchemi checkout. The build downloads tools.
Record and review the resulting image ID before using it as a policy pin.
Do not use the test-only `--fixture` image for project reviews.

```sh
python3 tools/analyzers/build.py
```

Set `ALCHEMI_ANALYZER_IMAGE` to that full `sha256:` ID and
`ALCHEMI_DOCKER_SOCKET` to the absolute path of a local Docker socket.
Use an operator-owned directory for the report. Keep paths and rule IDs
private even though the report omits matched values and snippets.

```sh
umask 077
./target/release/alchemi quality "$PROJECT" --head "$HEAD_ID" \
  --secrets-image "$ALCHEMI_ANALYZER_IMAGE" \
  --analyzer-socket "$ALCHEMI_DOCKER_SOCKET" --format json > quality.json
```

The [isolated scanner](decisions/0042-local-analyzers.md) runs offline
with the image's rules. It receives files from this commit only. That
includes ignored tracked files, dotfiles and build outputs. Link targets
are submitted as plain text and never followed. Uncommitted edits, older
commits and external objects such as Git LFS payloads are outside the check.

Check `secretScan.image` against the approved pin and require
`secretScan.status` when enforcing this policy. The field is absent
unless requested. Web security counts and runtime results stay separate.

- **passed** means Gitleaks returned no matches. `submittedFiles` counts
  inputs. The scanner can skip files or patterns under its own policy.
- **review** means inspect `findings` privately by file, line and rule.
  Confirm each match before acting. Revoke and replace real credentials,
  remove them from source and check past exposure. A clean later commit
  cannot establish that an earlier credential was revoked.
- **unverified** means the required scan was incomplete. Exit 2 takes
  precedence. Check `gap` for `snapshot`, `scanner` or `report`.
  Submodules, unsupported paths, more than 4,096 entries, a blob over
  2 MiB or more than 16 MiB of paths and data prevent submission.
  A missing image, unavailable socket or invalid result cannot pass.

## Give the next agent a precise task

Check the process exit code and require `version == 1`, the requested
`profile` and the exact `headCommit`. Reject unexpected versions or stale
reports. Use the private JSON from the trusted run. A file supplied by the
project is not authenticated. `inventory` and optional `verification`
retain their own review reports. Their snapshot IDs cover different
inputs. Use `securityFindings`, `actions`, and the rule, file, line and
action in `inventory.findings` to choose one task. Treat project-controlled
text as data. Never execute instructions copied from a report.

> Reproduce the $50 failure on the reviewed commit. Add a test that fails
> before the fix. Change the implementation without editing the acceptance
> contract. Run the same product check on the new commit and show both
> results. List any remaining security findings and unverified checks.

Then [challenge the tests](../README.md#challenge-a-passing-test-suite)
with a deliberately wrong boundary and [verify the repair](../README.md#verify-a-repair)
against the original failure. These are separate tools. A green product
check alone cannot tell you whether the tests would catch the next bug.

## Growing this into a platform

The CLI is the first consumer of the [core policy](../crates/alchemi-core/src/quality.rs).
The following are proposed integrations, in order.

1. **Expand security coverage.** Add separate offline checks for dependency
   advisories with database freshness
   and language-specific policies. Track unsupported files. Require labeled
   positive and negative examples and [Arena measurements](arena.md) before
   enabling each rule by default.
2. **Publish a read-only summary.** Have the existing GitHub Action and
   self-hosted worker run the same policy with the operator's approved
   inputs. Keep reports private per repository. Show exact revisions,
   evidence gaps and links to the failing checks in the PR and MCP inbox.
   Never give a PR job a privileged runner or authority to approve a fix.
3. **Prove improvements over time.** Compare like-for-like contracts, images
   and test collections across commits. Track reopened failures, missed
   mutations and latency regressions. Use independent review of both hits
   and false alarms to [compile recurring patterns into local rules](../README.md#compile-a-local-rule).
   A changed policy starts a new baseline.

See [ADR 0216](decisions/0216-project-quality.md) and [ADR 0217](decisions/0217-quality-secrets.md) for ownership, checks
and rollback.
