# 0048. Select the execution backend at startup

Development implementation. Production approval remains open under
[ADR 0040](0040-ci-and-trust-boundaries.md).

## Context and decision

[ADR 0004](0004-npm-sandbox.md) establishes the snapshot, isolation and
proof requirements. Keep discovery, Git, contracts, snapshots, judgment
of results and verified patch gates in the CLI. The new
`alchemi-sandbox` crate owns the fixed stage programs and the
`Runner::execute` transport. It depends only on the already locked
anyhow, tempfile and serde_json packages. There is no dependency from
the runner to the CLI, MCP, graph or adapters.

The operator selects a local backend, endpoint and immutable image at
process startup. MCP reuses this tuple for each configured invocation.
Neither tool inputs nor repository files can select a backend, pass a
program, supply a mount or change the runtime. Analyzers have their own
explicit Linux backend option. Unsupported stages fail closed. There
is no host runner, retry with a different engine or automatic installation.

Every invocation gets a host-owned temporary directory and a fresh stage
instance. The CLI writes the ordered snapshot into an anonymous file
on stdin. The transport returns exit status and bounded bytes. Only the
CLI can judge a stage. npm stages return no logs. Structured replies are
limited to 64 KiB, or 2 MiB for dedicated analyzers. Deadlines also cover
waiting for the output pipe to close.

## Backends and trust

- `docker` preserves existing flags, stage programs, deadlines and image
  identity. The endpoint must be an absolute local socket. Treat the
  daemon and client as privileged. Trust the operator's PATH.
- `rootless` uses that same interface and requires the daemon to report
  rootless mode, cgroup v2 with systemd and memory, process, CPU quota
  and swap limits before **each** stage. The probe receives no snapshot.
  Check actual controller delegation on the worker. A daemon's report
  cannot establish kernel enforcement. See [Docker rootless resource limits](https://docs.docker.com/engine/security/rootless/tips/).
- `microvm` explicitly requests `io.containerd.kata.v2` on every container
  run. Use a dedicated Linux Docker daemon with a compatible
  [Kata runtime](https://github.com/kata-containers/kata-containers/blob/main/docs/Limitations.md)
  configured for a fresh VM per sandbox. The operator owns the shim,
  hypervisor, guest kernel, snapshotter and runtime mapping. A runtime
  name cannot attest the hypervisor. Missing support must fail the stage.
- `macos-vm` uses the experimental [native companion](../../tools/macos-vm/README.md)
  on Apple silicon. The operator trusts the installed companion and the
  complete pinned VM image. Each stage clones the image on APFS, checks
  the clone's identity and boots it without a network adapter or shared
  directory. A single framed request goes over a virtio socket. The
  unprivileged guest uses its installed fixed harness. Stop the VM and
  remove the clone before returning success. Browser and scanner stages
  require a Linux guest except for [Swift builds](0049-swift-build.md). A host crash can leave private temporary files.
- `enclosing-vm` starts nothing around a stage. The virtual machine that
  Alchemi runs in is the boundary, as its operator states. See
  [ADR 0249](0249-enclosing-vm.md).

A long-lived mutable VM would be faster but could carry edits between
stages. Selecting an arbitrary executable from a project file would
extend project control to the host. Both conflict with the proof boundary.
An isolated stage still relies on the selected tests and harness. No
backend proves the absence of deliberate tampering inside a guest.

## Compatibility and rollback

Default Docker snapshot IDs remain unchanged. Other backends include the
backend scope and pinned image in the snapshot identity for audits,
explorations and npm verification. Switching backends invalidates previous
proof. A patch result has the same fields with scope `docker-npm`,
`rootless-npm`, `microvm-npm`, `macos-vm-npm` or `enclosing-vm-npm`. The
bridge rejects a scope that differs from its configuration. Static
previews always stay unverified. Clients with a closed scope enum should
keep Docker until upgraded. Restart without image, endpoint and backend to
disable execution.

## Verification

Run the sandbox crate tests, CLI `backends` integration tests, and
`make check-sandbox check-mcp`. The transport contract test uses local
stand-ins to compare exact input and output apart from snapshot identity.
The macOS branch runs on Apple silicon. These tests do not boot VMs.
For each provisioned backend run `make check-backend` with its environment
as described in the README. Require a passing and a failing patch, separate
run and snapshot IDs, no checkout edits and all expected proof fields.
Also run `make check-macos-vm` on Apple silicon for Swift compilation,
message framing, malformed image rejection and clone cleanup.
