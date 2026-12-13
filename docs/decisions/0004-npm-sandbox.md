# 0004 · Opt-in Docker verification for npm projects

## Decision

Keep the default [MCP preview](0003-stdio-mcp.md) static. A server operator can explicitly enable verification with an absolute local Docker socket and an immutable Node image ID. Both are startup arguments. A tool call cannot select the backend, supply a command, change the checkout or request a mount.

A second Git worktree alone would leave project scripts running with the agent's host permissions. Bind-mounting the checkout would expose private files and could allow build output to affect the user. Instead the Rust CLI builds a bounded, ordered JSON snapshot, replaces the selected source in memory, and sends identical bytes through stdin to each short-lived container. The snapshot includes non-hidden web sources selected by normal discovery, root package.json and optional root tsconfig.json. It excludes Git metadata, installed modules, ignored sources and other data files. Stdin is backed by an anonymous temporary file. The previously test-only tempfile dependency is now a runtime dependency for private temporary storage and per-run Docker state. The locked version uses MIT OR Apache-2.0.

## Execution and evidence

1. Revalidate the finding, source fingerprint and local policy. Require the exact single-file patch to resolve its finding and introduce no new built-in findings. The sandbox only accepts non-hidden targets under src and rejects common test paths. It cannot change the manifest or directly replace the root test suite.
2. Run the root npm build script, a typecheck script if declared, and the test script in order. Each gets a new container. Build output cannot replace a test in the next stage. Dependencies must already be in the trusted image. Package downloads, lifecycle hooks around these scripts and npm update checks are disabled.
3. Reject an incomplete or changed snapshot. Re-run the built-in analyzer on the proposed file and require identical results. Report success only when the core VerifiedPatch gate and every requested npm stage pass. The server reports proof fields, never the source, diff, or raw script logs.
4. A nonzero script exit is a failed stage. Later stages are unrun. An unavailable runtime, timeout, invalid snapshot or interrupted run produces a tool error. No failure runs scripts on the host.

The snapshot ID hashes the image ID and ordered candidate inputs with the core fingerprint function. The diff ID fingerprints the exact submitted text. Both are reproducibility aids. They are unsigned and do not authenticate the host, image or test suite.

## Trust boundaries and limitations

Trust the MCP installation, checkout configuration, Git, Docker CLI, local daemon, selected image and project test definitions. The user granting the service Docker access is a significant trust decision. The client cannot provide Docker options. The CLI starts Docker with a clean environment and temporary home. The container receives no Docker socket or host mount. It runs as 1000:1000 with a read-only root, no Linux capabilities, no privilege escalation, no external networking, limited memory, CPU and processes, and writable temporary filesystems for work and scratch space.

These controls limit exposure. They do not prove that user-defined tests are meaningful, covered the changed behavior, or resisted deliberate tampering. Code in an enabled project can see the source snapshot, which may contain secrets even when dotfiles are excluded. Review scripts and images before enabling execution. This version does not support a multi-package build graph, dependency installation, artifacts shared between stages, arbitrary project assets or browser verification. Snapshot comparison cannot prevent all concurrent file races.

Each script has six seconds. The host gives the Docker CLI ten seconds per stage and attempts cleanup by the container ID in a private directory on host timeout. The bridge has a 45-second deadline in sandbox mode. Docker removes exiting containers. A client disconnect may leave the current stage running until its deadline. A daemon failure can prevent cleanup.

## Verification and rollback

Use the explicit Docker suite in the [README](../../README.md) to check a successful run, individual stage failures, timeout, missing inputs, local socket failure, isolation and checkout preservation. The ordinary Rust tests check snapshot boundaries and container options without requiring Docker. Restart the server without both sandbox flags to return to static mode. There is no stored project state to migrate.
