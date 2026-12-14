# ADR 0072 — Offline npm workspaces for scheduled checks

## Why

A project can pass its independent acceptance cases and still fail to
start its own test suite. A stock Node image lacks project dependencies.
The default snapshot omits nested manifests and files such as CSS and
SQL fixtures. Keep that small default and offer an explicit option for
[scheduled checks](0069-scheduled-contracts.md).

## Preparing the image

Use a separate trusted build environment. Review the package manifests,
dependency sources and lockfile integrity before installing. Provide
only those inputs to the installer, disable lifecycle scripts and
use a frozen install such as `npm ci --ignore-scripts`. Restrict registry
access to the build. Never copy a checkout, package manager configuration,
cache or credentials into the test image.

Use a pinned Node image with npm and dependencies hoisted under
`/node_modules`. The stage starts at `/work`. npm adds ancestor binary
directories to PATH. For workspace links, ensure that the final targets
resolve inside the temporary source tree. For example, a dependency
link resolving to `/packages/shop` can use an image-owned symlink from
`/packages` to `/work/packages`. Test with the actual scripts and a
deliberately failing control. The operator is responsible for matching
the dependencies to the reviewed lockfile. The image ID identifies the
local bytes but does not attest to their build history.

## Approval and execution

Follow the [setup example](../../README.md#run-workspace-tests-offline).
`workspace-plan` reads regular UTF-8 blobs at the resolved commit using
Git plumbing without checkout. It prints a v1 JSON object with the local
`image` ID and a sorted `files` array of `path` and lowercase `sha256`
pairs. It neither contacts a daemon nor installs packages. Review the
plan separately. Generating it never authorizes a run.

- Require a root package.json and exactly one supported root lockfile.
  Recognize bun.lock, package-lock.json, npm-shrinkwrap.json, yarn.lock
  and pnpm-lock.yaml. Include every visible package.json, supported
  lockfile and tsconfig*.json at all depths.
- Only explicit additional files with extensions json, rs, sh, sql,
  css, html or svg can be added. Ignore hidden components, node_modules,
  coverage, dist and target. Reject unsafe paths, duplicates, links and
  incomplete metadata. The limits are 2 MiB per file or plan and
  1,000 files or 8 MiB for the combined npm snapshot.
- The scheduler pins the plan digest alongside the separate contract
  digest and privately copies both. The CLI requires an absolute external
  plan and the same immutable Docker image. Validate file hashes at the
  reviewed commit and recheck the plan during evaluation. Never use
  working directory contents or allow extra files to replace sources.
- Only nightly root npm build, typecheck and test scripts get the extra
  files. Keep acceptance cases, native test discovery and synthetic
  tool controls independent of those files. Ordinary CI comparisons,
  static scans, repair proofs and MCP requests cannot enable this mode.
- Each workspace script gets a fresh offline Docker guest with 3 CPUs,
  3 GiB memory, 256 processes, a 50-second script deadline and a
  60-second host deadline. Keep the [normal protections](0004-npm-sandbox.md).
  The read-only image, non-root user and no-network policy still apply.
  An empty writable /work/node_modules supports temporary test configs.
  A separate 16 MiB executable tmpfs at /fixtures is TMPDIR for tests
  that generate their own helper programs. It has nosuid and nodev,
  no host backing and no persistence. The ordinary /tmp stays noexec.
  Review this permission and resource budget before opting in.

## Results and rollback

Both attempts must agree. Include the plan digest in the snapshot ID,
nightly JSON and digest, scheduled record and MCP response. The scheduler
requires matching `workspaceSha256` and a project check. Script success
only establishes its exit status. Missing inputs or infrastructure errors
cannot establish a pass. Review drift before updating any pin.

Update strict inbox readers before enabling the producer. To roll back,
remove both workspace options and restore the old image ID, run a fresh
job and then restore older readers. Existing plan-free records remain
valid. No persistence migration is needed.

Verify with the Git CLI workspace tests, the Docker organization suite,
review, CI, GitHub review, MCP and sandbox suites. Include a changed
lockfile, an incorrect expected answer and a clean rerun.
