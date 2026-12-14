# ADR 0067 — Autopilot in a coding agent session

## Context

An [Autopilot](0066-autopilot.md) scan describes a default branch commit.
A coding agent may be several commits ahead or have local changes. It
needs to see which issues the current work introduces and what to test.
The operator can provide a single private report without granting the
agent access to the worker or unrelated projects.

## Decision

Enable the zero-argument `alchemi_inbox` tool and MCP session instructions
only when both `--inbox` and `--inbox-repo` are configured. The operator
selects the trusted checkout and the matching external file. Require a
regular file outside the checkout, limited to 64 KiB. A directory such
as the worker's rotating `latest` link may resolve to a different
directory on the next request. Reject a symlink at the final component.
The operator controls the parent directories. The brief is unsigned.
Matching repository names and locally available commits are consistency
checks. They do not authenticate the producer.

Accept version 1 briefs or JSON exports from the standalone reader.
Discard previously computed checkout warnings and regenerate suggestions
from the shared local advice table. Mark stale or incomplete context
explicitly. Treat paths, rule IDs and metadata as untrusted. Never pass
report prose, source, environment credentials, commands or patches to the
client. As with other [MCP tools](0003-stdio-mcp.md), the client may
forward finding locations and test paths to a model.

Use the existing Rust CLI static review with the exact reviewed SHA as
base. Verify the resulting revision, snapshot relationship, verdict and
exit code. Reject missing commits and malformed input. Never fall back
to HEAD. Keep runtime settings out of this invocation, even if a separate
review contract is configured. The historical tasks and local delta are
independent. A static comparison cannot verify remediation or runtime
behavior. Read the file and compute the comparison again on every call.

## Verification and rollback

Run the MCP client tests, GitHub organization runtime suite, review, CI
and GitHub review suites. Include changes after the first request,
expired reports, mismatched owners, unsupported paths, unavailable Git
objects and injected prose. Remove both startup flags and restart the
client to return to the original tool list. No persisted state is added.
