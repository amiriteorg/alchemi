# ADR 0073 — Verify a generated page independently of its template

## Context

A template can be invalid JavaScript until the generator inserts its
initial state. Ignoring syntax errors or substituting guessed values
could conceal defects. A successful parse also says little about
interactions, mobile layout or accessibility. Preserve the existing
static verdict and let an operator test the output separately.

## Operator contract

Use [the CLI example](../../README.md#verify-a-generated-page). Supply
the local repository root, an absolute external JSON plan, a local
Docker socket and two immutable image IDs. The operator reviews all
inputs and the pinned generator. No agent tool, checkout configuration
or remote service selects a script, image or mount.

A v1 plan pins a full lowercase Git commit ID, one Python script listed
in the inputs, the exact file names and 1–8 ordinary browser journeys
for index.html. The CLI reads regular Git blobs directly. It rejects
duplicate input names, symlinks, missing files, hidden paths, generated
output directories and unsupported types. Use UTF-8 py, toml, html, js,
mjs, ts, css, svg, rs, json, txt, md, yaml, yml and csv files. Limits
are 2 MiB per file or plan, 2,000 files, 32 MiB of paths and contents
and one nonempty HTML output of at most 8 MiB. Keep sensitive data out
of selected files. The plan itself can contain private test values.

## Execution

Run the fixed Python guest twice with identical script name and file
contents. Each guest starts the selected script with Python isolated
mode, bytecode writes disabled and a fixed `--out /work/target/index.html`
argument. The generator needs to handle that interface and resolve
local imports explicitly. Use an operator-prepared image containing
its dependencies. No shell, package installation or server is needed.

Both attempts must succeed and produce identical bytes. The parent
opens the target directory before starting the child and accepts a
single-link regular output file there. Pass the page through the host
as untrusted data into separate offline browser guests. Never execute
it on the host. The generated document must be self-contained. No
checkout, command output or rendered artifact is published or saved
in the review. The host can temporarily hold the page in memory and
anonymous sandbox input files.

Each attempt uses a new container without bind mounts, external
networking, capabilities or privilege escalation. The Python process
has 20 seconds, one CPU and 512 MiB. Large generated DOMs can require
longer accessibility checks. The dedicated browser stage gives the
existing browser program 50 seconds, two CPUs and 1 GiB. Keep the
60-second host deadline per new stage. Ordinary browser audits retain
their existing limits. The renderer never receives the journey plan.
Browser requests omit expected text and budget answers. The host
compares observations using [the browser rules](0006-browser-journeys.md).

## Evidence and limits

JSON records the commit, plan and page digests, pinned images, page size,
input count, status and both attempts with journey observations and
issues. Compare outcomes, steps, mismatched targets, selector problems,
persistence and transition results, page errors, blocked requests, axe
findings and rule priorities. Timing and overflow measurements can vary
within the same outcome. Any blocked request, unavailable journey or
inconsistency makes the overall verdict unverified even when an
individual visit failed.

Exit 0 requires all journeys to pass twice. Exit 1 indicates repeated
failure. Exit 2 indicates unverified results or setup errors. Invalid
plans, renderer failures and changing output can stop before a report
is emitted. A passing result covers the selected states and viewports
only. It never certifies the raw template or a patch. Dynamic pages
with timestamps or random identifiers need a deterministic fixture.

Run `make check-render` with the Python and browser images, the browser,
Python and sandbox suites and the CLI backend tests. Include wrong
answers, unselected files, changing output, links, oversize artifacts
and unavailable resources. Roll back by stopping the separate command.
There is no background job, schema migration or new dependency.
