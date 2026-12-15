# ADR 0157 — Local image inventory and recovery

## Decision

An operator can check the image IDs in a [monitor plan](0155-project-watch.md)
before startup. The foreground and service monitors also check after active
work. The worker uses one bounded Docker image listing per sample with
the configured Unix socket, an empty temporary home at preflight or the
private poll home during monitoring, and only PATH inherited. No registry
queries, automatic downloads, credential forwarding or project scripts.
Keep Docker access on the trusted worker.

The explicit `--check-images` command requires the ordinary watch plan,
digest and flags. No discovery, review, handoff, output tree or service
is started. The version 1 JSON has kind `images`, a projects array and
an exit code. Each project has a repository, numeric ID and images by
role. Only this operator report includes the requested IDs for diagnosis.
A missing executable, timeout, nonzero status, malformed or oversized
listing means unavailable. An empty successful listing means no approved
images were listed. Check membership by full ID. Presence does not prove
architecture, image provenance, working dependencies or project behavior.

## Monitor and readers

Keep every proof gate unchanged. Associate an observation only with a
current static review and an incomplete job. For a contract, require the
review stage. Ignore workspace drift. For optional selection, integration
and Rust jobs, require missing receipts. Exclude input drift and pending
Rust reapproval. Check an alternative isolation image only after a passing
integration. A Rust comparison may require both images. An observation
can coincide with an unrelated failure and cannot establish causation.

Expose only a fixed status and the affected roles in `imageIssue`.
The private monitor status, batch summary and matching handoff share
this field. The CLI queue and MCP readers derive guidance locally.
No Docker listing, unrelated image, path, diagnostic text or executable
advice crosses through this field. Existing scheduled receipts retain
their existing pins. Refresh readers before the worker because older
strict readers can reject unknown fields. Initial agent setup still
requires its normal checks. Connected readers can report an interruption.

On subsequent polls sample the socket again when a prior issue exists.
If the inventory becomes readable or an affected image reappears, request
fresh execution for that project. Keep identity, current approval and
branch checks ahead of recovery. Do not copy previous results forward.
Retain ordinary retry rules and hourly refresh while an outage persists.
No extra requests to Docker on healthy idle polls. A restart still runs
a full poll.

## Rollback

Stop the new monitor, preserve the private history and start the previous
version with compatible separate roots. Redirect agents to their own
newly verified handoffs. Never replace a missing image with an unreviewed
tag or relax a digest check.
