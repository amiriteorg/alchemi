# ADR 0115 — Give agents evidence from isolated Rust tests

## Decision

A passing project contract may coexist with a native test that returned
before checking a device. Preserve both observations. Extend the
[agent queue](0104-agent-next.md) and stdio server with optional,
operator-pinned [Rust evidence](0110-rust-tests.md).

## Approval and trust

Accept an absolute path outside the working tree and the SHA-256 of
a reviewed v1 Rust plan or result. Read one regular file of at most
1 MiB per call. Check its original pretty JSON encoding, typed fields,
attempt counts, verdict and [probe](0113-rust-returns.md) lines.
Run the trusted CLI in plan mode with the exact commit, image, minimum,
snapshot, selection, build profile, fixture hashes and probe. Compare
the entire reconstructed plan, including every input and guard location.

Approval attests to the origin of the supplied observations. The report
contains no private test identities or signatures. The reader cannot
authenticate historical guest execution or infer a pass from equal
counts. Preserve inconclusive results when signatures may have differed.
A plan has no observations. Do not copy test output or fixture contents
to the agent.

Only configured operators can add a separate image ID and Docker
socket at startup. The recheck accepts just two identifiers, validates
the plan again and passes the original snapshot to the Rust CLI.
Reject runtime mismatches before execution. Preserve both attempts,
existing timeouts, offline execution and exit meanings. No new test
selection, working tree execution, cache, artifact write or patch proof.
A recheck is a separate observation and cannot replace the approval.

## Scope and compatibility

Existing configurations retain their tools. With a matching brief,
report Rust status separately from scheduled contracts and Python
selections. Rank repeated failures and observed guard exits for
investigation. Withhold results on stale briefs. Invalid evidence adds
a warning and leaves independent results available. A direct read
continues to describe its exact approved commit even when HEAD moves.
Remove the Rust arguments and restart the server to roll back.

## Checks

Run the 0113 and 0104 suites. With the Rust test image and Docker
socket configured, run `ALCHEMI_RUST_MCP=1 make check-mcp`. Exercise
unavailable builds, ignored tests, edited inputs, stale approvals,
probe disagreement, missing prerequisites and a real isolated recheck.
