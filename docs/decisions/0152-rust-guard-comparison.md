# ADR 0152 — Compare Rust test guards in two images

## Decision

A passing harness can conceal an early return when a prerequisite is
missing. Let an operator compare two immutable local images at one Git
commit. Follow the [return probe](0113-rust-returns.md) rules in both.
Build one original input and one instrumented input in memory. Compute
a separate ordinary Rust snapshot for each image. Require both reviewed
pins before the first guest starts. Keep Docker access with the operator.

Each image gets two fresh unmodified runs. Two matching passes enable
two fresh instrumented runs in that image. Budget up to eight guest
deadlines. Keep all existing isolation and resource limits.

## Evidence

Return the two v1 reports and a comparison. Only compare lines if each
image has two consistent observations of every guard and the complete
private suite identities match across images. Equal public counts cannot
establish identity. Never export test names, signatures, raw marker
vectors or compiler output. Report lines that now continue after the
guard, now return early, or still return early. A difference does not
identify a single cause. Multiple properties of the images may differ.
The test process can influence markers. Later branches remain unchecked.

The overall result passes only when the same suite passes completely
in both images. Retain any repeated test failure and otherwise keep
incomplete or skipped coverage unverified. Neither a changed environment
nor a passing alternative verifies a repair.

A separate read-only MCP tool accepts a digest-pinned completed report
outside the checkout (up to 2 MiB). Require original CLI encoding,
validate both outcomes and public line differences, and reconstruct
both plans against local Git. As with [other approved Rust reports](0115-rust-agent-results.md),
the operator vouches for the source of the report and the private
comparison. Never infer identity from counts. Historical evidence
cannot change the scheduled verdict or authorize execution.

## Verification and rollback

Run the 0115 suites. With the local Rust fixture built as in the README
and the Docker socket set, make a second fixture containing one extra
environment variable. No project inputs are needed in this image.

```sh
docker build --pull=false --network none -t alchemi-rust:guard - <<'DOCKER'
FROM alchemi-rust:local
ENV ALCHEMI_FIXTURE_GUARD=1
DOCKER
export ALCHEMI_RUST_COMPARE_IMAGE="$(docker image inspect --format '{{.Id}}' alchemi-rust:guard)"
make check-rust-comparison
```

Cover swapped or absent pins, changed identities at identical counts,
new and persistent skips, matching passes, repeated failure, incomplete
observations, altered reports and both local snapshot checks. To roll
back omit both comparison options on the CLI and restart MCP without
the two comparison arguments. Existing single-image plans stay valid.
