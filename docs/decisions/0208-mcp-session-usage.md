# ADR 0208 — Count tool requests in one local agent session

A developer checking an agent's work may want to know whether the
agent requested a test challenge or a repair check at all. The count
cannot establish that a check ran, that it passed or who made a request.
Use the underlying report to judge each claim.

## Scope and trust

The operator starts the stdio server with `--session-usage`, directly
or through [agent setup](0144-agent-setup.md). With this flag, setup
checks the new tool against the server's own advertised tools and
requires zero requests before probing the project. Its process exits
before a client starts the configured server. The default configuration
and tool list stay unchanged.

Keep a counter per registered tool, including zeroes. The pinned SDK
chains the transport callback before dispatching requests. Count decoded
`tools/call` requests with a string name and an ID at that boundary, even
if argument validation fails, the request is cancelled or the server
refuses it. Exclude the report itself, notifications and discovery.
A client can inflate counts, and a shared process combines all callers.

Only trusted registrations define row names. A single `unavailable`
counter covers unknown and disabled tools, so arbitrary client names
cannot expand the map or enter the report. The counters retain no request
IDs, arguments, timestamps, responses, handoff data or repository names.
Keep no usage file, network endpoint or process-wide history across
restarts. The client can retain any response it receives.

The read-only `alchemi_session_usage` tool returns sorted rows in a
separate report. Reading it never calls the CLI, updates cached findings
or changes execution permissions, verdicts or proof. In particular a
refused repair request increments its counter while leaving the repair
unverified.

## Verification and rollback

Run `make check-mcp` and `make check-challenge` with the Node fixture
image and Docker socket. Exercise setup, default discovery, bad requests,
cache preservation, process isolation and a real sandbox challenge.
Repeat the stdio tests on SDK upgrades to check the callback order.
Omit the flag and restart the server to remove the report and counters.
