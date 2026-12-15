# ADR 0184 — Observe project monitor polls locally

## Decision

An operator can add `--otlp-port PORT` before the [watch](0155-project-watch.md)
separator. Accept a decimal port from 1024 through 65535 without leading
zeros. Keep the port in the generated [service](0156-watch-service.md).
Unit generation and image checks send no telemetry. Without the flag the
worker sends nothing and the status format is unchanged.

Use [OTLP/HTTP JSON](https://opentelemetry.io/docs/specs/otlp/) on IPv4
loopback. Send one POST each to `/v1/metrics` and `/v1/traces` in parallel.
There is no endpoint discovery, DNS, proxy, redirect, authentication,
retry or spool. Reserve the port for a trusted collector. A local listener
can observe project counts, timing, slot positions and outcomes. Restrict
access to the collector and review its exporters and retention separately.

The resource has service name `alchemi-watch` and a random instance UUID
for this process. A restart changes it. Construct the payload from fixed
labels, random trace and span IDs, counts, flags and timestamps. Exclude
repository names and IDs, plan digests, commit hashes, paths, image IDs,
source, error text and environment values.

## Reading a poll

The `alchemi.watch.poll` span starts before plan revalidation. Child
spans cover preparation, discovery, review when work is due, and delivery.
Use `alchemi.outcome` on the root to distinguish `clear`, `attention` and
`incomplete` from `failed`. Only an exception in the measured work marks
the root and its last phase as errors. Export, final status writes and
sleep fall outside the measurement.

All metrics are gauges prefixed with `alchemi.watch.`.

| Suffix | Meaning |
| --- | --- |
| `poll.duration` | Elapsed seconds from a monotonic clock |
| `poll.failed` | 1 for an exception during measured work, otherwise 0 |
| `refreshed` | Deliveries this poll including withdrawals |
| `projects` | Current counts grouped by `alchemi.outcome` |
| `project.exit_code` | Latest slot verdict, 0 clear, 1 attention, 2 incomplete |
| `project.image_issue` | 1 if that delivery reported an image problem, otherwise 0 |
| `project.delivery.age` | Seconds since generation at poll completion, floored at zero |

An exception emits only the two poll gauges. For completed polls the
last three gauges use `alchemi.slot` starting at 1 in the order of
`status.json` projects. Consult the private status for that worker and
plan. Slot positions can change between plans. Idle polls retain verdicts
and generation times. A recent withdrawal can have age zero. Always check
the verdict and the reviewed commit before using any evidence.

## Failure and recovery

Budget two seconds per concurrent request and cap response headers and
body at 8 KiB each. Record the acknowledgment for each signal under
`otlp` in private status. A successful JSON response with no rejections
or warnings gives `accepted`. Rejections or warnings give `partial`.
Transport errors, non-200 responses and invalid replies give `unavailable`.
Discard response text. Export problems leave polling decisions, approval
checks, agent handoffs and exit codes intact.

Alert separately on missing polls. Allow the poll interval, expected
review duration and export budget. Startup failures, abrupt termination
and lost receivers can leave gaps. Check the service log, status file and
collector before assuming a worker is healthy. An acknowledgment alone
cannot establish durable storage or a successful review.

## Verification and rollback

Follow the [local example](../../README.md#monitor-the-worker-with-opentelemetry)
with a dedicated test plan and fresh directories. Compare the collector's
outcome counts and slot values with the private status. Stop the collector
and repeat to check both unavailable states. Use the watch telemetry tests
for partial replies, timeouts, redirects, privacy and a retained failure.
Verify the unit offline with `systemd-analyze verify` and run the Linux
lock tests. To disable export omit the flag on the next approved start
or regenerate the unit without it. Preserve all plan and execution options.
