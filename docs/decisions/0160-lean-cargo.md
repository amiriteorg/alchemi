# ADR 0160 — Give memory-constrained Cargo builds a separate plan

## Decision

A cold build may hit the [large guest](0112-large-cargo-builds.md)
memory limit before test collection. Offer a Cargo-only `--lean-build`
option. Keep the 6 GiB guest cap, combined memory and swap limit, 3 GiB
temporary build directory, four CPUs, 128 processes and 240 second
deadline. Use one Cargo job and request 512 code generation units.
Supply fixed Cargo configuration for the test profile and its wildcard
dependency override, both with optimization level zero. Keep the same
locked inputs and offline harness. The image and package-specific
settings can still influence compilation.

This gives operators another way to diagnose a build. Compiling more
code units can cost time or disk space. A dependency may require
optimization, and this option can change test behavior. A run in one
configuration cannot establish performance or correctness in another.
A compiler failure remains unverified even if the guest reports no
memory events.

## Approval and evidence

Use one profile per plan. Reject standalone files, combining the two
flags and execution without a reviewed snapshot. Bind lean plans to
`rust-tests/lean/v1` and emit `buildProfile: "lean"`. Preserve standard
and large snapshot domains and arguments. Keep profile identity through
MCP reconstruction, scheduled jobs, comparisons and branch following.
Never switch profiles in response to a failed run.

Keep the [memory observation rules](0117-rust-build-memory.md). Both
attempts must record a kill at the approved limit in the same phase
and image. Expose `buildOom` in the offline inbox and identify the
affected image in agent guidance. Preserve test failures ahead of
memory advice. A mixed pair gives no memory diagnosis. Keep compiler
text, private harness names and raw counters out of reports.

## Checks and rollback

Run the 0117 and 0154 suites. Compare standard and large plans before
and after the change. Reject exchanged pins and test passes and failures
in both 6 GiB profiles. Check the scheduled lean handoff, the two image
comparison and incomplete memory evidence. Upgrade readers before
opting in. To roll back, regenerate and approve a plan without the
flag and refresh the scheduled report and reader binding.
