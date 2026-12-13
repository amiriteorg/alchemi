# 0011 · Bind audits to an independent Markdown checklist

## Context

A generated project can implement a subset of a brief and test only that
subset. A JSON contract can repeat the omission. The existing `--brief`
extractor intentionally selects some Markdown lists to draft a contract.
An independent reviewer needs to preserve existing checks, add missing
examples and see which obligations still lack evidence.

## Decision

Add optional `--checklist PATH` to audit, challenge and repair. Keep the
existing JSON schema, draft behavior without the flag, exit codes and
snapshot encoding for existing clients. No new dependencies or persistent
state. To roll back, remove the option and rerun the previous audit.
Snapshots with different checklists are intentionally incompatible.

### Input

Use a separate UTF-8 file of up to 2 MiB. The CLI rejects symlinks at the
file itself and paths selected as runtime inputs. Keep the file outside
the checkout. The [example](../../fixtures/checklists/shipping.md) uses
this small subset of Markdown.

- Ignore blank lines and ATX headings with one to six hashes and a space.
  Indentation carries no meaning. Every remaining line must belong to a
  bullet or its table. Reject unsupported lines and empty lists.
- Start a bullet with a dash, plus or asterisk and space. Optionally add
  a GitHub-style task checkbox, then an optional ID in backticks and a
  one-line title. The checkbox has no effect on verification.
- Use the four literal column names Module, Export, Args, Expect in order.
  Header case is ignored. Use at least three dashes per separator cell
  and a pipe at each edge. Use JSON Unicode escape `\u007c` inside JSON
  strings for a literal pipe. A table must have at least one data row.
  Each row supplies a module path, exported function, array of arguments
  and expected JSON. Keep rows and serialized cases within 16 KiB.
- Reject duplicate explicit IDs, repeated bare titles and multiple links
  to the same contract requirement. Validate the original contract and
  the combined contract separately. The total limit is 100 requirements
  and 32 execution slots including journeys and scaling.
- With no JSON contract, begin empty. Infer Python from a Python table
  module and otherwise use Node. A mixed runtime fails validation.
  To select Python project tests, provide a JSON contract too.
  `--draft --checklist` ignores repository defaults and prints only the
  converted checklist. It never runs project code. Explicit `--brief`
  and `--checklist` are mutually exclusive.

### Trace and verification

An explicit ID requires an exact title match. A bare title requires one
unique match. Matching uses the unmodified JSON contract. Each new table
appends cases to its corresponding requirement, preserving original case
numbers. Keep every original requirement, even if the checklist omits it.

The optional v1 audit report field `checklist` includes a length-prefixed
SHA-256 fingerprint of the original bytes and ordered `entries`. Each
entry identifies its one-based bullet `line`, optional `requestedId`,
resolved `requirementId`, source `kind` and `exampleLines`. For N table rows,
the lines correspond to the final N cases of that requirement in order.
Look up the requirement for its status. The report's `contract` retains
the original JSON source, or reads `checklist` for standalone execution.

| Kind | Result |
| --- | --- |
| `linked` | Reuse existing checks and append any table cases. |
| `added` | Add a requirement using the requested ID or a fresh ID. |
| `changed` | A known ID has a different title. Preserve both obligations. |
| `ambiguous` | Several requirements share a bare title. Evaluate it separately. |

Separate obligations receive fresh `BRIEF-001` style IDs, skipping reserved
IDs. They stay unverified without their own examples. Wording matches
indicate traceability only. A matching title cannot establish that the
examples exercise every aspect of a claim. Use reviewed tables for specific
boundaries and keep expectations independent of generated code.

The audit snapshot binds the checklist fingerprint, links, origin, merged
contract and normal inputs. The CLI checks freshness after execution.
Challenge and repair use the same path through the audit engine, including
the rule that an empty requirement prevents a verified repair or complete
challenge. Table answers stay in the CLI. Reports include line references
and a generic mismatch message for these examples. Local reports include
titles. Treat titles, IDs, paths and exported names as potentially sensitive.

### Agent boundary

MCP accepts an absolute `--audit-checklist` at server startup alongside
`--audit-spec`. The client cannot choose either file. Execution still
requires both sandbox settings. The server verifies the trace against
reported cases, recomputes requirement outcomes, counts and verdicts,
and rejects missing or unexpected checklist evidence. Only the Rust CLI
accesses the files. A changed checklist invalidates the last audited
snapshot for subsequent repairs and challenges.

Run `make check-checklist` with the [development configuration](../../README.md#development)
to exercise actual Node, Python and stdio client workflows.

## Checklist journeys

[ADR 0032](0032-browser-checklists.md) adds literal browser scenarios
to checklist items. It preserves existing journeys and pairs the same
steps with one or both viewports. Each run counts toward the audit limit.
