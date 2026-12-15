# ADR 0144 — Test a project connection before generating MCP configuration

## Context

An agent can start local review with one checkout. A project handoff
also needs the correct origin, commit, generation and sometimes a separate
approved test report. A syntactically valid client configuration can still
point to a different project or omit the evidence its agent needs.

## Decision

Add an offline setup command in the trusted installation. Use the current
Node executable and its sibling built server. Accept a Git root and
optional absolute external paths. Never look for executable settings in
the project. Offer JSON for mcpServers clients or a Codex TOML fragment.
Keep client settings and project files untouched. Write only to stdout
or an explicitly selected new external file opened exclusively with mode
0600. Report setup failures on stderr with exit 2. A successful connection
returns 0 regardless of project findings.

Start the exact server through the existing SDK. Check that the advertised
tools are read-only and run a real diff for local setup. No socket,
candidate execution, token or network lookup is required. The probe
checks connectivity and does not prove a clean diff or a verified patch.

## Scoped evidence

For handoffs use the [standalone reader](0129-project-handoffs.md)
in isolated Python mode before and after the probe. Require a fresh,
matching project and checkout at the reviewed commit for setup. Accept
test failures, missed assertions, validated input drift and inconclusive
repeated tests. Refuse missing evidence. Read both MCP inbox and next
actions and check their identity against the project. Verify contract
failure counts, selection status or input drift, integration status
and challenge presence. An ordinary selection requires a separate
operator-provided report and SHA-256. Check the committed baseline via
the existing test results tool. Never obtain a launch approval from the
handoff. Do not copy the worker's plan, examples or runtime configuration.

Keep the supplied handoff path so an operator can replace a complete
external generation. Bind the name and numeric ID at setup. The optional
server flag `--handoff-id` adds an ID check to every handoff read,
including test input comparisons. Existing manual configurations can
omit it. The [MCP reader](0135-mcp-project-handoff.md) continues to
distinguish working changes after setup. It requires the reviewed commit
locally and does not query GitHub or pin a feature branch to that commit.
The operator must protect both the external directory and the client
configuration. Local Git metadata and a matching ID do not authenticate
the producer or establish the latest remote tip.

## Verification and rollback

Run the 0143 suites and the setup tests. Check a dirty project, failing
contracts, changed approvals, replacement IDs, stale handoffs, wrong
origins, changed commits, output links and collisions. Load generated
Codex fragments with an isolated client home. To roll back, remove the
generated entry or restore the prior manual launch arguments. No service,
migration or project change is required.
