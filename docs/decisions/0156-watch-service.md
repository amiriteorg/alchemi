# ADR 0156 — Restart the project monitor on Linux

## Decision

An operator can render a systemd user unit for the
[project monitor](0155-project-watch.md) on the trusted host.
Use the [installation guide](../../README.md#run-continuously-on-a-linux-server).
Rendering validates batch arguments, the private plan and its pinned digest.
It never contacts GitHub, starts a worker, creates output trees, checks
Docker availability or asks systemd to change anything. The operator must
review the host, checkout, compiled CLI and MCP package, contracts, image
IDs, socket and paths. Keep each reviewed installation stable while active.

Pass `--systemd-unit` before the separator. The resulting command uses
`--service` in its place. Both reject a finite cycle count. The unit
uses absolute Node and script paths from the generating host. Generate
on the target machine. Arguments must contain only ASCII letters, digits,
dots, slashes, dashes, equals signs and underscores. This excludes quoting,
line breaks, variable expansion and systemd specifiers. The command line
includes paths and a plan digest. Treat those as visible to local users.
Never supply secrets. No environment file, token or shell is needed.

## Lock lifetime

Use new local private directories. Foreground monitors and one-shot
batches retain their create-only directory locks. Linux service mode
reserves those same names with persistent regular files. Only create a
file in an empty root. Reopen only an owner-only, single-link, mode 0600
file with the exact service marker. Reject symlinks, directory locks and
unrelated files. Check file identity across open and acquisition. Keep
the existing scope and publication checks. Trust the operator to protect
the roots, their ancestors and lock files from changes while running.

Use util-linux `/usr/bin/flock` for nonblocking exclusive locks on inherited
descriptors. Node keeps the descriptors open for the entire monitor
lifetime and during each delivery respectively. Linux drops the locks
when the last descriptors close, including after a forced exit. The
marker alone never establishes liveness. Reopening the same inode avoids
a second writer acquiring a new file under the same name. The host tool
is needed for kernel-managed crash recovery. Debian bookworm's util-linux
copyright file lists sys-utils/flock.c under MIT. Nothing is bundled.

## Operations

The unit suppresses poll output. Check `status.json` for review results
and `journalctl --user -u alchemi-watch.service` for startup failures.
A failed project stays visible and polling continues. A process failure
triggers a restart after a minute with a limit of four starts per ten
minutes. A restart always schedules a fresh poll. A stop gives the main
process 30 minutes to drain before forced cleanup. Size this timeout for
your approved workload. Temporary files are private to the service.

Confirm the host supports user service namespaces and a user manager
that survives logout. Enabling lingering is a separate host decision.
Keep the Docker socket exclusive to trusted operators. Do not mount it
into the public scanner, project or agent. Check disk space and age,
especially after interruptions. Inspect any leftover guests on the host.

A crash during initial creation can leave a partial marker or scope.
A damaged marker, changed scope, competing writer or missing dependency
fails closed. Never infer ownership from age, remove a marker or count
an old status as a new pass. Resolve the cause and use fresh roots for
damaged state. After correcting a start limit failure use
`systemctl --user reset-failed alchemi-watch.service` before starting again.

To roll back, run `systemctl --user disable --now alchemi-watch.service`
and verify it stopped. Preserve the private history. Use the foreground
worker with new roots, redirect each read-only agent mount and check the
first new result. No repository or account changes are required.
