# 0038. Review a local Git change independently

Alchemi should identify regressions without a hosted reviewer, a prior comment
or an exported finding. A line diff alone misses unchanged callers of deleted
modules. Running only the current tests cannot distinguish a regression from
a pre-existing failure.

## Decision

The CLI reads the base commit through Git plumbing and compares its blobs with
the working tree. It never checks out the base, applies filters to the blobs,
changes the index or posts a review. Use a trusted Git installation, environment
and checkout configuration with local history available. Lazy fetching and
replacement objects are disabled for the base reader. Git tree and index
listings are each capped at 16 MiB. Both snapshots use the audit limits of
20,000 files, 2 MiB per file and 64 MiB total including paths and encoded assets.

Compare supported JS, TS, Python and root project inputs, including nonignored
untracked files and any site assets required by a browser contract. Exclude
Git metadata, dependency, build and coverage directories as in audit. Compare
file contents, so a rename looks like a removal and an addition. A supported
tracked path hidden by an ignore rule, an unresolved index conflict or a parser
gap prevents a clean result. Recheck the base and working tree before returning.
Use a stable checkout. This read is not an atomic filesystem snapshot.

Use built-in rules on both snapshots regardless of local rule exclusions.
Count findings by path, rule and evidence, consuming each occurrence once.
This discounts line shifts, but identical findings exchanged within one file
can cancel out. Compare unresolved imports by importer and literal target
before discarding the target. A previously resolved module that disappears
blocks review. A new unresolved relative web import may be generated at build
time and needs review. Report removed tests and explicit ES exports or public
top-level Python classes and functions at their base locations. Dynamic imports,
runtime exports, path aliases and generated code can escape this analysis.
Use both reverse import graphs to estimate impact.

## Evidence and operator control

Without a contract, report static findings only and keep behavior unverified.
With an explicit JSON contract, immutable image ID and local socket, evaluate
each snapshot once using the existing isolated audit runner. Use one operator
contract for both runs. Keep expected values on the host. A regression requires
an observed pass followed by a failure for the same case or check. A current
failure still blocks even when the baseline failed. Missing checks, skipped
tests, empty requirements or unexecuted examples leave the comparison incomplete.
Test identity changes require review. One comparison cannot establish stability.

The version 1 JSON report carries the resolved commit, both snapshot IDs,
new findings, existing and disappeared counts, impact and any unparsed paths.
Static IDs cover sorted paths and contents. Executed IDs also bind the audit
configuration, contract and image. Text and offline HTML present the same
decision. Exit 0 means no new findings in scope, 1 means blocked or needs
review, and 2 means incomplete or invalid. No automatic patch is produced.

A changed JavaScript file may migrate from a generated template. In the base
revision only, the first statement after blank lines and line comments may
declare a single value as `const data = @@KEY@@;`. The uppercase key may
contain digits and underscores after its initial letter. Static syntax and
export analysis treat that value as an opaque identifier of the same byte
length. Original bytes still determine snapshot IDs and local rules. A second
placeholder or other invalid syntax keeps the review incomplete. The head
must parse normally. This does not verify generated data or execute a renderer.

The optional MCP tool accepts no arguments. The operator sets the base and
any execution inputs at startup. The server validates the report, snapshot
relationships, check transitions and exit code. This tool uses no prior
session state, imported review data or new dependencies.

## Verification and rollback

Run `make check-review` for local Git, isolated Node and Python, offline
Chromium and MCP checks. Run `make check-mcp` for existing tools. Revert this
change or omit the review command and server flags to return to the standalone
audit workflow. No stored repository state needs migration.
