# ADR 0098 — Pinned text inputs for selected Python tests

## Motivation

A Python test can read the project's documentation, configuration or
shell scripts to check that settings agree. Missing files can hide those
assertions or skip them. Supply only individually reviewed inputs from
the selected commit. Preserve the existing guest permissions.

## Contract

Extend the v1 [input manifest](0095-test-input-manifests.md). Ordinary
fixtures now allow regular non-executable text files with lowercase
`.md`, `.toml` and `.conf` suffixes. Keep recognized build metadata,
hidden paths and excluded directories out. The host never parses these
fixtures as instructions. The older `--fixture` flag is unchanged.

An optional `shellSources` map accepts up to 32 literal `.sh` paths and
their lowercase SHA-256 digests. Source and data pins together must fit
the 512-file limit. All existing manifest byte limits, UTF-8 validation,
NUL rejection and guest budgets apply. Reject symlinks. Allow Git modes
100644 and 100755 for shell sources only. A path cannot appear in both
maps. Read the committed bytes even when local edits exist.

The guest creates plain files without executable bits. It recomputes all
shell hashes and requires exactly the requested set. Include all hashes
in the existing sorted fixture binding. When the shell map is nonempty,
append a version marker to the selection ID and the per-file guest
digest and include the map in the report. Older guests cannot produce
the required binding. An absent or empty map preserves the original
format and identity. The MCP recheck reuses this map for the approved
commit or candidate and refuses different inputs.

## Limits

Treat shell sources as code during review. A test can invoke an interpreter
inside its guest. The runner never invokes a supplied script on the host
or changes a mount flag. Programs that depend on executing a file directly
may still fail. Never add credentials, live service settings or answers
from the independent contract to the execution inputs. Missing or unstable
observations still leave the selection unverified.

Run the 0096 and 0097 checks. Verify that omitting a required pin
reproduces a failure, adding it preserves the collection and a changed
blob is rejected. Roll back by removing new inputs and using a matching
CLI, guest and MCP server. No data migration is needed.
