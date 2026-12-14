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
xcrun swiftc -swift-version 6 -O tools/macos-vm/Wire.swift tools/macos-vm/SwiftBuild.swift tools/macos-vm/SwiftDiagnostics.swift tools/macos-vm/XcodeTest.swift tools/macos-vm/Guest.swift -o target/release/alchemi-guest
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
   Include `imports.py` alongside `case.py`, `api.py` and `suite.py`.
   Rebuild the guest helper and refresh the scripts together when upgrading
   the [Python loader](../../docs/decisions/0105-python-module-collisions.md).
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
to 120 seconds per runtime stage including hashing and boot. Each guest receives
one operation number and up to 64 MiB via virtio. It runs one fixed harness
with the snapshot on stdin, then returns a status and at most 64 KiB for runtime stages.
The VM has no network interface or host directory sharing. The guest can
write to its disposable disk. Protect host disk space accordingly.

Run the conformance test with a Node image before relying on any result.
This backend supports the npm, Node and Python stages. It does not provide
browser journeys, Linux scanner stages or an installed VM.
Use one worker invocation at a time per machine identifier. If an image
cannot start, the digest mismatches, the guest stalls or the reply is
malformed, the operation must remain unverified.

## Optional Swift build guest

Inside the offline guest, install Xcode with the required SDKs, complete
first launch and select the developer directory before sealing the image.
Ensure the non-admin user can run `/usr/bin/swift` and `/usr/bin/xcodebuild`.
For unused declarations, install the trusted
[Periphery 3.8.0](https://github.com/peripheryapp/periphery/releases/tag/3.8.0)
executable at `/opt/alchemi/bin/periphery` with its matching
`libIndexStore.dylib` and license. Use administrator-owned files. No reviewer
service, account, update check or network access is required. Record a
fresh pin after changing the guest.

Run these checks from a trusted checkout. The first uses only built-in
synthetic SwiftPM and Xcode projects on the host. The second runs the CLI
against a pinned VM with Periphery and a signed companion beside the
release binary.

```sh
ALCHEMI_TEST_IOS=1 ALCHEMI_TEST_PERIPHERY=/absolute/path/to/trusted/periphery make check-macos-vm
ALCHEMI_MACOS_BUNDLE="$BASE" ALCHEMI_MACOS_IMAGE="$PIN" make check-swift-build
```

The first check skips Periphery if the test executable is omitted. Omit
`ALCHEMI_TEST_IOS` to skip the generic simulator compile on a Mac without
the iOS SDK. The second requires all six sample findings. Allow up to 420 seconds for the
build stage including boot. The guest returns at most 2 MiB of structured
diagnostics. See [ADR 0049](../../docs/decisions/0049-swift-build.md)
for the scope and limitations of these checks.

## Optional Xcode tests

Use a guest with a full Xcode installation and a test-capable session for
the dedicated account. Verify that Xcode and xcresulttool can access the
selected SDK. For simulator tests the account needs CoreSimulator access,
a locally installed runtime, and permission to run the selected UI tests.
The sample launch daemon does not establish a graphical login. If the
session cannot run the tests, verification stops. Never use a developer's
personal login or credentials in the disposable base.

The host-side synthetic check now exercises a fixed Swift package with
both XCTest and Swift Testing. With `ALCHEMI_TEST_IOS=1` it also creates,
boots and removes a temporary iPhone simulator on the host. Only use this
option on a Mac with an available iOS runtime. No checkout is submitted
to Xcode by this check.

After installing both companions and repinning the offline base, test
the full CLI path with the sample inside two fresh VMs.

```sh
ALCHEMI_MACOS_BUNDLE="$BASE" ALCHEMI_MACOS_IMAGE="$PIN" make check-xcode-test
```

This live check expects a macOS assertion failure, skip and pass on both
runs. Exercise simulator schemes separately inside a capable guest. See
[ADR 0053](../../docs/decisions/0053-xcode-tests.md) for the limits.

## Generated iOS journey checks

The [journey option](../../docs/decisions/0063-ios-journeys.md) uses the
existing Xcode worker protocol. From a trusted Alchemi checkout on an
Apple silicon Mac, run `make check-ios-journeys` with XcodeGen 2.46 and
an iOS 17+ runtime supporting both compact and Max iPhones. This check
generates a fixed synthetic app in a temporary directory, runs the
worker's simulator and result parser on the host and removes its devices.
It never accepts an external project.

To exercise the full transport, use your installed signed companion and a
pinned guest with the simulator identifiers configured in the shell.
Generate the synthetic project outside the repository.

```sh
demo=$(mktemp -d)
cp -R fixtures/ios-journeys "$demo/App"
mv "$demo/App/contract.json" "$demo/journeys.json"
(cd "$demo/App" && xcodegen generate)
target/release/alchemi xcode-test "$demo/App" --xcode-project Aurum.xcodeproj \
    --scheme Aurum --sandbox-endpoint "$BASE" --sandbox-image "$PIN" \
    --ios-runtime "$RUNTIME" --simulator "$PHONE" --simulator "$LARGE_PHONE" \
    --large-text --journeys "$demo/journeys.json"
```

Expect exit 1. On each device, the two no-tap controls and first tap
should pass twice. The second tap and the text clipping audit should fail
twice. Missing cases, an unavailable session or a worker error leave the
corresponding behavior unverified.
