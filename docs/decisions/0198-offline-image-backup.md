# ADR 0198 — Offline backups for monitor images

## Decision

Add an explicit operator command alongside [image inventory](0157-image-inventory.md).
A cleanup on the Docker host can remove every approved image at once.
A missing image ID identifies the required object but cannot recreate its
contents. Save the reviewed images while they are available. Keep backups
outside Docker storage and project trees.

The command uses the existing batch parser, private plan digest, opt-ins,
six image roles and configured local Docker socket. It deduplicates IDs
across projects. The operator can save the full set or explicitly select
one member. Each backup uses a new private directory. The last file written
is a v1 manifest with the plan digest, native Linux platform and the ID,
size and SHA-256 of each tar. Each archive name comes from an approved ID.
Docker exports by ID with no tag argument. Only Linux amd64 and arm64
daemons with a matching default image platform are supported.

## Trust and recovery

The operator must trust the original host, Docker engine, executable,
plan and separately retained manifest digest. Never accept a digest from
an untrusted archive supplier. A Docker load is privileged. These hashes
bind saved bytes and cannot establish the safety or origin of an image.
The tool does not parse arbitrary tar files or sanitize their contents.
Use private, operator-controlled parent directories and temporary storage.
Do not place backups inside watch, project or agent directories.

Verify checks all bytes without Docker. An explicit target platform can
reject a cross-platform transfer before shipping files. Restore always
checks the target daemon. It checks all archives, including ones already
listed, before loading the first missing image. Only private unlinked
copies of verified bytes reach Docker. Budget temporary disk space for
all missing archives. Each load must return the original ID and default
platform on inspection. Recheck the inventory after all loads. A partial
backup can succeed with remaining pins missing. Counts refer to unique IDs.
A matching platform does not prove that dependencies work.

No implicit pull, registry access, scheduled load, retagging command,
project execution, service restart or plan edit. Docker children inherit
only PATH and a fresh HOME. No image bytes or diagnostics reach agent
handoffs. A successful restore grants no approval and no test verdict.

## Verification and rollback

Run `make check-image-backup` on a trusted local Docker engine. The test
imports a unique empty filesystem, saves it, removes only that new image,
verifies offline, restores twice and checks the ID before cleanup. Run the
0157 checks to cover the existing monitor and reader behavior.

Stop using the command to roll back. An interrupted save can leave an
incomplete directory. Retry in a new directory. Docker loads are separate
operations. Earlier loads can persist after a later failure. Inspect the
inventory and rerun with the original trusted digest. Never automatically
delete images, which may be in use by other workloads. Preserve the plan
and require fresh job receipts before treating projects as tested.
