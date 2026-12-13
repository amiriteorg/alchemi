# ADR 0005 — Check project promises independently

## Decision

Add an opt-in `audit` command with a version 1 JSON input and report. Existing `scan` output,
SARIF, MCP tools and patch verification keep their contracts. No migration or new dependencies
are required. Use `scan` alone to omit the new checks.

A reviewer supplies examples through `--spec` or reviews the repository contract. The CLI
can extract Markdown bullets as a draft. It never counts checked boxes, test import paths,
script success or the presence of a symbol as evidence that a requirement passed.
The core owns types and status aggregation. Adapters observe the same web syntax tree as
the scan rules. The CLI owns repository discovery, dependency traversal, Docker and rendering.

A return example must match the expected JSON for every sample.
[Rejection cases](0026-expected-errors.md) require a specific exception class. Array order matters, object key
order does not. Failure takes precedence over missing evidence. The overall verdict also
accounts for declared npm checks, source budgets and high priority findings. A project test
that passes alongside a measured failed example creates a separate finding. An import path
can suggest where to add a regression test. It cannot establish runtime coverage.

## Boundaries and limits

- Use a stable checkout and a trusted Git configuration, Docker client, engine and image.
  Imported reports are supplied evidence. Their freshness and completeness are outside this
  decision. Explicit TypeScript checks retain the host trust requirements of ADR 0002.
- A contract supports 100 requirements, 32 cases and [browser journeys](0006-browser-journeys.md) combined, 16 KiB per serialized case, and
  2 MiB per file. Unknown contract fields and duplicate IDs are errors. No arbitrary command
  field exists. The audit reads at most 20,000 selected source and configuration files
  totaling 64 MiB. It uses the scan ignore policy and skips symlinks.
- Execution requires both CLI flags and uses the restrictions of ADR 0004. A fresh container
  receives at most 1,000 non-hidden files and 8 MiB over stdin. Node receives web sources,
  the root package manifest and root TypeScript configuration if present. Python receives
  Python files. No repository mounts, package installation, network or host scripts are used.
  Imports can execute arbitrary code in that container. Use a disposable engine when appropriate.
- The CLI sends only the selected runtime files, module, export, arguments and sample count
  for each case. The expected JSON stays on the host. An example gets six seconds inside
  the container and the Docker operation has a ten-second outer limit. Result data is
  bounded to 64 KiB. Ordinary stdout and stderr are discarded. The host validates the
  response shape, sample counts and time range before comparing values.
- A thrown exception, unusable export or conversion failure fails that example. An absent
  module in the snapshot, unavailable engine or malformed reply leaves it unverified.
  Selected source, policy or contract drift detected after execution aborts the report.
  The snapshot digest excludes Git history, external reports and timings.
- HTML embeds escaped JSON and uses text nodes for repository content. A per-document
  nonce allows the bundled script and style. No external resources are required.
  JSON and text are also available for clients that disable JavaScript.

## MCP integration

The additional `alchemi_audit` tool calls the same Rust command with fixed JSON output,
the configured root, and HEAD as the change base. It has no client parameters. Only a
server operator can opt into execution by supplying an absolute `--audit-spec` together
with the image and socket. Existing patch permissions alone keep the new tool static.
The server validates verdict against exit code and launch settings, preserves the diff
cache and selects report fields through an allowlist. It omits free-form claim titles,
module listings, input arguments and raw logs. Git change paths can include non-source
files. Treat returned metadata as untrusted. Keep sensitive data out of IDs and examples.
The server rejects audits above its 1 MiB response limit or 200 issues. The outer timeout
for a configured runtime audit is 450 seconds. Clients may need a longer request timeout.

## Consequences

The audit is evidence about specific examples. It cannot certify an arbitrary application,
detect every omitted feature or guarantee a hostile project answered honestly. A project
can hardcode examples, tamper with in-process measurement or omit relevant files via ignores.
Keep acceptance contracts independent, rotate edge cases and review scope. Source size is
a maintenance budget. Timings are local samples and are sensitive to load, caching and JIT
warmup. No result authorizes a patch, upload, deployment or release.
