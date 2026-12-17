# 0040. Check pull requests without release authority

Engineering decision for P1.1. See the [0.1.0 owner packet](../release-0.1.0.md)
for the human decision, responsibilities and remaining release gates.

## Decision

Run [Alchemi / Rust and CLI package](../../.github/workflows/check.yml) on pull
request open, synchronize and reopen events, merge groups and pushes to main.
There are no path filters. The job runs on a disposable GitHub-hosted Ubuntu
runner. Rustup reads the pinned toolchain and components. Run `make check`
against the lockfile, then `make check-package`. Limit the job to 20 minutes
and supersede outdated runs on the same PR. GitHub may require approval for
fork workflows. Branch protection and merge rules belong to the maintainers.

The sole external action is [actions/checkout v6.1.0](https://github.com/actions/checkout/tree/d23441a48e516b6c34aea4fa41551a30e30af803)
([MIT](https://github.com/actions/checkout/blob/d23441a48e516b6c34aea4fa41551a30e30af803/LICENSE)).
It provides the proposed Git revision and is pinned by commit. The job requests
read-only contents, disables checkout credential persistence and has no secret
inputs, shared build cache, signing authority or upload step. It never publishes
review comments or merges code.

Use `pull_request` for untrusted PR builds. A privileged target-branch job would
risk mixing repository write authority with code under review. Keeping this job
on a disposable runner also avoids exposing a developer's persistent machine.
See [GitHub's workflow guidance](https://docs.github.com/en/actions/reference/security/secure-use).
Installing a new workflow is a separate operation from requiring its check in a
ruleset. Review changes to CI, build scripts and the toolchain independently.

## Threat model for the current implementation

Protect the host and local daemon, private source, user data in examples and
browser sessions, model and forge credentials, review integrity and release
artifacts. A contributor controls the repository under review. An imported
report, an agent tool call or a test process may also be wrong or malicious.
Treat their content as data. A test passing does not establish author intent.

| Boundary | What crosses it | Controls and remaining exposure |
| --- | --- | --- |
| Source tree to CLI | File names, project configuration and bytes | Use trusted Git configuration, Git executable, environment and stable local objects. Review reads bounded blobs and verifies revisions again. The working tree may change during inspection. Ignored and unsupported files can evade analysis. See [0038](0038-local-git-review.md) and [0039](0039-pull-request-feedback.md). |
| Imports and compiler to CLI | Local diagnostics, paths and source locations | External reports stay offline. Source matching and hashes cannot authenticate the producer. Only select an operator-trusted TypeScript compiler and configuration for host diagnostics. Use static scan alone when that trust is absent. See [0002](0002-external-diagnostics.md) and [0023](0023-sarif-integrity.md). |
| Agent to stdio MCP | Tool arguments, identifiers and proposed edits | Startup fixes repository, runner and independent contracts. Recheck identities before accepting repairs. Keep expected answers outside candidate control. The agent client sees returned metadata and can retain it. See [0003](0003-stdio-mcp.md) and [0007](0007-verified-repairs.md). |
| Host to runtime | A bounded snapshot on stdin, plus only the inputs needed for that stage | Only opt-in execution. The operator trusts the installed Docker CLI, local socket, engine and immutable image. Project code sees the supplied files, including any embedded secrets. Never include secrets in a snapshot. See [0004](0004-npm-sandbox.md) and [0005](0005-repository-audit.md). |
| Runtime to host | Bounded results from the fixed harness | Separate stages, time limits and fresh containers limit interference. Keep expectations on the host. Missing evidence cannot establish a pass. Test names and counts cannot prove assertion quality. Timing results depend on the machine. See [0020](0020-node-test-collection.md). |
| Browser to report | Check results, metrics and paths | Pages and temporary profiles stay in the isolated runner. Omit entered values and raw page text. Filenames, IDs and aggregate measurements may still be sensitive. See [0006](0006-browser-journeys.md) and [0036](0036-browser-restart.md). |
| Report to reviewer or forge | Local JSON, HTML, SARIF or an optional Markdown summary | Inspect metadata, patches and exports before sharing. Only the separate publisher with explicit opt-in contacts GitHub. Its user token has broader rights than editing one comment. Use a dedicated account and serialize jobs. A concurrent push can stale a comment. |
| Contributions to Alchemi itself | PR source, dependency manifests, tests and build instructions | The CI runner executes the proposed Rust build and tests. The runner has network access for dependencies. A green check can reflect altered tests. Review changes to the verification code, then rebuild from approved source in a separate trusted environment before release. |

[Runtime launch policy](../../crates/alchemi-cli/src/sandbox.rs) uses no host
mount, no Docker socket in the container, no external network, no automatic
pulls, a non-root user, a read-only root filesystem and bounded temporary
storage, CPU, memory and process counts. Browser and API checks may use isolated
loopback. There is no host execution fallback. The host kernel and engine remain
trusted. Treat [control of the Docker daemon](https://docs.docker.com/engine/security/)
as a sensitive privilege. Use a dedicated isolated environment for untrusted
workloads. Host compromise, malicious toolchains and compromised images are
outside these guarantees.

## Data handling and incident response

- Keep contracts, review output, patches, MCP transcripts and local evidence
  under the operator's access controls. Reports can include relative paths,
  symbol names, numeric diagnostics, commit IDs and digests. Source hashes are
  identifiers, not signatures. No model connection or telemetry is required.
- The CLI does not manage client logs, CI retention or published comments.
  Before operating on private repositories, a human must designate data owners,
  permitted recipients, retention limits, deletion procedures and an incident
  contact. See the [project policy](../release-0.1.0.md#boundaries-and-privacy) for Alchemi's own records.
- On suspected exposure, stop the job and disable the affected integration.
  Notify the designated owner privately. Have an authorized operator revoke the
  affected credentials and isolate the runner. Preserve restricted evidence,
  including involved revisions and image IDs. Avoid copying sensitive output
  into public issues. Require a reviewed recovery and a clean rerun.
- A release needs human review of this model and the [release plan](../release.md).
  Revisit the boundaries for any new execution backend, network integration,
  persistent service, model provider, signing identity or permission change.

## Verification and reversal

Run `actionlint`, `zizmor --offline .github/workflows/check.yml`,
`./.agents/bin/eng audit-actions`, `make check`, `make check-package`
and the full Invincible profile. Confirm the job on the actual PR revision.
The job also exercises simulated CI and organization review fixtures and
[Arena](0065-arena-repairs.md). For Arena it pulls digest-pinned Node and
Python images and uses the disposable runner's Docker daemon for embedded
projects. Treat proposed job code as having full control of that runner.
Use no persistent host, shared daemon, secrets or privileged checkout.
The hosted job does not run the broader ignored Docker suites, MCP integration tests or
the full Invincible scanner profile. Run the relevant suites separately.

Revert the change through a reviewed PR if it must be withdrawn. Coordinate
required check names with the repository administrator first. No hosted
service, repository secret, signing key or persistent data store is installed.
