# ADR 0106 — Invoke reviewed shell launchers from a pinned Docker image

## Context

Some integration suites call a repository command by its literal path.
A [shell source](0098-selected-helper-sources.md) is deliberately plain
text. Changing the mode of every executable from Git would silently
expand the execution policy. Give the operator a separate explicit
choice for launchers already provisioned in the trusted image.

## Decision

An optional `imageTools` object in the external v1 input manifest maps
paths to lowercase SHA-256 digests. Require a committed selection. Accept
up to eight entries within the existing 512 pins and execution budgets.
Reject duplicate and overlapping approvals. Tool paths follow the existing
visible path rules, are at most 512 bytes and end in either a file under
a `bin` directory without an extension or a `.sh` file. The stem permits
ASCII letters, digits, underscores and hyphens. Require a regular 100755
Git blob of at most 64 KiB with a first line of `#!/bin/sh`, `#!/bin/bash`
or `#!/usr/bin/env bash` terminated by LF. The host checks the committed
bytes against the operator pin without consulting working files.

Use Docker only, with the same isolation flags, output limits, user and
mounts. Before importing project code, the fixed harness derives the
image path from the actual SHA-256. Require a matching executable regular
file under `/opt/alchemi/tools/` with no symlink resolution, owned by root,
without group or other write bits or special permission bits. Compare
length and bytes. Create a symbolic link at the selected relative path in
the disposable workspace. Never set executable bits on supplied files.
A tool that resolves its real path sees the image location. The interpreter,
dependencies and everything else in the image remain operator choices.
Do not place secrets in the image. All tests can access its files even
without the link. Treat all launched code as untrusted.

External processes can dominate the runtime of an integration file.
Bound tool selections to four test files and each fresh attempt to a
30-second guest alarm and a 36-second host deadline. Ordinary selections
retain their 6- and 10-second limits. An unavailable tool or incomplete
attempt leaves the file unverified. Keep both independent attempts and
all existing collection, skip and failure checks.

Bind the sorted tool paths and hashes in the regular pin sequence and
append a versioned list of tool paths to the guest and selection digests.
A shell source and an image tool at the same path have different bindings.
Omit the field for empty selections. MCP validates the approved scope,
includes tool pins in summaries and preserves them in rechecks and
scheduled comparisons. No agent argument can introduce a new approval.
Fixture comparisons change data alone. Original test replays still require
the tool pins to match the commits being executed.

## Reproduction

For the synthetic test use an operator-reviewed Python image and the
trusted kit launcher. Run from a trusted Alchemi checkout. Only that
launcher and a fixed Dockerfile enter the build context. These commands
assume the local Python image and socket used by `make check-python`.

```sh
set -eu
context=$(mktemp -d)
cp .agents/bin/eng "$context/eng"
pin=$(shasum -a 256 "$context/eng" | cut -d' ' -f1)
test "$pin" = 1a2319af8fa9c43ddcecdb6a75b21ed793e2337824df59c850611962f5fef709
test "$(docker image inspect --format '{{.Id}}' python:3.13-alpine)" = "$ALCHEMI_PYTHON_IMAGE"
printf 'FROM python:3.13-alpine\nCOPY --chmod=0555 eng /opt/alchemi/tools/%s\n' "$pin" > "$context/Dockerfile"
docker build --network=none --pull=false --iidfile "$context.id" "$context"
export ALCHEMI_TOOL_IMAGE="$(cat "$context.id")"
make check-image-tools
```

Run the 0103 and 0048 suites. Check absent tools, changed pins, wrong
modes, rejected paths, changed implementation behavior and an MCP replay.
The synthetic launcher calls only a tiny test program in the guest.
Restore the previous CLI and MCP server together to roll back. Remove
the field and regenerate reports and approvals with the previous image.
