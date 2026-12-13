# Experimental macOS VM worker

This optional worker requires an Apple silicon Mac, Xcode with Swift 6,
APFS and a trusted, stopped macOS installation prepared by the operator.
It uses [Apple Virtualization](https://developer.apple.com/documentation/virtualization/virtualize-macos-on-a-mac).
The ordinary CLI package excludes these binaries. A build or protocol
test alone does not establish guest compatibility.

## Build from a trusted checkout

```sh
make build check-macos-vm
xcrun swiftc -swift-version 6 -O tools/macos-vm/Wire.swift tools/macos-vm/Host.swift -o target/release/alchemi-macos-vm
xcrun swiftc -swift-version 6 -O tools/macos-vm/Wire.swift tools/macos-vm/Guest.swift -o target/release/alchemi-guest
```

Sign the host companion with the virtualization entitlement in
[host.entitlements](host.entitlements) under your local signing policy.
Install it as a regular file beside the trusted `alchemi` executable,
outside the project being audited. The CLI never searches PATH for it.
Use matching host and guest builds. Do not start the guest helper on the host.

## Prepare a disposable base

1. Install a dedicated macOS guest with a raw virtual disk using Apple's
   [installation workflow](https://developer.apple.com/documentation/virtualization/installing-macos-on-a-virtual-machine).
   Use a compatible two-CPU, 4 GiB hardware profile. Keep the hardware
   model data representation, machine identifier data representation,
   auxiliary storage and disk together. The guest must boot unattended.
2. Inside the guest, install Node with npm and/or Python under
   `/opt/alchemi/bin`. Install any trusted dependencies offline. Copy the
   files from `crates/alchemi-sandbox/src/guest/` into `/opt/alchemi/guest/`.
   Install `alchemi-guest` in `/opt/alchemi/bin`. Only the administrator
   should be able to modify those files. Create a dedicated non-admin
   account named `alchemi`. Install [the sample launch daemon](guest.plist)
   as a root-owned plist in the guest's `/Library/LaunchDaemons/`.
   It starts once at boot. The helper requires a virtualized environment,
   an unprivileged account and an incoming host connection on AF_VSOCK
   port 49001. Ensure `/private/tmp/alchemi-work`, `alchemi-input` and
   `alchemi-suite.cjs` are absent from the base's temporary directory.
3. Shut down the guest. Keep the base private, free of credentials, on
   the same APFS volume as the CLI's temporary directory. The four regular
   files must be named `hardware.bin`, `machine.bin`, `auxiliary.bin` and
   `disk.img`. No symlinks. Never boot the base in place while using the worker.

## Pin and exercise

```sh
BASE=/absolute/path/to/offline-bundle
PIN="$(target/release/alchemi-macos-vm --identity "$BASE")"
export ALCHEMI_TEST_BACKEND=macos-vm ALCHEMI_SANDBOX_IMAGE="$PIN"
export ALCHEMI_DOCKER_SOCKET="$BASE"
make check-backend
target/release/alchemi audit /absolute/project --sandbox-backend macos-vm \
    --sandbox-endpoint "$BASE" --sandbox-image "$PIN"
```

Record the pin independently when provisioning. Reuse that recorded value
on later runs. A new pin trusts new bytes. The host checks a versioned
SHA-256 over the ordered four file digests on every APFS clone. Allow up
to 120 seconds per stage including hashing and boot. Each guest receives
one operation number and up to 64 MiB via virtio. It runs one fixed harness
with the snapshot on stdin, then returns a status and at most 64 KiB.
The VM has no network interface or host directory sharing. The guest can
write to its disposable disk. Protect host disk space accordingly.

Run the conformance test with a Node image before relying on any result.
This backend supports the npm, Node and Python stages. It does not provide
browser journeys, Linux scanner stages, Xcode jobs or an installed VM.
Use one worker invocation at a time per machine identifier. If an image
cannot start, the digest mismatches, the guest stalls or the reply is
malformed, the operation must remain unverified.
