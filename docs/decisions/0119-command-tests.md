# 0119. Check committed Node commands with private examples

A library call can pass while a command misreads arguments, counts duplicate
files or prints the wrong summary. Add an optional CLI command for directly
runnable Node scripts. Existing scan, review and audit formats stay unchanged.

## Inputs and approval

The operator selects a full local Git commit, a local Node 24 image by
immutable ID and a regular JSON contract outside the checkout. The plan
binds the commit, image, contract bytes and staged module names and contents
to one snapshot ID. Require that ID before execution. Review the original
contract alongside the plan, including any module aliases and older commits.
The command reads Git blobs without checking out files or running filters.

- Version 1 accepts one entry at the selected commit and up to 16 additional
  modules. Each regular JS, CJS, MJS or TS file is at most 256 KiB. A module
  defaults to the head and its original path. All paths are relative to the
  project or guest root. Reject hidden components, node_modules, traversal,
  duplicate targets and file/directory conflicts. Only ASCII letters, digits,
  underscores, hyphens, dots and slash separators are supported.
- The UTF-8 contract is at most 2 MiB. Require 1–16 distinct case IDs of
  1–64 ASCII letters, digits, underscores or hyphens. Allow up to 32 literal
  arguments of 2 KiB each, 64 KiB of stdin and 64 text fixtures per case
  (txt, md, csv or json, excluding package.json). Check every case before
  starting the first guest.
- Require an unsigned byte exit code and exact stdout. Stderr defaults to
  empty. The combined expected output is at most 64 KiB.

## Execution and evidence

Each attempt uses a new standard offline Docker guest with 512 MiB of
memory, one CPU, no checkout mount and no package installation. The fixed
wrapper writes only the selected modules and this case's fixtures under
/work. It starts Node directly with an absolute entry path and literal
arguments. The child has six seconds within the ten-second stage limit.
TypeScript is limited to the syntax the selected image understands.

Only the host receives the expected answers. The guest returns the numeric
exit code and SHA-256 digests of the two byte streams. Discard these after
comparison. Reports expose case IDs, staged module names, pins, completion
counts and mismatching field names. Keep the report private when those
identifiers are sensitive. A snapshot digest can also identify a guessable
contract. Never put secrets in guest inputs. Container isolation and the
guest wrapper provide test evidence, not tamper-proof attestation.

Two identical observations are required. A stable mismatch fails the case.
Signals, timeouts, excess output, invalid replies and disagreements leave
it unverified. Any unverified case takes precedence for the overall exit
code while individual failures remain visible. Exact output checks cannot
establish intent beyond the supplied examples.

Run `make check-command-tests` with ALCHEMI_SANDBOX_IMAGE and
ALCHEMI_DOCKER_SOCKET, plus the sandbox suites from ADR 0048. Roll back by
removing the opt-in invocation. No stored repository state needs migration.
