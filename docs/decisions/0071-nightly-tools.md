# ADR 0071 — Check tool availability after a failed nightly npm script

## Context

A failed project script can reflect a missing tool in the pinned guest.
The exit code alone is ambiguous. Even a working script can exit 127.
The [scheduled contract job](0069-scheduled-contracts.md) should give
agents a way to investigate without attributing the result to project
code or weakening the gate.

## Decision

After two matching failed Node nightly runs of the same snapshot,
inspect the root package scripts for the failing stages. Recognize only
a direct first word from a fixed list. For each recognized stage send
two independent synthetic snapshots through the existing offline
[npm runner](0004-npm-sandbox.md) in the same pinned image. Each snapshot
contains only a generated package manifest. Require Node to start and
the shell to resolve Node but fail to resolve the selected executable.
The probe never executes that tool. Never include a project command,
arguments, path, source, credentials or runtime output in the control.
Stop probing a stage on any unsuccessful or unavailable control.

When both controls succeed, add the stage and tool to the optional
`missingTools` object in the nightly JSON and explain the result in
the Markdown digest. For example, `{"test":"vitest"}` means the test
script starts with Vitest and the clean image lacks that command on
PATH. This does not establish that installing it is sufficient. The
runner omits installed modules, nested manifests and other workspace
inputs. Check the trusted dependency setup and rerun. No evidence is
inferred for wrappers, compound prefixes or other tools.

The scheduled job forwards only known pairs associated with matching
failed stages. Keep corresponding stages visible when truncating labels.
The standalone reader and [MCP inbox](0070-agent-contract-results.md)
validate the mapping again. No diagnosis changes an outcome, exit code,
finding, SARIF result or verification decision. The JSON run digest
includes the new evidence. Non-nightly comparisons do not run controls.

## Operation

Budget up to six additional disposable guests for a failing nightly
review. Update readers before the producer because older strict MCP
readers withhold unfamiliar records. Roll back the producer first.
No persistent data migration or new packages are needed.

Run the ADR 0064 suites and `make check-sandbox`. Test with a stock
Node image lacking Vitest and TypeScript. Include a working Node command
that exits 127, a failed second control, inconsistent snapshots, malformed
exports and an actual project with both passing cases and failed scripts.
